use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

use crate::models::{ImportOutcome, ModelEntry, ModelType};
use crate::AppState;

/// THE mapping from the frontend's model-type vocabulary to a registry type. `pub(crate)` so
/// the training project page can resolve its export ledger's rows against the live registry
/// through the same table the import/delete path validates with — a second copy would drift
/// the moment a backend is added.
pub(crate) fn parse_voice_type(model_type: &str) -> Option<ModelType> {
    match model_type {
        "rvc" => Some(ModelType::Rvc),
        "sovits" => Some(ModelType::SoVits),
        // S68: training-page imports pass snapshot.backend verbatim; a 4.0-v2
        // training product is a SoVITS resource (converter auto-detects v2)
        "sovits_v2" => Some(ModelType::SoVits),
        // S40: the vocoder RESOURCE class (fine-tuned / imported NSF-HiFiGAN
        // vocoders under models/nsf_hifigan/); the aux default vocoder stays
        // aux-resolved and outside the registry
        "vocoder" => Some(ModelType::NsfHifigan),
        _ => None,
    }
}

#[tauri::command]
pub async fn list_models(
    state: State<'_, Arc<AppState>>,
    model_type: Option<String>,
) -> Result<Vec<ModelEntry>, String> {
    // Explicit rescan (not just the registry's lazy one): the manager UI calls this after
    // imports/deletes and must reflect on-disk reality.
    state.models.scan().map_err(|e| e.to_string())?;

    match model_type.as_deref() {
        Some("rvc") => Ok(state.models.list_by_type(&ModelType::Rvc)),
        Some("sovits") => Ok(state.models.list_by_type(&ModelType::SoVits)),
        Some("s2h") => Ok(state.models.list_by_type(&ModelType::S2H)),
        Some("f0") => Ok(state.models.list_by_type(&ModelType::F0)),
        Some("nsf_hifigan") => Ok(state.models.list_by_type(&ModelType::NsfHifigan)),
        // S40 alias — the frontend voice store speaks "vocoder" everywhere
        // (import/delete via parse_voice_type do too)
        Some("vocoder") => Ok(state.models.list_by_type(&ModelType::NsfHifigan)),
        _ => Ok(state.models.list()),
    }
}

/// Returns the created entry PLUS non-fatal warnings (failed index conversion, synthesized
/// sidecar config, avatar problems) — the frontend must surface these, not just "success".
///
/// `source_ckpt` (S76 batch 4) = the training CHECKPOINT this import really came from, when
/// `path` is not it. The training page's batch import hands us the audition cache's
/// already-converted `<slot>/audition/<stem>/model.onnx` to skip a 10-30s reconversion —
/// recording THAT in the export ledger would leave the real snapshot looking un-imported (so
/// batch 3's「清理未导入的快照」could delete it) and would file the row against a path that
/// 「清理试听缓存」removes.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn import_model(
    state: State<'_, Arc<AppState>>,
    name: String,
    path: String,
    model_type: String,
    index_path: Option<String>,
    diffusion_path: Option<String>,
    diffusion_config_path: Option<String>,
    avatar_path: Option<String>,
    vocoder_config_path: Option<String>,
    source_ckpt: Option<String>,
) -> Result<ImportOutcome, String> {
    let mt = parse_voice_type(&model_type)
        .ok_or_else(|| format!("Unsupported model type: {}", model_type))?;

    // S60-4 audit: block REPLACE while an audition render is in flight (see delete_model — the
    // stale audition wav would land beside the NEW model's files at completion).
    if crate::commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("MODEL_BUSY_AUDITION".to_string());
    }
    // S66: import runs the torch→ONNX conversion synchronously — take the app-wide convert
    // slot (single-flight + heavy-job interlock; also lists "convert" in the close-flow).
    let _convert = state.acquire_convert_slot()?;
    // A same-name re-import REPLACES the model on disk — drop any live inference session first,
    // or it would keep serving the stale ONNX (and leak the old RvcIndex RAM).
    state.inference.unload_voice(&name);
    // Vocoder resources are cached BY PATH (engine session + mel filterbank
    // npy), not by voice name — evict them too before the files are replaced
    // (设计红队 A18; a live session also holds a Windows file lock).
    if matches!(mt, ModelType::NsfHifigan) {
        if let Some(old) = state.models.get_by_type(&name, &mt) {
            state.inference.unload_model_file(&old.path);
        }
    }

    let src = PathBuf::from(&path);
    let idx = index_path.map(PathBuf::from);
    let diff = diffusion_path.map(PathBuf::from);
    let diff_cfg = diffusion_config_path.map(PathBuf::from);
    let avatar = avatar_path.map(PathBuf::from);
    let voc_cfg = vocoder_config_path.map(PathBuf::from);
    let outcome = state
        .models
        .import_file(
            &name,
            &src,
            mt,
            &state.app_dir,
            idx.as_deref(),
            diff.as_deref(),
            diff_cfg.as_deref(),
            avatar.as_deref(),
            voc_cfg.as_deref(),
        )
        .map_err(|e| {
            tracing::error!("Model import failed: {}", e);
            e.to_string()
        });
    // S76: note the export in the source project's ledger — THE single place this happens.
    //
    // It used to be a second RPC issued by the training page, which missed two paths entirely:
    // the resource manager's file picker (a user can browse straight into
    // `<data>/training/<proj>/<family>/weights/*.pth`) and any interruption between the import
    // and the follow-up call. Both left「已安装模型 + 账本无此行」— and the snapshot cleanup
    // reads a missing row as「没人要」, i.e. it fails OPEN on the one thing it must not.
    if let Ok(entry) = &outcome {
        let ledger_src = source_ckpt.as_deref().map(PathBuf::from).unwrap_or_else(|| src.clone());
        record_training_export(&state, &ledger_src, &entry.entry.name, &model_type);
    }
    outcome
}

/// Best-effort ledger write for a model imported straight out of a training slot. Never fails
/// the import: the model IS installed either way, and the cleanup is conservative when the
/// ledger is thin (it also protects anything a registry lookup can still reach).
fn record_training_export(state: &AppState, src: &Path, name: &str, model_type: &str) {
    let data_dir = state
        .models
        .models_dir()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| state.app_dir.join("data"));
    let root = crate::training::tproject::training_root(&data_dir);
    let Ok(rel) = src.strip_prefix(&root) else { return };
    // `<project_id>/<family>/...` — the first component identifies the project.
    let Some(project_id) = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned())
    else {
        return;
    };
    if let Err(e) = crate::training::tproject::record_export(
        &data_dir,
        &project_id,
        name,
        model_type,
        &src.to_string_lossy(),
    ) {
        tracing::warn!("export ledger not updated for {}: {e}", src.display());
    }
}

/// Attach a TRAINED shallow-diffusion checkpoint (model_<step>.pt with its
/// config.yaml auto-resolved next to it) to an installed SoVITS model (S39).
/// Conversion + validation run into a temp dir BEFORE the model's live
/// sessions are dropped — a failure leaves an existing attachment untouched
/// and still loaded; the swap itself is rename-based with rollback.
#[tauri::command]
/// ★S120 — returns `ImportOutcome`, not a bare `ModelEntry`. Reason: attaching is one of the
/// three ways a shallow-diffusion attachment becomes live, and §F9's import-time vocoder hint
/// has to be able to reach the user from here too. Reusing `ImportOutcome` (rather than minting
/// a second `{entry, warnings}` shape) keeps the frontend on ONE warning-rendering path — the
/// same `backendErrorMessage(w) ?? w` funnel `import_model` already uses.
/// ⚠ Shape change: the previous return value was the entry itself. The only caller
/// (`TrainingPage.attachCkpt`) discarded it, so nothing read the old shape.
pub async fn attach_diffusion(
    state: State<'_, Arc<AppState>>,
    name: String,
    ckpt_path: String,
    config_path: Option<String>,
) -> Result<ImportOutcome, String> {
    // S66: the attachment converts (encoder/denoiser export) — same convert slot as import.
    let _convert = state.acquire_convert_slot()?;
    let cfg = config_path.map(PathBuf::from);
    let tmp = state
        .models
        .prepare_diffusion_attachment(
            &name,
            &PathBuf::from(&ckpt_path),
            cfg.as_deref(),
            &state.app_dir,
        )
        .map_err(|e| {
            tracing::error!("Diffusion attach (prepare) failed: {}", e);
            e.to_string()
        })?;
    // sessions hold Windows file handles on the OLD attachment — drop them
    // only now, after everything that can fail has succeeded
    state.inference.unload_voice(&name);
    let (_dir, warnings) = state
        .models
        .commit_diffusion_attachment(&name, &tmp)
        .map_err(|e| {
            tracing::error!("Diffusion attach (commit) failed: {}", e);
            e.to_string()
        })?;
    // S76: attach IS the export path for shallow diffusion — its checkpoints never go through
    // import_model, so without this the whole sovits_diff family reads as never-imported.
    // `sovits` (not `sovits_diff`) is deliberate: the ledger's model_type names a REGISTRY
    // type, and the thing that got installed is a SoVITS model's attachment.
    record_training_export(&state, &PathBuf::from(&ckpt_path), &name, "sovits");
    let entry = state
        .models
        .get(&name)
        .ok_or_else(|| format!("MODEL_NOT_FOUND: {}", name))?;
    Ok(ImportOutcome { entry, warnings })
}

#[tauri::command]
pub async fn set_model_avatar(
    state: State<'_, Arc<AppState>>,
    name: String,
    avatar_path: String,
) -> Result<Option<String>, String> {
    state
        .models
        .set_avatar(&name, &PathBuf::from(avatar_path))
        .map(|p| p.map(|x| x.to_string_lossy().to_string()))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_model(
    state: State<'_, Arc<AppState>>,
    name: String,
    model_type: Option<String>,
) -> Result<(), String> {
    // Type-scoped when the caller knows the type (设计红队 A5): an untyped
    // first-match delete of a vocoder named after its singer would remove the
    // SINGER MODEL's files (scan order rvc→sovits→…→nsf_hifigan).
    let mt = model_type.as_deref().and_then(parse_voice_type);
    // S60-4 audit: an in-flight audition writes `<stem>.audition_spk{N}.wav` NEXT TO the model
    // at completion — deleting (or REPLACE-importing, below) mid-render would let that stale
    // wav land beside the new files and impersonate the new model forever. Same guard class as
    // start_training/reset_training_display (S41-INT-4 check-then-act).
    if crate::commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("MODEL_BUSY_AUDITION".to_string());
    }
    // S66: a running conversion (import/attach) may be writing this model's files right now.
    if state.task_active("convert") {
        return Err("CONVERT_BUSY".into());
    }
    // Unload BEFORE removing files: a loaded session would keep serving the deleted model (and
    // on Windows can hold the .onnx file open, blocking removal).
    state.inference.unload_voice(&name);
    if let Some(ModelType::NsfHifigan) = mt {
        if let Some(old) = state.models.get_by_type(&name, &ModelType::NsfHifigan) {
            state.inference.unload_model_file(&old.path);
        }
    }
    state.models.delete(&name, mt.as_ref()).map_err(|e| e.to_string())
}

/// S60-2: persist a model's tested vocal range into its sidecar (the frontend-orchestrated
/// range test writes this; the render layer reads it back via vocal_range::speaker_range).
#[tauri::command]
pub async fn set_model_vocal_range(
    state: State<'_, Arc<AppState>>,
    name: String,
    model_type: String,
    record: serde_json::Value,
) -> Result<(), String> {
    let mt = parse_voice_type(&model_type).ok_or("RANGE_BAD_TYPE")?;
    if !record.is_object() {
        return Err("RANGE_BAD_RECORD".to_string());
    }
    crate::inference::vocal_range::validate_range_record(&record)?;
    state
        .models
        .set_config_extra_key(&name, &mt, "vocal_range", record)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_model_exists(
    state: State<'_, Arc<AppState>>,
    name: String,
    model_type: String,
) -> Result<bool, String> {
    match parse_voice_type(&model_type) {
        Some(mt) => Ok(state.models.exists(&name, &mt)),
        None => Ok(false),
    }
}

/// S78 batch 7: bundle one installed voice model's full portable stem family into a single `.zip`
/// at `dest_path` (user-picked save dialog) so it can be carried to another install and re-imported
/// losslessly via `import_model_package`. Read-only w.r.t. the model, but guarded against a live
/// audition/conversion that could be writing the family under us (same guard class as delete).
/// The zip write runs off the async executor (spawn_blocking) — models are 10s–100s of MB.
#[tauri::command]
pub async fn export_model(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    name: String,
    model_type: String,
    dest_path: String,
) -> Result<crate::models::ExportOutcome, String> {
    let mt = parse_voice_type(&model_type)
        .ok_or_else(|| "EXPORT_FAILED: unsupported model type".to_string())?;
    // An in-flight audition writes `<stem>.audition_spk{N}.wav` beside the model; a conversion may
    // be rewriting the family — either would make the zip a moving target.
    if crate::commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("MODEL_BUSY_AUDITION".to_string());
    }
    // Hold the app-wide convert slot for the WHOLE export (returns CONVERT_BUSY if a conversion is
    // running). This is the SAME interlock import/attach/import_package take, so a concurrent
    // same-model delete or REPLACE (both check task_active("convert")) can't remove a family member
    // between collect_stem_family and the per-file open, which would spuriously fail the export
    // (审查 S78: export was read-only but LOCKLESS — one-directional interlock gap). TaskGuard is
    // Send, so it is held across the spawn_blocking await below.
    let _convert = state.acquire_convert_slot()?;
    let entry = state
        .models
        .get_by_type(&name, &mt)
        .ok_or_else(|| "EXPORT_MODEL_NOT_FOUND".to_string())?;
    // [utai-android-saf] `write_model_package` builds the archive beside `dest` and renames it
    // into place, which a `content://` URI cannot support. Stage a real file, then copy the
    // finished package into whatever the user picked.
    let saf = crate::util::is_content_uri(&dest_path);
    let dest = if saf {
        std::env::temp_dir().join(format!(
            "utai_model_{}_{}.zip",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    } else {
        PathBuf::from(&dest_path)
    };
    let staged = dest.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        crate::models::write_model_package(&entry, &model_type, &staged)
    })
    .await
    .map_err(|e| format!("EXPORT_FAILED: task join: {e}"))??;
    if saf {
        let copied = crate::util::copy_file_to_dest(&app, &dest, &dest_path);
        let _ = std::fs::remove_file(&dest);
        copied.map_err(|e| format!("EXPORT_FAILED: {e}"))?;
        return Ok(crate::models::ExportOutcome { file: dest_path, included: outcome.included });
    }
    Ok(outcome)
}

/// Check community source availability. Full parameter validation still runs before publication.
#[tauri::command]
pub async fn has_community_source(
    state: State<'_, Arc<AppState>>,
    name: String,
    model_type: String,
) -> Result<bool, String> {
    if model_type == "vocoder" || parse_voice_type(&model_type).is_none() {
        return Ok(false);
    }
    let Some(mt) = parse_voice_type(&model_type) else { return Ok(false) };
    let Some(entry) = state.models.get_by_type(&name, &mt) else { return Ok(false) };
    #[cfg(target_os = "android")]
    if matches!(mt, ModelType::Rvc) && entry.config.extra.get("rvc_roundtrip").is_some() {
        return Ok(true);
    }
    if let Some((_, cfg)) = retained_community_source(&entry.path) {
        return Ok(!matches!(mt, ModelType::SoVits) || cfg.is_some());
    }
    #[cfg(target_os = "android")]
    if matches!(mt, ModelType::Rvc) && training_rvc_candidate(&entry) {
        return tauri::async_runtime::spawn_blocking(move || {
            crate::models::rvc_training_export::TrainedWeights::open(&entry.path).is_ok()
        }).await.map_err(|e| format!("EXPORT_COMMUNITY_TASK: {e}"));
    }
    Ok(false)
}

/// Write a community inference PTH and optional NPY for RVC, or retained SoVITS files.
#[tauri::command]
pub async fn export_model_community(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    name: String,
    model_type: String,
    dest_dir: String,
) -> Result<Vec<String>, String> {
    if model_type == "vocoder" {
        return Err("EXPORT_COMMUNITY_UNSUPPORTED".to_string());
    }
    let mt = parse_voice_type(&model_type)
        .ok_or_else(|| "EXPORT_COMMUNITY_UNSUPPORTED".to_string())?;
    if crate::commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("MODEL_BUSY_AUDITION".to_string());
    }
    let _task = state.acquire_convert_slot()?;
    // per-row button in the manager ⇒ the registry entry must exist
    let entry = state
        .models
        .get_by_type(&name, &mt)
        .ok_or_else(|| "EXPORT_MODEL_NOT_FOUND".to_string())?;
    let tree = crate::util::is_content_uri(&dest_dir);
    let scratch = if tree { Some(super::files::ExportScratch::new(&state.cache_dir)?) } else { None };
    let dest = scratch.as_ref().map(|s| s.0.clone()).unwrap_or_else(|| PathBuf::from(&dest_dir));
    if !dest.is_dir() {
        return Err("EXPORT_COMMUNITY_DEST_MISSING".to_string());
    }
    let out_name = crate::models::sanitize_file_stem(name.trim());
    if out_name.is_empty() { return Err("TRAINING_NAME_EMPTY".into()); }
    let retained = retained_community_source(&entry.path);
    #[cfg(target_os = "android")]
    if matches!(mt, ModelType::Rvc) {
        let rebuild = entry.config.extra.get("rvc_roundtrip").is_some();
        if rebuild || (retained.is_none() && training_rvc_candidate(&entry)) {
            let files = tauri::async_runtime::spawn_blocking(move || export_rvc_pth(&entry.path, &dest, &out_name, rebuild))
                .await.map_err(|e| format!("EXPORT_COMMUNITY_TASK: {e}"))??;
            return if tree { crate::android_files::publish_tree(&app, &dest_dir, files).await } else { Ok(files) };
        }
    }
    let (ckpt, cfg) = retained.ok_or("EXPORT_COMMUNITY_NO_SOURCE")?;
    let mut sources = vec![(ckpt, format!("{out_name}.pth"))];
    match mt {
        ModelType::SoVits => sources.push((cfg.ok_or("EXPORT_COMMUNITY_NO_CONFIG")?, "config.json".into())),
        ModelType::Rvc => {
            if let Some(npy) = entry.index_path.filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "npy")) {
                sources.push((npy, format!("{out_name}.npy")));
            }
        },
        _ => return Err("EXPORT_COMMUNITY_UNSUPPORTED".into()),
    }
    let files = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<String>, String> {
        let mut created = Vec::new();
        for (source, leaf) in sources {
            let target = dest.join(leaf);
            let result = (|| -> std::io::Result<()> {
                let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(&target)?;
                created.push(target.clone());
                std::io::copy(&mut std::fs::File::open(source)?, &mut output)?;
                output.sync_all()
            })();
            if let Err(e) = result {
                for path in created { let _ = std::fs::remove_file(path); }
                return Err(format!("EXPORT_COMMUNITY_COPY: {e}"));
            }
        }
        Ok(created.into_iter().map(|p| p.to_string_lossy().to_string()).collect())
    }).await.map_err(|e| format!("EXPORT_COMMUNITY_TASK: {e}"))??;
    if tree { crate::android_files::publish_tree(&app, &dest_dir, files).await } else { Ok(files) }
}

#[cfg(target_os = "android")]
fn training_rvc_candidate(entry: &crate::models::ModelEntry) -> bool {
    matches!(entry.format, crate::models::ModelFormat::Onnx) && entry.sample_rate == 40_000
}

#[cfg(target_os = "android")]
fn export_rvc_pth(onnx: &std::path::Path, dest: &std::path::Path, stem: &str, rebuild: bool) -> Result<Vec<String>, String> {
    use crate::models::{rvc_roundtrip, rvc_training_export::TrainedWeights};
    let stock = if rebuild {
        Some(rvc_roundtrip::validate_if_marked(onnx)
            .map_err(|e| format!("RVC_PACKAGE_INVALID: {e}"))?.ok_or("EXPORT_COMMUNITY_NO_SOURCE")?)
    } else { None };
    let trained = if stock.is_none() {
        Some(TrainedWeights::open(onnx).map_err(|e| format!("EXPORT_COMMUNITY_NO_SOURCE: {e}"))?)
    } else { None };
    let mut created = Vec::new();
    let result = (|| -> std::io::Result<()> {
        let mut create = |ext: &str| {
            let path = dest.join(format!("{stem}.{ext}"));
            let file = std::fs::OpenOptions::new().create_new(true).write(true).open(&path)?;
            created.push(path);
            Ok::<_,std::io::Error>(file)
        };
        let pth = create("pth")?;
        if let Some((sidecar, meta)) = stock {
            rvc_roundtrip::export_pth(pth, onnx, &sidecar, &meta)?;
            if !meta["retrieval"].is_null() {
                let mut npy = create("npy")?;
                std::io::copy(&mut std::fs::File::open(onnx.with_extension("npy"))?, &mut npy)?;
                npy.sync_all()?;
            }
        } else if let Some(trained) = trained {
            trained.write(pth)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for p in created { let _ = std::fs::remove_file(p); }
        return Err(format!("EXPORT_COMMUNITY_COPY: {e}"));
    }
    Ok(created.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
}

/// S167c: the import-retained community source beside the installed ONNX — `<stem>.src.pth`
/// (or `.ckpt`/`.pt`) plus, for SoVITS, `<stem>.src.config.json` (see `Models::import_file`).
/// Pure over the ONNX path so the unit test needs no registry entry.
fn retained_community_source(onnx_path: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let dir = onnx_path.parent()?;
    let stem = onnx_path.file_stem()?.to_string_lossy().to_string();
    let ckpt = ["pth", "ckpt", "pt"]
        .iter()
        .map(|e| dir.join(format!("{stem}.src.{e}")))
        .find(|p| p.is_file())?;
    let cfg = dir.join(format!("{stem}.src.config.json"));
    Some((ckpt, cfg.is_file().then_some(cfg)))
}

#[cfg(test)]
mod community_source_tests {
    use super::*;

    /// S167c: the retained-source fallback — `<stem>.src.*` beside the ONNX, SoVITS gated on
    /// its retained config (a `.pth` without the config it was converted with is not the
    /// community pair and must not light the button).
    #[test]
    fn retained_source_resolves_beside_the_onnx_and_sovits_needs_its_config() {
        let root = std::env::temp_dir().join(format!("utai_retained_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let onnx = root.join("たろう.onnx");
        std::fs::write(&onnx, b"o").unwrap();
        assert!(retained_community_source(&onnx).is_none(), "nothing retained ⇒ None");
        std::fs::write(root.join("たろう.src.pth"), b"p").unwrap();
        let (ckpt, cfg) = retained_community_source(&onnx).expect("pth retained");
        assert!(ckpt.ends_with("たろう.src.pth"));
        assert!(cfg.is_none(), "no config retained yet");
        std::fs::write(root.join("たろう.src.config.json"), b"{}").unwrap();
        let (_, cfg) = retained_community_source(&onnx).expect("pair retained");
        assert!(cfg.is_some(), "the retained config must surface for the sovits gate");
        // a prefix sibling must not leak into another stem's family
        let other = root.join("たろ.onnx");
        std::fs::write(&other, b"o").unwrap();
        assert!(retained_community_source(&other).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// S78 batch 7: re-import a `.zip` model package produced by `export_model` — the lossless
/// counterpart. Extracts (zip-slip guarded) to a temp dir under the cache, reads the manifest for
/// the display name / registry type / stem, then materializes the whole family under a fresh local
/// stem (registry `import_package`). Same interlocks as `import_model` (convert slot + audition
/// guard + drop live sessions before a same-name REPLACE). NOT a training-slot source, so it writes
/// no export ledger row.
#[tauri::command]
pub async fn import_model_package(
    state: State<'_, Arc<AppState>>,
    package_path: String,
) -> Result<ImportOutcome, String> {
    if crate::commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("MODEL_BUSY_AUDITION".to_string());
    }
    let _convert = state.acquire_convert_slot()?;

    let (work, name, mt_str, stem) = extract_package(&state.cache_dir, &package_path)?;
    let mt = match parse_voice_type(&mt_str) {
        Some(m) => m,
        None => {
            let _ = std::fs::remove_dir_all(&work);
            return Err("PACKAGE_INVALID: unsupported model type".to_string());
        }
    };

    // A same-name re-import REPLACES on disk — drop any live inference session first (it would keep
    // serving the stale ONNX and, for vocoders cached by path, hold a Windows file lock).
    state.inference.unload_voice(&name);
    if matches!(mt, ModelType::NsfHifigan) {
        if let Some(old) = state.models.get_by_type(&name, &mt) {
            state.inference.unload_model_file(&old.path);
        }
    }

    let outcome = state
        .models
        .import_package(&name, mt, &work, &stem)
        .map_err(|e| {
            tracing::error!("Package import failed: {}", e);
            e.to_string()
        });
    let _ = std::fs::remove_dir_all(&work); // the temp extraction is regenerable
    outcome
}

/// Extract a `.zip` model package to a fresh temp dir under the cache and read its manifest.
/// Returns (extracted_dir, display_name, model_type_str, pkg_stem). Zip-slip guarded via
/// `enclosed_name()` (the `.usp` opener's discipline). The caller owns cleanup of the returned dir.
fn extract_package(
    cache_dir: &Path,
    package_path: &str,
) -> Result<(PathBuf, String, String, String), String> {
    use std::io::Read;
    let file = std::fs::File::open(package_path)
        .map_err(|e| format!("PACKAGE_EXTRACT_FAILED: open {package_path}: {e}"))?;
    let archive_bytes = file.metadata().map_err(|e| e.to_string())?.len();
    // Leave headroom for legacy SoVITS attachments; strict RVC has a lower cap.
    const LEGACY_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
    if archive_bytes > LEGACY_LIMIT { return Err("PACKAGE_INVALID: archive too large".into()); }
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("PACKAGE_INVALID: not a zip: {e}"))?;
    if archive.len() > 1024 { return Err("PACKAGE_INVALID: too many members".into()); }

    let read_json_member = |archive: &mut zip::ZipArchive<std::fs::File>, key: &str| -> Result<String, String> {
        let entry = archive.by_name(key).map_err(|e| format!("PACKAGE_INVALID: {key}: {e}"))?;
        let mut text = String::new();
        entry.take(65_537).read_to_string(&mut text).map_err(|e| format!("PACKAGE_INVALID: {key}: {e}"))?;
        if text.len() > 65_536 { return Err(format!("PACKAGE_INVALID: {key} exceeds 64 KiB")); }
        Ok(text)
    };
    let manifest_text = read_json_member(&mut archive, crate::models::PACKAGE_MANIFEST)?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("PACKAGE_INVALID: manifest JSON: {e}"))?;
    if manifest["format"] != crate::models::PACKAGE_FORMAT {
        return Err("PACKAGE_INVALID: not a Utai model package".into());
    }
    let name = manifest["name"].as_str().unwrap_or("").to_owned();
    let mt_str = manifest["model_type"].as_str().unwrap_or("").to_owned();
    let stem = manifest["stem"].as_str().unwrap_or("").to_owned();
    if name.is_empty() || mt_str.is_empty() || stem.is_empty() || stem.contains(['/', '\\', ':']) || matches!(stem.as_str(), "." | "..") {
        return Err("PACKAGE_INVALID: invalid name/model_type/stem".into());
    }
    #[cfg(target_os = "android")]
    let caps = if mt_str == "rvc" && archive.index_for_name(&format!("{stem}.json")).is_some() {
        use crate::models::rvc_roundtrip as rt;
        let text = read_json_member(&mut archive, &format!("{stem}.json"))?;
        let claim = text.contains("rvc_roundtrip") || text.contains("rvc_training_origin")
            || serde_json::from_str::<serde_json::Value>(&text).ok().as_ref().and_then(rt::kind).is_some();
        if claim {
            let sidecar = rt::parse_strict_json(&text).map_err(|e| format!("RVC_PACKAGE_INVALID: {e}"))?;
            rt::check_archive_layout(&mut archive, archive_bytes, &manifest_text, &sidecar, &stem, &name, std::path::Path::new(package_path))
                .map_err(|e| format!("RVC_PACKAGE_INVALID: {e}"))?;
            true
        } else { false }
    } else { false };
    #[cfg(not(target_os = "android"))]
    let caps = false;

    // Unique staging dir per invocation so a repeat/concurrent import can't collide.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let work = cache_dir.join("model_import").join(format!("pkg_{nonce}"));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)
        .map_err(|e| format!("PACKAGE_EXTRACT_FAILED: create work dir: {e}"))?;

    let mut extract = || -> Result<(), String> {
        let mut extracted = 0;
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| format!("PACKAGE_EXTRACT_FAILED: entry {i}: {e}"))?;
            let name = entry.name().to_string();
            if name.contains('\\') || name.contains(':') || entry.enclosed_name().is_none()
                || entry.encrypted() || entry.is_symlink() || !seen.insert(name.to_lowercase()) {
                return Err("PACKAGE_INVALID: invalid or duplicate archive member".into());
            }
            if name == crate::models::PACKAGE_MANIFEST || name.ends_with('/') {
                continue; // directory marker
            }
            // enclosed_name() rejects zip-slip (`..` traversal) — only extract contained paths.
            let rel = match entry.enclosed_name() {
                Some(p) => p.to_path_buf(),
                None => return Err(format!("PACKAGE_INVALID: unsafe archive entry: {name}")),
            };
            let outpath = work.join(rel);
            if let Some(parent) = outpath.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("PACKAGE_EXTRACT_FAILED: create {}: {e}", parent.display()))?;
            }
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&outpath)
                .map_err(|e| format!("PACKAGE_EXTRACT_FAILED: create {}: {e}", outpath.display()))?;
            let limit = if caps { entry.size().min(LEGACY_LIMIT - extracted) } else { LEGACY_LIMIT - extracted };
            let written = std::io::copy(&mut entry.take(limit+1), &mut out)
                .map_err(|e| format!("PACKAGE_EXTRACT_FAILED: extract {}: {e}", outpath.display()))?;
            if written > limit || (caps && written != limit) { return Err("PACKAGE_INVALID: extracted size mismatch".into()); }
            extracted += written;
        }
        Ok(())
    };
    if let Err(e) = extract() {
        let _ = std::fs::remove_dir_all(work);
        return Err(e);
    }
    Ok((work, name, mt_str, stem))
}
