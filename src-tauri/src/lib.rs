// the training run.json serde_json::json! literal outgrew the default macro
// recursion limit when the S41 aug_copies key landed (the macro recurses per
// token, not per key — this is a compile-time-only knob)
#![recursion_limit = "256"]

pub mod audio;
pub mod app_update;
mod version_format;
pub const APP_VERSION: &str = env!("UTAI_APP_VERSION");
mod asset_file_state;
pub mod android_files;
pub mod android_training;
pub mod commands;
pub mod crashlog;
pub mod download;
pub mod inference;
pub mod logging;
pub mod models;
pub mod separation;
pub mod training;
pub mod util;
/// Test-only: the shared parts of the source-reading "wiring gates". Six hand-rolled comment
/// strippers already live in as many test modules; new gates use this one instead of a seventh.
#[cfg(test)]
mod wiring_gate;

use std::sync::Arc;
use tauri::Manager;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::Layer;

include!(concat!(env!("OUT_DIR"), "/utai_dict_embed.rs"));


/// [utai-android-dicts] Android only: materialise the embedded stage1 dictionaries into
/// `<app_dir>/data/dictionaries` so the rest of the boot (`sync_bundled_dictionaries`,
/// `g2p::set_dict_dir`) sees the same layout a default desktop install has.
///
/// Content-hash compare, same predicate `sync_bundled_dictionaries` uses — a stale or
/// absent file is refreshed, an identical one is left alone (18 MB of TSVs, once per boot).
/// Never fails the boot: a write error is logged and the caller carries on.
#[cfg(target_os = "android")]
pub fn provision_bundled_dictionaries(app_dir: &std::path::Path) {
    let dst_dir = app_dir.join("data").join("dictionaries");
    if UTAI_DICT_FILES.is_empty() {
        tracing::warn!("dictionary provision: no dictionaries were embedded at build time");
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&dst_dir) {
        tracing::error!("dictionary provision: cannot create {}: {e}", dst_dir.display());
        return;
    }
    let (mut written, mut kept) = (0usize, 0usize);
    for (name, bytes) in UTAI_DICT_FILES {
        let to = dst_dir.join(name);
        if let Ok(existing) = std::fs::read(&to) {
            if existing == *bytes {
                kept += 1;
                continue;
            }
        }
        let tmp = to.with_extension("tsv.provisioning");
        let ok = std::fs::write(&tmp, bytes).is_ok()
            && crate::util::rename_with_retry(&tmp, &to, "dictionary provision").is_ok();
        if ok {
            written += 1;
        } else {
            let _ = std::fs::remove_file(&tmp);
            tracing::error!("dictionary provision: failed to write {}", to.display());
        }
    }
    tracing::info!(
        "dictionary provision: {} written, {} already current ({} files total) at {}",
        written,
        kept,
        UTAI_DICT_FILES.len(),
        dst_dir.display()
    );
}

#[derive(thiserror::Error, Debug)]
pub enum UtaiError {
    #[error("Inference error: {0}")]
    Inference(String),
    #[error("Audio processing error: {0}")]
    Audio(String),
    #[error("Project error: {0}")]
    Project(String),
    #[error("Training error: {0}")]
    Training(String),
    #[error("Model error: {0}")]
    Model(String),
    #[error("Download error: {0}")]
    Download(String),
    #[error("Runtime pack error: {0}")]
    Pyenv(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

impl serde::Serialize for UtaiError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.to_string().as_ref())
    }
}

pub type Result<T> = std::result::Result<T, UtaiError>;

// ---------------------------------------------------------------------------
// [utai-android-modelsync] Android has no bundle.resources step and no adb, so the
// inference model set cannot be pushed into the app sandbox from the host the way the
// desktop installer does. The 应用宝 VM does expose one writable channel: the shared
// folder that the guest mounts at /data/share (host side: ...\AndrowsData\app).
//
// On boot, if the minimal self-sing set is missing under <data>/models, copy it from
// <SHARE>/utai-data/data/models when that path exists. Never fails the boot; every
// file is copied to a temp name first and renamed, so a torn copy self-heals next boot.
/// [utai-android-modelsync-complete] Single source for the model list, shared by the
/// completeness probe and the copy loop so the two can never disagree.
#[cfg(target_os = "android")]
fn files_all() -> [(&'static str, &'static str); 18] {
    [
        ("auxiliary", "contentvec_256l9.onnx"),
        ("auxiliary", "contentvec_768l12.onnx"),
        ("auxiliary", "rmvpe_e2e.onnx"),
        ("auxiliary", "rmvpe_mel_filters.npy"),
        ("auxiliary", "nsf_hifigan.onnx"),
        ("auxiliary", "nsf_hifigan.json"),
        ("auxiliary", "nsf_hifigan_mel.npy"),
        ("auxiliary", "score2cv_256.onnx"),
        ("auxiliary", "score2cv_256.json"),
        ("auxiliary", "score2cv_768.onnx"),
        ("auxiliary", "score2cv_768.json"),
        ("auxiliary", "NOTICE.txt"),
        ("auxiliary", "NOTICE.zh-CN.txt"),
        ("auxiliary", "autotune_a1.onnx"),
        ("auxiliary", "autotune_a1.json"),
        ("sovits", "teto_sovits_best.onnx"),
        ("sovits", "teto_sovits_best.f0.onnx"),
        ("sovits", "teto_sovits_best.json"),
    ]
}

#[cfg(target_os = "android")]
pub fn android_sync_models_from_share(data_dir: &std::path::Path) {
    const SHARE: &str = "/data/share/utai-data/data/models";
    let dst = data_dir.join("models");
    // [utai-android-modelsync-complete] A single-file probe used to short-circuit here, which
    // left a half-provisioned model dir permanently stuck (the startup dialog counts EVERY
    // aux file, so one missing member keeps the app blocked). Probe completeness instead: skip
    // only when the whole list is already present, otherwise the per-file `to.is_file()`
    // check below fills in exactly the gaps.
    let all_present = |dst: &std::path::Path| -> bool {
        files_all()
            .iter()
            .all(|(sub, name)| dst.join(sub).join(name).is_file())
    };
    if all_present(&dst) {
        return;
    }
    let src = std::path::Path::new(SHARE);
    if !src.is_dir() {
        tracing::info!("[modelsync] no shared model source at {SHARE}");
        return;
    }
    // The full aux-inference pack, not just the self-sing minimum: `asset_pack_status`
    // counts every AUX_FILES entry and the startup dialog hard-blocks on any missing one,
    // so a partial copy leaves the app stuck behind "缺少必要组件".
    let files: [(&str, &str); 18] = files_all();
    let mut copied = 0usize;
    let mut failed = 0usize;
    for (sub, name) in files {
        let from = src.join(sub).join(name);
        if !from.is_file() {
            tracing::warn!("[modelsync] missing in share: {}", from.display());
            failed += 1;
            continue;
        }
        let to_dir = dst.join(sub);
        if let Err(e) = std::fs::create_dir_all(&to_dir) {
            tracing::warn!("[modelsync] mkdir {} failed: {e}", to_dir.display());
            failed += 1;
            continue;
        }
        let to = to_dir.join(name);
        if to.is_file() {
            continue;
        }
        let tmp = to.with_extension("part");
        match std::fs::copy(&from, &tmp) {
            Ok(n) => match crate::util::rename_with_retry(&tmp, &to, "model sync") {
                Ok(()) => {
                    tracing::info!("[modelsync] copied {} ({} MB)", name, n / 1_048_576);
                    copied += 1;
                }
                Err(e) => {
                    tracing::warn!("[modelsync] rename {} failed: {e}", name);
                    let _ = std::fs::remove_file(&tmp);
                    failed += 1;
                }
            },
            Err(e) => {
                tracing::warn!("[modelsync] copy {} failed: {e}", name);
                let _ = std::fs::remove_file(&tmp);
                failed += 1;
            }
        }
    }
    tracing::info!("[modelsync] done: {} copied, {} failed", copied, failed);
}

// ---------------------------------------------------------------------------
// [utai-android-selftest] On-device proof of the self-sing lane.
//
// Desktop can run `tests/score_render_e2e.rs`; Android cannot run cargo tests, so the
// same chain (g2p -> score2cv -> SoVITS net_g) is driven here, once, right after boot,
// whenever the minimal model subset is present under <data>/models. Writes
// `<dir>/selftest.wav` and logs the same stats the desktop test asserts on.
// Never fails the boot: a missing model set is reported and skipped.
#[cfg(target_os = "android")]
/// [utai-android-ffprobe] Prove the bundled ffmpeg CLI runs on device.
///
/// Export to flac/mp3/ogg/opus/m4a shells out to ffmpeg; if the binary cannot
/// be exec'd those formats silently fail with EXPORT_FFMPEG_MISSING.  This
/// logs the resolved path, the exit status of `-encoders`, and then performs a
/// real 1-second encode so we learn whether encoding works, not just whether
/// the process starts.
#[cfg(target_os = "android")]
pub fn android_ffmpeg_probe(cache: &std::path::Path) {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let Some(ff) = crate::audio::find_ffmpeg() else {
        tracing::error!("ffmpeg probe: executable missing"); return;
    };
    let run = || -> std::result::Result<(), String> {
        let mut input = std::fs::File::open(&ff).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut block = [0u8; 65536];
        loop { let n = input.read(&mut block).map_err(|e| e.to_string())?; if n == 0 { break; } hash.update(&block[..n]); }
        let identity = format!("audio-v2-{}-{:x}", std::env::consts::ARCH, hash.finalize());
        let root = cache.join("ffmpeg-validation");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let sentinel = root.join(format!("{identity}.passed"));
        if sentinel.is_file() { tracing::info!("ffmpeg probe: verified {identity}"); return Ok(()); }
        let scratch = root.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
        let result = (|| -> std::result::Result<(), String> {
            let raw = scratch.join("tone.f32le");
            let pcm: Vec<u8> = (0..44100).flat_map(|i| {
                let sample = (i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 0.1;
                sample.to_le_bytes().into_iter().chain(sample.to_le_bytes())
            }).collect();
            std::fs::write(&raw, pcm).map_err(|e| e.to_string())?;
            for (ext, codec) in [("flac", "flac"), ("mp3", "libmp3lame"), ("ogg", "libvorbis"), ("opus", "libopus"), ("m4a", "aac")] {
                let encoded = scratch.join(format!("tone.{ext}"));
                let out = std::process::Command::new(&ff)
                    .args(["-v", "error", "-y", "-f", "f32le", "-ar", "44100", "-ac", "2", "-i"])
                    .arg(&raw).args(["-c:a", codec]).arg(&encoded).output().map_err(|e| e.to_string())?;
                if !out.status.success() || encoded.metadata().map(|m| m.len()).unwrap_or(0) == 0 {
                    return Err(format!("{ext} encode: {}", String::from_utf8_lossy(&out.stderr)));
                }
                let decoded = scratch.join(format!("{ext}.wav"));
                let out = std::process::Command::new(&ff).args(["-v", "error", "-y", "-i"])
                    .arg(&encoded).args(["-ar", "48000", "-acodec", "pcm_f32le", "-f", "wav"])
                    .arg(&decoded).output().map_err(|e| e.to_string())?;
                if !out.status.success() { return Err(format!("{ext} decode/resample: {}", String::from_utf8_lossy(&out.stderr))); }
                let audio = crate::audio::load_wav(&decoded).map_err(|e| e.to_string())?;
                let frames = audio.samples.len() / audio.channels.max(1) as usize;
                if audio.sample_rate != 48000 || !(47000..=50000).contains(&frames)
                    || audio.samples.iter().any(|v| !v.is_finite())
                    || !audio.samples.iter().any(|v| v.abs() > 0.001) {
                    return Err(format!("{ext}: invalid decoded audio"));
                }
                tracing::info!("ffmpeg probe: {ext} encode/decode/48k passed, frames={frames}");
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&scratch);
        result?;
        std::fs::write(sentinel, identity.as_bytes()).map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(e) = run() { tracing::error!("ffmpeg probe FAILED (no success marker written): {e}"); }
}

pub fn android_selftest(dir: &std::path::Path) {
    // `dir` is <data>/selftest, so its parent is the data root and the model set lives one
    // level deeper, in <data>/models (same layout `setup()` hands to AppState::new).
    let models = match dir.parent() {
        Some(p) => p.join("models"),
        None => return,
    };
    let aux = models.join(crate::models::AUX_DIR_NAME);
    let voice_onnx = models.join("sovits").join("teto_sovits_best.onnx");
    let required: Vec<std::path::PathBuf> = vec![
        voice_onnx.clone(),
        aux.join("score2cv_768.onnx"),
        aux.join("contentvec_768l12.onnx"),
        aux.join("rmvpe_e2e.onnx"),
        aux.join("rmvpe_mel_filters.npy"),
    ];
    let missing: Vec<String> = required
        .iter()
        .filter(|p| !p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    if !missing.is_empty() {
        tracing::info!("[selftest] skipped, model set incomplete: {:?}", missing);
        return;
    }

    let dicts = models.parent().map(|d| d.join("dictionaries")).unwrap_or_default();
    if dicts.is_dir() {
        crate::inference::g2p::set_dict_dir(dicts.clone());
    }

    let _ = std::fs::create_dir_all(dir);
    let out = dir.join("selftest.wav");

    let t0 = std::time::Instant::now();
    let mgr = crate::inference::InferenceManager::new();
    mgr.engine.set_device(crate::inference::engine::DeviceConfig::Cpu);

    let sidecar_text = match std::fs::read_to_string(voice_onnx.with_extension("json")) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[selftest] sidecar read failed: {e}");
            return;
        }
    };
    let sidecar: serde_json::Value = match serde_json::from_str(&sidecar_text) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("[selftest] sidecar parse failed: {e}");
            return;
        }
    };
    let cfg: crate::models::ModelConfig = match serde_json::from_value(sidecar.clone()) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("[selftest] sidecar as ModelConfig failed: {e}");
            return;
        }
    };
    let dim = match cfg.resolved_features_dim() {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("[selftest] features dim: {e}");
            return;
        }
    };
    tracing::info!("[selftest] features_dim = {}", dim);

    if let Err(e) = mgr.load_voice(
        "teto",
        &voice_onnx,
        crate::inference::VoiceBackendType::SoVits,
        44100,
        None,
    ) {
        tracing::warn!("[selftest] load_voice failed: {e}");
        return;
    }
    let handle = match mgr.voice_handle("teto") {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!("[selftest] voice_handle failed: {e}");
            return;
        }
    };
    tracing::info!("[selftest] voice loaded, sr = {}", handle.sample_rate);

    let s2cv_sid = match mgr.ensure_aux_loaded(&aux.join("score2cv_768.onnx")) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[selftest] score2cv load failed: {e}");
            return;
        }
    };
    let cv_sid = match mgr.ensure_aux_loaded(&aux.join("contentvec_768l12.onnx")) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[selftest] contentvec load failed: {e}");
            return;
        }
    };
    let rmvpe_sid = match mgr.ensure_aux_loaded(&aux.join("rmvpe_e2e.onnx")) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[selftest] rmvpe load failed: {e}");
            return;
        }
    };
    let mel = match mgr.load_npy(&aux.join("rmvpe_mel_filters.npy")) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("[selftest] mel filters load failed: {e}");
            return;
        }
    };
    tracing::info!("[selftest] sessions loaded in {:.2}s", t0.elapsed().as_secs_f32());

    let hop_size = cfg.hop_size.unwrap_or(512) as usize;
    let vol_embedding = cfg.vol_embedding.unwrap_or(false);
    let noise_channels = sidecar
        .get("noise")
        .and_then(|v| v.get("rnd_input").or_else(|| v.get("noise_input")))
        .and_then(|v| v.as_array())
        .and_then(|a| a.get(1))
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(192);
    let min_frames = sidecar
        .get("min_frames")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(6);
    let feed_uv = sidecar
        .get("inputs")
        .and_then(|v| v.as_array())
        .map(|l| l.iter().any(|v| v.as_str() == Some("uv")))
        .unwrap_or(true);
    let unit_interpolate_mode = cfg
        .unit_interpolate_mode
        .clone()
        .unwrap_or_else(|| "left".to_string());

    let model = crate::inference::sovits::SovitsModel {
        engine: &mgr.engine,
        voice_session: &handle.session_id,
        contentvec_session: &cv_sid,
        rmvpe_session: &rmvpe_sid,
        mel_filters: mel.as_ref(),
        cluster: None,
        diffusion: None,
        vocoder: None,
        f0_predictor_session: None,
        sample_rate: handle.sample_rate,
        hop_size,
        features_dim: dim,
        vol_embedding,
        phase_bins: None,
        f0d_cond_channels: None,
        feed_uv,
        spk_mix: None,
        unit_interpolate_mode,
        noise_channels,
        min_frames,
    };

    let lyrics = ["あ", "い", "う", "え", "お"];
    let mut score: Vec<crate::inference::g2p::ScoreEvt> = Vec::new();
    for (i, lyr) in lyrics.iter().enumerate() {
        score.push(crate::inference::g2p::ScoreEvt {
            lyric: lyr,
            note_num: 60 + i as i64,
            frames: 24,
            lang: crate::inference::g2p::Lang::Ja,
            phoneme_input: None,
            phoneme_set: crate::inference::g2p_alias::PhonemeSet::from_wire(None),
            es_dialect: crate::inference::g2p::EsDialect::from_wire(None),
            phone_edit: None,
        });
    }
    let total_frames: i64 = score.iter().map(|n| n.frames).sum();
    tracing::info!(
        "[selftest] score: {} notes, {} frames ({:.2}s)",
        score.len(),
        total_frames,
        total_frames as f64 / 50.0
    );

    let options = crate::inference::SovitsOptions::default();
    let shaping = crate::inference::score2svc::ScoreShaping::default();
    let t1 = std::time::Instant::now();
    let result = match crate::inference::score2svc::render_score_sovits(
        &model,
        &s2cv_sid,
        &score,
        dim,
        0,
        &crate::inference::g2p::GlobalDicts,
        &options,
        0.1,
        shaping,
        0,
        0,
        None,
        None,
        None,
        &|| false,
        &|_p| {},
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("[selftest] render_score_sovits failed: {e}");
            return;
        }
    };
    tracing::info!("[selftest] rendered in {:.2}s", t1.elapsed().as_secs_f32());

    let peak = result.audio.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
    let rms = (result.audio.iter().map(|&x| (x * x) as f64).sum::<f64>()
        / result.audio.len().max(1) as f64)
        .sqrt();
    let nan = result.audio.iter().any(|x| x.is_nan());

    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: result.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    match hound::WavWriter::create(&out, spec) {
        Ok(mut w) => {
            for &s in &result.audio {
                let _ = w.write_sample(s);
            }
            let _ = w.finalize();
            tracing::info!("[selftest] wrote {}", out.display());
            // [utai-android-export] copy() trips SELinux setattr on the 9p share;
            // plain write (create + write, no chmod) is allowed.
            match std::fs::read(&out) {
                Ok(bytes) => {
                    let share = std::path::Path::new("/data/share/utai-data/selftest.wav");
                    match std::fs::write(share, &bytes) {
                        Ok(()) => tracing::info!(
                            "[selftest] exported {} bytes to {}",
                            bytes.len(),
                            share.display()
                        ),
                        Err(e) => tracing::warn!("[selftest] export write failed: {e}"),
                    }
                }
                Err(e) => tracing::warn!("[selftest] wav re-read failed: {e}"),
            }
            match std::fs::read(&out) {
                Ok(bytes) => {
                    const ALPH: &[u8; 64] =
                        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
                    let mut enc = Vec::with_capacity(bytes.len() * 4 / 3 + 8);
                    for chunk in bytes.chunks(3) {
                        let b0 = chunk[0] as u32;
                        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
                        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
                        let n = (b0 << 16) | (b1 << 8) | b2;
                        enc.push(ALPH[((n >> 18) & 63) as usize]);
                        enc.push(ALPH[((n >> 12) & 63) as usize]);
                        enc.push(if chunk.len() > 1 {
                            ALPH[((n >> 6) & 63) as usize]
                        } else {
                            b'='
                        });
                        enc.push(if chunk.len() > 2 {
                            ALPH[(n & 63) as usize]
                        } else {
                            b'='
                        });
                    }
                    let text = String::from_utf8_lossy(&enc);
                    let total = text.len().div_ceil(3000);
                    for (i, part) in text.as_bytes().chunks(3000).enumerate() {
                        eprintln!(
                            "[wavb64] {}/{} {}",
                            i + 1,
                            total,
                            String::from_utf8_lossy(part)
                        );
                    }
                    eprintln!("[wavb64] END bytes={} b64={}", bytes.len(), text.len());
                }
                Err(e) => tracing::warn!("[selftest] wav re-read failed: {e}"),
            }
        }
        Err(e) => tracing::warn!("[selftest] wav write failed: {e}"),
    }
    tracing::info!(
        "[selftest] out: n={} sr={} peak={:.4} rms={:.4} nan={} pre_norm_peak={:?}",
        result.audio.len(),
        result.sample_rate,
        peak,
        rms,
        nan,
        result.pre_norm_peak
    );
    eprintln!(
        "[utai-selftest] DONE n={} peak={:.4} rms={:.4} nan={} out={}",
        result.audio.len(),
        peak,
        rms,
        nan,
        out.display()
    );
}

pub struct AppState {
    pub inference: inference::InferenceManager,
    pub models: models::ModelRegistry,
    pub separation: separation::SeparationManager,
    pub log_buffer: Arc<logging::LogBuffer>,
    pub cache_dir: std::path::PathBuf,
    pub app_dir: std::path::PathBuf,
    pub msst_models_dir: std::path::PathBuf,
    /// Long tasks (including Android preprocessing/training) registered through `begin_task`.
    pub active_tasks: Arc<parking_lot::Mutex<std::collections::HashMap<String, usize>>>,
}

impl AppState {
    pub fn new(
        app_dir: std::path::PathBuf,
        cache_dir: std::path::PathBuf,
        models_dir: std::path::PathBuf,
        log_buffer: Arc<logging::LogBuffer>,
    ) -> Self {
        let msst_models_dir = models_dir.join("msst");
        Self {
            inference: inference::InferenceManager::new(),
            models: models::ModelRegistry::new(models_dir),
            separation: separation::SeparationManager::new(app_dir.clone()),
            log_buffer,
            cache_dir,
            app_dir,
            msst_models_dir,
            active_tasks: Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new())),
        }
    }

    /// True while at least one task with this id is registered — for PRE-FLIGHT interlocks (S64c:
    /// begin_task is a refcount, NOT a mutex; single-flight commands
    /// must check this before registering).
    pub fn task_active(&self, id: &str) -> bool {
        self.active_tasks.lock().contains_key(id)
    }

    /// Register a long-running task under a stable id. The returned guard unregisters on drop.
    pub fn begin_task(&self, id: &str) -> TaskGuard {
        *self.active_tasks.lock().entry(id.to_string()).or_insert(0) += 1;
        TaskGuard {
            tasks: Arc::clone(&self.active_tasks),
            id: id.to_string(),
        }
    }

    /// Single-flight + heavy-job interlock for MODEL CONVERSION (S66 user rule): a torch-export
    /// python eats gigabytes of RAM, so conversions never run in parallel with each other NOR
    /// start while another resource-heavy job runs. The exclusion is deliberately one-way for
    /// separation/renders (those may START while a conversion runs); training and the audition
    /// family are excluded BOTH ways (see start_training / audition's ensure_no_convert).
    ///
    /// Atomicity (review S66): convert-vs-convert is compare-and-register under ONE
    /// active_tasks lock (a check-then-begin_task pair leaves a both-pass window — begin_task
    /// is a refcount, NOT a mutex, the S64c rule). The cross-checks run register-then-verify:
    /// the slot is visible BEFORE we verify training/audition/render idle, and those peers
    /// check task_active("convert") before committing — one side always sees the other.
    pub fn acquire_convert_slot(&self) -> std::result::Result<TaskGuard, String> {
        let guard = {
            let mut tasks = self.active_tasks.lock();
            if tasks.contains_key("convert") {
                return Err("CONVERT_BUSY".into());
            }
            *tasks.entry("convert".to_string()).or_insert(0) += 1;
            TaskGuard {
                tasks: Arc::clone(&self.active_tasks),
                id: "convert".to_string(),
            }
        };
        // Register-then-verify: dropping `guard` on a violation unregisters the slot.
        if commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
            // Generic on purpose: the flag's holder may be an audition, an export or a cleanup.
            return Err(commands::audition::BUSY_RETRY_MSG.into());
        }
        if commands::inference::voice_render_active() {
            return Err("CONVERT_RENDER_BUSY".into());
        }
        if matches!(
            self.separation.status().state,
            separation::SeparationState::LoadingModel | separation::SeparationState::Separating
        ) {
            return Err("SEPARATION_BUSY".into());
        }
        Ok(guard)
    }
}

/// RAII guard from `AppState::begin_task` — decrements the task's refcount when dropped (removing the id at
/// 0), so N concurrent same-id tasks all stay listed until the LAST finishes. Clears on normal return, `?`
/// early-return, OR panic.
pub struct TaskGuard {
    tasks: Arc<parking_lot::Mutex<std::collections::HashMap<String, usize>>>,
    id: String,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        let mut tasks = self.tasks.lock();
        if let Some(n) = tasks.get_mut(&self.id) {
            *n -= 1;
            if *n == 0 {
                tasks.remove(&self.id);
            }
        }
    }
}

const ANDROID_ORT_BUILD: &str = "android (libonnxruntime.so)";
static ORT_LOADED_BUILD: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The APK supplies libonnxruntime.so by soname. On development hosts, ort
/// resolves the host library normally, including ORT_DYLIB_PATH when supplied.
/// Only commit the options: forcing environment creation here can hang Android boot.
pub fn init_ort_runtime() {
    #[cfg(target_os = "android")]
    {
        tracing::info!("Configuring ORT from the Android native library dir (libonnxruntime.so)");
        eprintln!("[utai-boot] ort: before init()");
    }
    let _ = ort::init().commit();
    #[cfg(target_os = "android")]
    eprintln!("[utai-boot] ort: init() committed (lazy)");
    let _ = ORT_LOADED_BUILD.set(if cfg!(target_os = "android") {
        ANDROID_ORT_BUILD
    } else {
        "host (CPU)"
    });
}

/// Startup sweep of the on-disk cache (`local_data/cache`). Two policies:
///  1. `audio_cache/` — playback WAV copies of non-WAV imports are rewritten on next load, so they
///     cost nothing to regenerate: wipe the whole folder.
///  2. `cache/<segment_id>/` — per-segment workflow outputs (separation/voice-conversion) are
///     expensive to regenerate and may be referenced by saved projects, so keep recent ones and
///     enforce a budget: drop dirs older than MAX_AGE, then, if still over MAX_TOTAL_BYTES, drop
///     oldest-first (LRU by newest-file mtime) until under budget.
/// Only touches `local_data/cache`; autosaves and models live in sibling dirs.
fn cleanup_cache_on_startup(cache_dir: &std::path::Path) {
    const MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60; // 30 days
    const MAX_TOTAL_BYTES: u64 = 3 * 1024 * 1024 * 1024; // 3 GB

    let audio_cache = cache_dir.join("audio_cache");
    if audio_cache.exists() {
        match std::fs::remove_dir_all(&audio_cache) {
            Ok(()) => tracing::info!("Cache: cleared audio_cache"),
            Err(e) => tracing::warn!("Cache: failed to clear audio_cache: {}", e),
        }
    }

    let entries = match std::fs::read_dir(cache_dir) {
        Ok(e) => e,
        Err(_) => return, // no cache dir yet
    };

    let now = std::time::SystemTime::now();
    let mut dirs: Vec<(std::path::PathBuf, std::time::SystemTime, u64)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        match path.file_name().and_then(|n| n.to_str()) {
            Some("audio_cache") => continue, // already handled
            // usp_work = the open .usp's extracted media — lifecycle is owned by open_project_archive/
            // prune_usp_work + the recovery-aware removal in setup; the age/budget sweep must never eat
            // a pending recovery's files.
            Some("usp_work") => continue,
            _ => {}
        }
        // Nested per-RUN output dirs (cache/<segId>/r*/ — every render writes a fresh one so re-runs
        // never overwrite a split sibling's referenced audio): age-prune the stale ones individually,
        // or a long-lived segment's dead old runs would count against the byte budget forever while
        // its newest file keeps the whole segment dir "recent".
        if let Ok(runs) = std::fs::read_dir(&path) {
            for run in runs.flatten() {
                let rp = run.path();
                if !rp.is_dir() {
                    continue;
                }
                let (rm, _) = dir_mtime_and_size(&rp);
                if now.duration_since(rm).map(|a| a.as_secs() > MAX_AGE_SECS).unwrap_or(false) {
                    let _ = std::fs::remove_dir_all(&rp);
                    tracing::info!("Cache: pruned aged run dir {}", rp.display());
                }
            }
        }
        let (mtime, size) = dir_mtime_and_size(&path);
        // Age prune first.
        if now.duration_since(mtime).map(|a| a.as_secs() > MAX_AGE_SECS).unwrap_or(false) {
            let _ = std::fs::remove_dir_all(&path);
            tracing::info!("Cache: pruned aged segment dir {}", path.display());
            continue;
        }
        dirs.push((path, mtime, size));
    }

    // Budget prune: oldest-first until under the total-size cap.
    let mut total: u64 = dirs.iter().map(|(_, _, s)| *s).sum();
    if total > MAX_TOTAL_BYTES {
        dirs.sort_by_key(|(_, m, _)| *m); // oldest first
        for (path, _, size) in &dirs {
            if total <= MAX_TOTAL_BYTES {
                break;
            }
            let _ = std::fs::remove_dir_all(path);
            total = total.saturating_sub(*size);
            tracing::info!("Cache: budget-pruned segment dir {} ({} bytes)", path.display(), size);
        }
    }
}

/// Recursively compute a directory's total byte size and its newest contained-file mtime
/// (used as a "last activity" proxy for LRU). Returns (UNIX_EPOCH, 0) for an empty/unreadable dir.
fn dir_mtime_and_size(dir: &std::path::Path) -> (std::time::SystemTime, u64) {
    fn walk(d: &std::path::Path, newest: &mut std::time::SystemTime, size: &mut u64) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                if md.is_dir() {
                    walk(&e.path(), newest, size);
                } else {
                    *size += md.len();
                    if let Ok(m) = md.modified() {
                        if m > *newest {
                            *newest = m;
                        }
                    }
                }
            }
        }
    }
    let mut newest = std::time::SystemTime::UNIX_EPOCH;
    let mut size = 0u64;
    walk(dir, &mut newest, &mut size);
    (newest, size)
}

/// App root = the directory holding `converter/`. Resolved from the EXECUTABLE's location first
/// (stable regardless of launch context: a release exe sits next to converter/, a dev exe in
/// src-tauri/target/debug walks up to the repo root), with the old CWD probe as fallback. The
/// final fallback is the exe dir — NOT the CWD — so the data/models root can never silently move
/// with whatever directory the app happened to be launched from.
#[cfg(not(target_os = "android"))]
fn resolve_app_dir() -> std::path::PathBuf {
    let has_converter = |d: &std::path::Path| d.join("converter").join("convert.py").exists();

    // Dev builds pin to the repo root (compile-time known). S64: bundle.resources now copies
    // converter/convert.py NEXT TO THE DEBUG EXE on `tauri dev` — without this pin, the walk below
    // would hit target/debug first and silently move the dev data root there (the exact
    // "data dir drift" class the resolver exists to prevent).
    #[cfg(debug_assertions)]
    {
        if let Some(root) = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
            if has_converter(root) {
                return root.to_path_buf();
            }
        }
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    if let Some(dir) = &exe_dir {
        let mut cur = Some(dir.as_path());
        while let Some(d) = cur {
            if has_converter(d) {
                return d.to_path_buf();
            }
            cur = d.parent();
        }
    }

    let cwd = std::env::current_dir().unwrap_or_default();
    if has_converter(&cwd) {
        return cwd;
    }
    if let Some(parent) = cwd.parent() {
        if has_converter(parent) {
            return parent.to_path_buf();
        }
    }

    exe_dir.unwrap_or(cwd)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let log_dir = logging::get_log_dir();
    let _ = std::fs::create_dir_all(&log_dir);
    // S68e: move the legacy identifier-dir logs (incl. crash sentinels) into the
    // merged home BEFORE the appender opens today's file — a same-day upgrade then
    // keeps appending to the migrated file instead of forking a second one.
    logging::migrate_legacy_logs(&log_dir);

    // S67: the offset is captured once and drives BOTH the per-line timestamps and
    // the daily file roll (LocalDailyFile — tracing-appender's own rolling::daily is
    // hardwired to UTC dates/boundaries). UTC is the honest fallback.
    let tz_offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    logging::set_log_offset(tz_offset);
    let mut file_appender =
        logging::LocalDailyFile::new(log_dir.clone(), logging::LOG_PREFIX, tz_offset);
    // S172: rolled logs had no retention at all — the writer appends forever and nothing
    // ever removed one. AFTER the current file is opened, so today's is never a candidate.
    logging::prune_old_logs(
        &log_dir,
        logging::LOG_PREFIX,
        time::OffsetDateTime::now_utc().to_offset(tz_offset).date(),
    );
    // S67c: process-start divider, FILE ONLY. Same-day launches APPEND to one file, so a
    // crashed process's last line and the next launch's first line were visually
    // indistinguishable (the 07-16 community log interleaves six runs across three app
    // versions). A raw write here — BEFORE the non_blocking wrap and registry init — is
    // single-threaded (ownership then moves into NonBlocking: later direct access cannot
    // even compile), lands ahead of the banner, skips the lossy channel, and is
    // structurally invisible to the UI panel (BufferLayer only sees tracing events, and
    // the panel pipeline must never change — S67).
    {
        use std::io::Write;
        let _ = writeln!(
            file_appender,
            "\n======================== process start: UtaiSynthesizer {} (pid {}) ========================",
            APP_VERSION,
            std::process::id()
        );
    }
    let (non_blocking, file_guard) = tracing_appender::non_blocking(file_appender);
    // S68b: park the worker guard where quit paths can drop it (= drain the lossy
    // channel). app.exit(0) never runs Drop, so held-in-run() it was dead code.
    *crashlog::LOG_GUARD.lock() = Some(file_guard);

    let log_buffer = Arc::new(logging::LogBuffer::new(2000));

    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "utai=info".into());

    // The FILE log MUST be filtered too. Without a filter it captures EVERY target at EVERY
    // level — including ORT's per-tensor-allocation VERBOSE/TRACE (`execution_frame.cc` "block
    // in memory pattern…" fires thousands of times per inference). Unfiltered, a single voice
    // run wrote 80k+ lines that (a) flooded the log file and (b) backed up in the non-blocking
    // appender's in-RAM buffer to multi-GB, dragging inference to a crawl. utai stays at debug
    // for post-crash forensics; ort/symphonia/everything else only surfaces WARN+ (real problems,
    // never the per-op spam). RUST_LOG overrides both layers for deep debugging.
    let file_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "warn,utai=debug".into());

    // S67: file/stdout timestamps in LOCAL time with the UTC offset printed on every
    // line — users could never match the log PANEL's local times against the file's
    // old UTC-Z lines. Fixed 6-digit micros keep the old line width. S68b: the format
    // string moved to logging::LINE_TIME_FORMAT (shared with the panic hook's raw
    // append). NOTE: the panel's own timestamps (logging.rs BufferLayer, GetLocalTime +
    // lexicographic `since`) are untouched. File names/roll boundaries follow the same
    // offset via LocalDailyFile above.
    let timer = tracing_subscriber::fmt::time::OffsetTime::new(tz_offset, logging::LINE_TIME_FORMAT);

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_timer(timer.clone())
                .with_filter(env_filter),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false)
                .with_timer(timer)
                .with_filter(file_filter),
        )
        .with(logging::BufferLayer::new(Arc::clone(&log_buffer)))
        .init();

    // UtcOffset's Display prints "+08:00:00" (seconds included) — format hh:mm ourselves
    // so the banner matches the per-line "(UTC+08:00)" style.
    let offset_label = format!(
        "{}{:02}:{:02}",
        if tz_offset.is_negative() { '-' } else { '+' },
        tz_offset.whole_hours().abs(),
        tz_offset.minutes_past_hour().abs()
    );
    tracing::info!(
        "UtaiSynthesizer {} starting (pid {}) — logs: {} (timestamps local, UTC{})",
        APP_VERSION,
        std::process::id(),
        log_dir.display(),
        offset_label
    );

    // S68b crash forensics: panics reach the log file even under panic=abort (release
    // has no hook otherwise — a Rust panic died stderr-only, indistinguishable from an
    // OS kill), and an unclean previous exit triggers a Windows-Event-Log autopsy
    // (Application Error 1000 / display-reset 4101 disambiguate the silent-death
    // classes our own log structurally cannot).
    crashlog::install_panic_hook(log_dir.clone(), tz_offset);
    crashlog::report_previous_session(&log_dir);

    #[cfg(not(target_os = "android"))]
    let app_dir_early = resolve_app_dir();
    init_ort_runtime();

    #[cfg(target_os = "android")]
    {
        let (total_mb, available_mb) = inference::engine::system_memory_mb();
        tracing::info!("Hardware: physical RAM {total_mb} MB (available {available_mb} MB)");
    }

    tauri::Builder::default()
        .plugin(android_files::init())
        .plugin(android_training::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .setup(move |app| {
            eprintln!("[utai-boot] setup() entered");
        // [utai-android] app_dir: there is no exe-adjacent install tree on Android, so root the
        // data/models/cache tree at the app's private dir instead of resolve_app_dir()'s fallback
        // (which would be the read-only native library dir).
        // [utai-android-pathapi] The Tauri path API dispatches a JNI call to the Android main
        // thread; setup() already runs on that thread, so app.path().app_data_dir() deadlocks
        // (the webview never appears and the boot stalls right after ORT init). Derive the app
        // dir from our own process package/user instead; no blocking JNI dispatch.
        #[cfg(target_os = "android")]
        let app_dir_early = {
            let dir = logging::android_app_dir();
            tracing::info!("Android app dir: {}", dir.display());
            dir
        };
            // Big growable files (models + cache) live under the DATA ROOT — default app_dir/data (next
            // to the program, NOT C: AppData; these reach tens of GB). Resolved from config BEFORE
            // deriving the dirs (so a user-set drive takes effect); changing it requires a restart.
            let mut data_dir = commands::settings::resolve_data_dir(&app_dir_early);
            // Legacy fallback: existing installs kept data under AppData. ONLY when the user hasn't set a
            // custom dir (data_dir is still the default app_dir/data) and it has no models yet but the old
            // AppData location does, fall back to AppData so upgraders don't "lose" their models — the
            // settings UI then prompts them to migrate off C:.
            // [utai-android-pathapi] app_local_data_dir() is another main-thread JNI dispatch --
            // never call it from setup() on Android. There is no legacy AppData tree there either.
            #[cfg(desktop)]
            if data_dir == app_dir_early.join("data") && !data_dir.join("models").exists() {
                if let Ok(appdata) = app.path().app_local_data_dir() {
                    if appdata.join("models").exists() {
                        tracing::warn!("Using legacy AppData data dir ({}); migrate via Settings", appdata.display());
                        data_dir = appdata;
                    }
                }
            }
            // S76: fold every pre-project training workspace into the project layout. MUST run
            // before the reclaim below (which can copy legacy-shaped trees in from an old root)
            // and before anything opens a handle under <data>/training — at this point in setup
            // nothing has, and no training can have been started. Never fails the boot: an
            // undecidable directory is flagged, a torn one is rolled back and retried next boot.
            // …and then the whole layout chain (legacy → `pools/<identity>/` → `runs/<id>/`).
            // ★§F2⒝ ④d 笔 2 — 顺序住在 `training::migrate_layouts` 里,不在这里:同一条链有
            // 两个调用点(这里,以及换数据根时对旧根),而「加一步漏掉一个调用点」的后果是
            // 整棵 `training/` 子树既不合并也不删除。一个函数,两处调用,漏不掉。
            training::migrate_layouts(&data_dir);
            // Reclaim delete staging dirs a previous session could not finish removing (locked
            // file, crash, forced quit). Same window as the migration: nothing holds a handle
            // under <data>/training yet.
            training::tproject::sweep_tombstones(&data_dir);
            // S68c: a completed data-dir migration leaves the OLD tree marked for reclaim — finish
            // it now, on the first boot that runs on the NEW root (this process holds zero handles
            // into the old tree at this point; the worker delta-syncs stragglers before deleting).
            commands::settings::spawn_pending_data_dir_delete(app_dir_early.clone(), data_dir.clone());
            // S101 (S83 distribution fault): refresh the data root's stage1 dictionaries from the
            // bundled install copy. SYNCHRONOUS on purpose — g2p loads a dictionary lazily and
            // `Box::leak`s it for the process lifetime, so a background sync could race the first
            // render and pin a stale one. No-op on a default install (same directory) and in dev.
            // [utai-android-dicts] Android: the desktop bundle.resources step does not exist here.
        #[cfg(target_os = "android")]
        provision_bundled_dictionaries(&app_dir_early);
        commands::settings::sync_bundled_dictionaries(&app_dir_early, &data_dir);
            let cache_dir = data_dir.join("cache");
            let models_dir = data_dir.join("models");
            let _ = std::fs::create_dir_all(&cache_dir);
            #[cfg(target_os = "android")]
            {
                // Keep process-wide staging outside the workflow cache: the startup
                // age/budget sweep treats an empty directory as ancient and deletes it.
                // That used to remove TMPDIR before the first SAF save or audio export.
                let temp = app.path().cache_dir()?.join("utai-tmp");
                std::fs::create_dir_all(&temp)?;
                std::env::set_var("TMPDIR", &temp);
            }
            let _ = std::fs::create_dir_all(&models_dir);
            // S64b migration: the shared-model dir used to be `models/aux` — a reserved Windows
            // device name most systems can't even create (beta testers: os error 267/1200); only
            // relaxed Win11 builds (the dev machine) ever had one. Rename it where it exists.
            {
                let old_aux = models_dir.join("aux");
                let new_aux = models_dir.join(models::AUX_DIR_NAME);
                if old_aux.is_dir() && !new_aux.exists() {
                    match std::fs::rename(&old_aux, &new_aux) {
                        Ok(()) => tracing::info!("migrated models/aux -> models/{}", models::AUX_DIR_NAME),
                        Err(e) => tracing::warn!("models/aux migration failed: {e}"),
                    }
                }
            }
            // Sweep stale on-disk caches on startup (background thread — don't block window show).
            // This is also the crash/power-loss recovery path: a startup sweep always runs, unlike a
            // shutdown hook that wouldn't fire on a hard exit.
            {
                let cd = cache_dir.clone();
                // usp_work (extracted .usp archives) is NOT wiped in-session anymore (a failed open must
                // never destroy the still-open project's media — see open_project_archive). Reclaim it
                // here instead, but ONLY when no autosave recovery is pending: a crash-recovered
                // .usp-opened project's media lives in usp_work and must survive until recovery resolves.
                let recovery_pending = app_dir_early.join("autosave.json").exists();
                std::thread::spawn(move || {
                    if !recovery_pending {
                        let usp_work = cd.join("usp_work");
                        if usp_work.exists() {
                            match std::fs::remove_dir_all(&usp_work) {
                                Ok(()) => tracing::info!("Cache: cleared usp_work (no recovery pending)"),
                                Err(e) => tracing::warn!("Cache: failed to clear usp_work: {}", e),
                            }
                        }
                    }
                    cleanup_cache_on_startup(&cd);
                });
            }
            // Model avatars render via the asset protocol (asset.localhost). The models dir is
            // user-movable (data-root setting), so the static tauri.conf.json scope can't know it —
            // extend the scope at runtime once the real dir is resolved.
            if let Err(e) = app.asset_protocol_scope().allow_directory(&models_dir, true) {
                tracing::warn!("Failed to add models dir to asset protocol scope: {}", e);
            }
            let state = Arc::new(AppState::new(app_dir_early, cache_dir, models_dir, Arc::clone(&log_buffer)));
            commands::settings::load_and_apply_config(&state);
            crate::inference::android_runtime::initialize(&state.app_dir);
            // Reclaim idle inference sessions. The next use reloads them on demand.
            // In-flight separation refreshes activity per chunk.
            {
                let st = Arc::clone(&state);
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(30));
                    st.inference.engine.release_if_idle(std::time::Duration::from_secs(60));
                });
            }
            app.manage(state);
            // [utai-android-selftest] prove the self-sing lane on device (off the main
            // thread: session creation blocks for tens of seconds and setup() must return
            // so the webview can paint).
            #[cfg(target_os = "android")]
            {
                let dd = data_dir.clone();
                std::thread::spawn(move || {
                    // Diagnostics are opt-in. Normal phone launches do no VM sync or synthetic render.
                    let marker = "android_diagnostics";
                    if !dd.join(marker).is_file()
                        && !std::path::Path::new("/data/share/utai-data").join(marker).is_file()
                    { return; }
                    android_sync_models_from_share(&dd);
                    // [utai-android-ep-ab] A strict same-binary A/B of the accelerator
                    // chain. Two identical renders in one process: first with the chain
                    // forced OFF (plain CPU, the pre-patch behaviour), then with `auto`
                    // (XNNPACK -> NNAPI -> CPU). Comparing 0.282 against 0.563 from an
                    // older ORT build proved nothing — the host's own load moves RTF by
                    // more than the chain does. Each pass builds its own
                    // InferenceManager, so the sessions really do carry the pass's chain.
                    // Gate on a share FILE: an Android app gets no environment
                    // variables from the outside (same constraint `android_ep_mode`
                    // works around). Host: create
                    // `...\AndrowsData\app\utai-data\selftest_ab`, relaunch, then
                    // delete it to stop paying double on every boot.
                    let ab = std::path::Path::new("/data/share/utai-data/selftest_ab").is_file();
                    if ab {
                        std::env::set_var("UTAI_ANDROID_EP", "off");
                        eprintln!("[selftest-ab] pass=off begin");
                        android_selftest(&dd.join("selftest_off"));
                        eprintln!("[selftest-ab] pass=off end");
                        std::env::set_var("UTAI_ANDROID_EP", "auto");
                        eprintln!("[selftest-ab] pass=auto begin");
                        android_selftest(&dd.join("selftest"));
                        eprintln!("[selftest-ab] pass=auto end");
                    } else {
                        android_selftest(&dd.join("selftest"));
                    }
                    // [utai-android-ffprobe] the synth lane is proven; now prove the
                    // bundled ffmpeg CLI is exec'able and can encode, which is what
                    // flac/mp3/ogg/opus/m4a export depends on.
                    android_ffmpeg_probe(&dd.join("cache"));
                });
            }
            eprintln!("[utai-boot] setup() completed");

            // `app.windows` is empty so Android can inject its platform flag before page
            // scripts run. The activity only hosts a surface; create the webview explicitly.
            // [utai-android-webview]
            #[cfg(mobile)]
            {
                if app.get_webview_window("main").is_none() {
                    let url = tauri::WebviewUrl::App("index.html".into());

                    match tauri::WebviewWindowBuilder::new(app, "main", url)
                        .initialization_script("window.__UTAI_ANDROID__ = true;")
                        .build()
                    {
                        Ok(_) => eprintln!("[utai-boot] mobile webview window created"),
                        Err(e) => eprintln!("[utai-boot] mobile webview create failed: {e}"),
                    }
                } else {
                    eprintln!("[utai-boot] mobile webview window already exists");
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::update::check_android_update,
            commands::inference::run_rvc,
            commands::inference::run_sovits,
            commands::inference::render_vocal_segment,
            commands::inference::run_autotune,
            commands::inference::validate_lyrics,
            commands::inference::preview_vocal_phonemes,
            commands::inference::cancel_voice,
            commands::inference::detect_f0,
            commands::inference::analyze_scale_quality,
            commands::inference::get_default_vocoder_info,
            commands::import::import_score_file,
            commands::export_score::export_score_files,
            commands::export_audio::export_audio_pcm_begin,
            commands::export_audio::export_audio_pcm_chunk_b64,
            commands::export_audio::export_audio_encode,
            commands::export_audio::export_audio_discard,
            commands::project::save_project_archive,
            commands::project::open_project_archive,
            commands::project::prune_usp_work,
            commands::project::path_exists,
            commands::project::write_autosave,
            commands::project::read_autosave,
            commands::project::clear_autosave,
            commands::audition::render_model_audition,
            commands::audition::render_candidate_scale,
            commands::audition::set_candidate_vocal_range,
            commands::models::list_models,
            commands::models::import_model,
            commands::models::export_model,
            commands::models::export_model_community,
            commands::models::has_community_source,
            commands::models::import_model_package,
            commands::models::delete_model,
            commands::models::set_model_avatar,
            commands::models::set_model_vocal_range,
            commands::audio::load_audio_file,
            commands::audio::probe_audio_duration,
            commands::audio::transpose_audio,
            commands::audio::ensure_cache_dir,
            commands::audio::assemble_vocal_blocks,
            commands::audio::window_vocal_workflow_audio,
            commands::audio::analyze_segment_tempo,
            commands::audio::stretch_segment_audio,
            commands::storage::get_storage_report,
            commands::storage::cleanup_render_cache,
            commands::storage::cleanup_logs,
            commands::files::materialize_uri,
            android_files::android_document_picker,
            android_files::android_document_info,
            android_files::android_open_external_url,
            commands::midi_extract::extract_midi_from_audio,
            commands::midi_extract::cancel_midi_extract,
            commands::midi_extract::midi_extract_status,
            commands::midi_extract::download_game_package,
            commands::midi_extract::delete_game_package,
            commands::separation::run_msst_separation,
            commands::separation::get_separation_status,
            commands::separation::cancel_separation,
            commands::msst_models::get_msst_models_dir,
            commands::msst_models::list_msst_models,
            commands::msst_models::download_msst_model,
            commands::msst_models::delete_msst_model,
            commands::msst_models::import_local_msst_model,
            commands::logs::get_recent_logs,
            commands::logs::get_logs_since,
            commands::logs::log_message,
            commands::logs::log_frontend_events,
            commands::logs::get_log_file_path,
            commands::logs::export_logs,
            commands::android_inference::get_android_inference_config,
            commands::android_inference::set_android_inference_config,
            commands::settings::get_data_dir_issue,
            commands::settings::get_config_issue,
            commands::settings::fetch_mirror_list,
            commands::assets::asset_pack_status,
            commands::assets::download_asset_pack,
            commands::assets::cancel_asset_pack_download,
            commands::mobile_training::get_rvc_mobile_capabilities,
            commands::mobile_training::start_rvc_mobile_preprocessing,
            commands::mobile_training::get_rvc_mobile_job,
            commands::mobile_training::get_rvc_mobile_training_details,
            commands::mobile_training::control_rvc_mobile_job,
            commands::mobile_training::list_rvc_mobile_datasets,
            commands::mobile_training::list_rvc_mobile_dataset_files,
            commands::mobile_training::export_rvc_mobile_dataset,
            commands::mobile_training::start_rvc_mobile_training,
            commands::settings::bundled_integrity_report,
            commands::settings::dictionary_fingerprint,
        ])
        .build(tauri::generate_context!())
        .expect("Failed to build UtaiSynthesizer")
        .run(|_app, _event| {});
}
