use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};

use crate::AppState;

/// The fp16 conversion-recipe generation this build considers current.
/// MUST mirror converter/onnx_fp16.py FP16_RECIPE (the stamp's single writer).
const FP16_RECIPE: &str = "2";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsstModelFile {
    pub filename: String,
    pub size: u64,
    pub architecture: String,
    /// The fp32 ONNX exists (usable natively).
    pub has_onnx: bool,
    /// The `<stem>.fp16.onnx` variant exists. Either precision alone is runnable — the node's
    /// precision selector only appears when BOTH do.
    pub has_fp16: bool,
    /// S68c: the fp16 file carries a current-recipe stamp (`<stem>.fp16.recipe` sidecar, written
    /// by onnx_fp16.py on success). false ⇒ converted by an older build (roformers: can go
    /// all-NaN on silent chunks on GPU EPs) ⇒ the manager shows the "重转 fp16" cure button;
    /// one successful reconvert stamps it and the prompt stops (§user).
    pub fp16_recipe_ok: bool,
    /// The model's TRUE output order from its json (converter reads it from ckpt kwargs/yaml).
    /// The frontend MUST label output ports from this, not from hand-written catalog lists:
    /// htdemucs_6s really outputs [drums,bass,other,vocals,guitar,piano] while its model card
    /// says drums/bass/guitar/piano/other/vocals — the catalog order put VOCALS on the Piano port.
    pub stem_names: Option<Vec<String>>,
    /// Residual (mix-minus-stem) label for single-stem models — the LAST output port.
    pub residual_name: Option<String>,
    /// The model json's ACTUAL num_overlap (converter wrote it from the training yaml).
    /// The node's overlap slider must display THIS as its default — the per-arch
    /// MSST_DEFAULT_NUM_OVERLAP constant is only the pre-install fallback and lies for
    /// models whose yaml carries a different value (e.g. Kim family yaml=2, arch default 4).
    pub num_overlap: Option<usize>,
}

/// Read stem_names/residual_name/num_overlap from the model's json sibling
/// (None when absent/unparseable).
fn read_json_fields(fp32_onnx: &Path) -> (Option<Vec<String>>, Option<String>, Option<usize>) {
    let json_path = crate::separation::pipeline::model_config_path(fp32_onnx);
    let Ok(text) = std::fs::read_to_string(&json_path) else { return (None, None, None) };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return (None, None, None) };
    let names = v.get("stem_names").and_then(|a| a.as_array()).map(|a| {
        a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect::<Vec<_>>()
    }).filter(|n| !n.is_empty());
    let residual = v.get("residual_name").and_then(|s| s.as_str()).map(str::to_string);
    let num_overlap = v.get("num_overlap").and_then(|n| n.as_u64()).map(|n| n as usize);
    (names, residual, num_overlap)
}

#[derive(Debug, Clone, Serialize)]
struct DownloadProgress {
    filename: String,
    downloaded: u64,
    total: u64,
    stage: String,
}

#[tauri::command]
pub fn get_msst_models_dir(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let dir = state.msst_models_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create models dir: {}", e))?;
    Ok(dir.to_string_lossy().to_string())
}

#[tauri::command]
pub fn list_msst_models(state: State<'_, Arc<AppState>>) -> Result<Vec<MsstModelFile>, String> {
    let dir = &state.msst_models_dir;
    if !dir.exists() {
        return Ok(vec![]);
    }

    let mut models = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|e| e.to_string())?;

    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "ckpt" | "th" | "pth" | "onnx") {
            continue;
        }

        let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        // fp16 variants are surfaced as `has_fp16` on their base entry, not as standalone rows.
        if filename.ends_with(".fp16.onnx") {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let architecture = std::fs::read_to_string(crate::separation::pipeline::model_config_path(&path))
            .ok().and_then(|s| serde_json::from_str::<crate::separation::pipeline::ModelConfig>(&s).ok())
            .map(|c| c.model_type).unwrap_or_else(|| detect_architecture_from_name(&filename));

        let fp32_onnx = path.with_extension("onnx");
        let has_onnx = if ext == "onnx" { true } else { fp32_onnx.exists() };
        let fp16_path = crate::separation::fp16_sibling(&fp32_onnx);
        let has_fp16 = fp16_path.exists();
        let fp16_recipe_ok = has_fp16
            && std::fs::read_to_string(fp16_path.with_extension("recipe"))
                .map(|s| s.trim() == FP16_RECIPE)
                .unwrap_or(false);
        let (stem_names, residual_name, num_overlap) = read_json_fields(&fp32_onnx);

        models.push(MsstModelFile {
            filename,
            size,
            architecture,
            has_onnx,
            has_fp16,
            fp16_recipe_ok,
            stem_names,
            residual_name,
            num_overlap,
        });
    }

    models.sort_by(|a, b| a.filename.cmp(&b.filename));
    Ok(models)
}

#[tauri::command]
pub async fn download_msst_model(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    // S66: full mirror-failover candidate list (frontend ghMirrorCandidates — chosen proxy →
    // direct → other presets), consumed in order by the unified engine.
    urls: Vec<String>,
    filename: String,
    // Download-time precision choice ("fp32" | "fp16", None = fp32). fp16 exports through an
    // fp32 intermediate then deletes it — the other precision can be back-converted later.
    precision: Option<String>,
    // The catalog KNOWS the architecture — official demucs weights have hash filenames
    // (5c90dfd2-34c22ccb.th) that name-detection can't classify, which silently skipped
    // auto-convert and left the model unrunnable (native pipeline only since S42).
    // Name detection stays as the fallback for URL/local imports without catalog metadata.
    architecture: Option<String>,
) -> Result<String, String> {
    let candidate = std::path::Path::new(&filename);
    if candidate.file_name().and_then(|n| n.to_str()) != Some(filename.as_str()) {
        return Err("PICK_INVALID_NAME".into());
    }
    let ext = candidate.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "onnx" | "json" | "yaml" | "yml") {
        return Err("ANDROID_PYTHON_UNSUPPORTED".into());
    }
    let _ = precision;
    let dir = state.msst_models_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create models dir: {}", e))?;

    let dest = dir.join(&filename);
    if dest.exists() {
        tracing::info!("File already exists, skipping: {}", filename);
        if ext == "onnx" { crate::separation::native_mdx::ensure_config(&dest)?; }
        return Ok(dest.to_string_lossy().to_string());
    }

    // S66: migrated onto the unified engine (the header note in download.rs named this file as
    // the last legacy holdout) — .part Range-resume across THIS invoke's mirror rotation,
    // stall watchdog, HTML-poison sniff. No sha256: third-party catalog files carry no digests,
    // so a stale .part from an EARLIER invoke is deleted up front (review S66: blind-resuming
    // un-hashed bytes of unknown origin could commit a corrupt model that no re-download would
    // ever repair — the dest-exists short-circuit above would trust it forever). Within one
    // invoke the sources are the same content, so mid-rotation resume stays safe.
    let part = crate::download::part_path(&dest);
    if part.exists() {
        let _ = std::fs::remove_file(&part);
    }
    let client = crate::download::client().map_err(|e| e.to_string())?;
    let app_emit = app.clone();
    let fname = filename.clone();
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false)); // no cancel UI (parity with the old flow)
    let mut last_emit: u64 = 0;
    crate::download::download(
        &client,
        &crate::download::DownloadRequest {
            urls,
            dest: dest.clone(),
            sha256: None,
            expected_size: None,
        },
        &cancel,
        move |done, total| {
            // done < last_emit = a restart-from-zero (server ignored Range) — reset the
            // high-water mark or the bar freezes at the stale value (review S66).
            if done < last_emit {
                last_emit = 0;
            }
            if done.saturating_sub(last_emit) > 1_000_000 || Some(done) == total {
                last_emit = done;
                let _ = app_emit.emit(
                    "msst-download-progress",
                    DownloadProgress {
                        filename: fname.clone(),
                        downloaded: done,
                        total: total.unwrap_or(0),
                        stage: "download".into(),
                    },
                );
            }
        },
    )
    .await
    .map_err(|e| e.to_string())?;

    tracing::info!("Downloaded MSST model: {}", filename);

    if ext == "onnx" && architecture.as_deref() == Some("mdx_net") {
        if let Err(e) = crate::separation::native_mdx::ensure_config(&dest) {
            let _ = std::fs::remove_file(&dest);
            return Err(e);
        }
    }
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
pub fn delete_msst_model(
    state: State<'_, Arc<AppState>>,
    filename: String,
) -> Result<(), String> {
    // S66: a running conversion is writing .onnx/.json beside this file — deleting mid-export
    // would race the converter (half files, converter crash on a vanished input).
    if state.task_active("convert") {
        return Err("CONVERT_BUSY".into());
    }
    let dir = &state.msst_models_dir;
    let path = dir.join(&filename);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("MSST_DELETE_FAILED: {e}"))?;
    }

    let stem = PathBuf::from(&filename);
    let stem_name = stem.file_stem().unwrap_or_default().to_string_lossy();

    for ext in &["json", "yaml", "yml", "onnx", "fp16.onnx", "fp16.recipe"] {
        let related = dir.join(format!("{}.{}", stem_name, ext));
        if related.exists() {
            std::fs::remove_file(&related).ok();
        }
    }

    tracing::info!("Deleted MSST model: {}", filename);
    Ok(())
}

#[tauri::command]
pub fn import_local_msst_model(
    state: State<'_, Arc<AppState>>,
    source_path: String,
) -> Result<MsstModelFile, String> {
    let source = PathBuf::from(&source_path);
    if !source.exists() {
        return Err(format!("File not found: {}", source_path));
    }

    if source.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() != Some("onnx") {
        return Err("ANDROID_PYTHON_UNSUPPORTED".into());
    }
    let config_path = crate::separation::pipeline::model_config_path(&source);
    if !config_path.exists() { crate::separation::native_mdx::ensure_config(&source)?; }
    let config_text = std::fs::read_to_string(&config_path)
        .map_err(|e| format!("MODEL_CONFIG_INVALID: {}: {e}", config_path.display()))?;
    let config: crate::separation::pipeline::ModelConfig = serde_json::from_str(&config_text)
        .map_err(|e| format!("MODEL_CONFIG_INVALID: {e}"))?;
    if !matches!(config.model_type.as_str(), "bs_roformer" | "mel_band_roformer" | "mdx23c" | "htdemucs" | "uvr_vr" | "mdx_net")
        || config.sample_rate == 0 || config.num_stems == 0 || config.chunk_size == 0
    {
        return Err("MODEL_CONFIG_INVALID".into());
    }
    let filename = source.file_name().unwrap_or_default().to_string_lossy().to_string();
    let dir = &state.msst_models_dir;
    std::fs::create_dir_all(dir).map_err(|e| format!("Copy failed: {e}"))?;
    let dest = dir.join(&filename);
    if dest.exists() { return Err(format!("File already exists: {filename}")); }
    let mut sources = vec![config_path];
    for ext in &["yaml", "yml", "fp16.recipe"] {
        let cfg = source.with_extension(ext);
        if cfg.is_file() { sources.push(cfg); }
    }
    // Sidecars first, ONNX last: the installed list must never expose a half model.
    sources.push(source.clone());
    let mut created = Vec::new();
    let result = (|| -> Result<(), String> {
        for src in sources {
            let target = dir.join(src.file_name().ok_or("PICK_INVALID_NAME")?);
            if target.exists() {
                if src != source && std::fs::read(&src).ok() == std::fs::read(&target).ok() { continue; }
                return Err(format!("PICK_DUPLICATE_NAME: {}", target.display()));
            }
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&target)
                .map_err(|e| format!("Copy failed: {e}"))?;
            created.push(target);
            let mut input = std::fs::File::open(&src).map_err(|e| format!("Copy failed: {e}"))?;
            std::io::copy(&mut input, &mut out).map_err(|e| format!("Copy failed: {e}"))?;
            out.sync_all().map_err(|e| format!("Copy failed: {e}"))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for path in created { let _ = std::fs::remove_file(path); }
        return Err(e);
    }
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    let architecture = config.model_type;
    let fp32_onnx = dest.with_extension("onnx");
    let has_onnx = fp32_onnx.exists();
    let fp16_path = crate::separation::fp16_sibling(&fp32_onnx);
    let has_fp16 = fp16_path.exists();
    let fp16_recipe_ok = has_fp16
        && std::fs::read_to_string(fp16_path.with_extension("recipe"))
            .map(|s| s.trim() == FP16_RECIPE)
            .unwrap_or(false);
    let (stem_names, residual_name, num_overlap) = read_json_fields(&fp32_onnx);

    tracing::info!("Imported MSST model: {}", filename);
    Ok(MsstModelFile {
        filename,
        size,
        architecture,
        has_onnx,
        has_fp16,
        fp16_recipe_ok,
        stem_names,
        residual_name,
        num_overlap,
    })
}

fn detect_architecture_from_name(filename: &str) -> String {
    let lower = filename.to_lowercase();
    if lower.contains("htdemucs") {
        "htdemucs".to_string()
    } else if lower.contains("mel_band") || lower.contains("melband") {
        "mel_band_roformer".to_string()
    } else if lower.contains("bs_roformer") || lower.contains("bsroformer") {
        "bs_roformer".to_string()
    } else if lower.contains("mdx23c") || lower.contains("tfc_tdf") {
        // NOTE: must stay BEFORE the looser "mdxnet" check below.
        "mdx23c".to_string()
    } else if lower.contains("mdxnet") || lower.contains("mdx_net") {
        // Legacy UVR MDX-Net .onnx (e.g. UVR_MDXNET_KARA*.onnx).
        "mdx_net".to_string()
    } else if lower.contains("karaoke-uvr") || lower.contains("de-echo")
        || lower.contains("deecho") || lower.contains("denoise")
        || lower.contains("de-reverb") || lower.contains("wind_inst")
    {
        // UVR VR-arch .pth family (registry-gated in the converter — an unknown
        // VR model fails there with a clear message, not with garbage output).
        "uvr_vr".to_string()
    } else {
        "unknown".to_string()
    }
}
