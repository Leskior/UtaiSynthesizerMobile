//! Score → audio end-to-end proof (自己唱 / self-sing lane).
//!
//! NO existing integration test covers this path: every voice test drives
//! `rvc::run_pipeline` / `sovits::run_pipeline`, which are the COVER lane (audio → audio).
//! The singing-synthesis lane that this Android port exists for is:
//!
//!   score (lyric + note) → g2p → score2cv (ONNX) → SoVITS net_g (ONNX) → wav
//!
//! and it is entered only through `score2svc::render_score_sovits`. This test drives that
//! function directly with a real provisioned model set, so a green run proves the whole
//! chain (dictionaries, G2P, ScoreToCV, decoder) actually works on this host.
//!
//! Run:
//!   UTAI_SR_MODELS=<models dir> UTAI_SR_DICTS=<dicts dir> \
//!   cargo test --test score_render_e2e -- --ignored --nocapture
//!
//! Defaults point at the provisioned install (D:\UtaiSynthesizer).

use std::path::PathBuf;

use utai_lib::inference::engine::DeviceConfig;
use utai_lib::inference::g2p;
use utai_lib::inference::g2p_alias::PhonemeSet;
use utai_lib::inference::{InferenceManager, SovitsOptions, VoiceBackendType};

/// Root that holds `runtime/ort/onnxruntime.dll`. Override with `UTAI_SR_APP_ROOT` to point
/// at a provisioned install (the dev checkout ships no Windows ORT DLL).
fn app_root() -> PathBuf {
    std::env::var("UTAI_SR_APP_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf())
}

fn models_dir() -> PathBuf {
    std::env::var("UTAI_SR_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\UtaiSynthesizer\data\models"))
}

fn dicts_dir() -> PathBuf {
    std::env::var("UTAI_SR_DICTS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\UtaiSynthesizer\data\dictionaries"))
}

fn init_ort() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("utai_lib=info")),
        )
        .try_init();
    utai_lib::suppress_windows_dll_error_dialogs();
    utai_lib::setup_cuda_dll_paths(&app_root());
    utai_lib::init_ort_runtime(&app_root());
}

fn write_f32_wav(path: &PathBuf, samples: &[f32], sample_rate: u32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for &s in samples {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

/// One sung note. `frames` is in 50 fps DAW frames (20 ms each), the score's native clock.
fn note(lyric: &str, note_num: i64, frames: i64) -> g2p::ScoreEvt<'static> {
    // Leak-free: the test builds a handful of notes, so `Box::leak` is fine and keeps the
    // 'static lifetime that ScoreEvt<'a> wants without fighting the borrow checker.
    let l: &'static str = Box::leak(lyric.to_string().into_boxed_str());
    g2p::ScoreEvt {
        lyric: l,
        note_num,
        frames,
        lang: g2p::Lang::Ja,
        phoneme_input: None,
        phoneme_set: PhonemeSet::from_wire(None),
        es_dialect: g2p::EsDialect::from_wire(None),
        phone_edit: None,
    }
}

#[test]
#[ignore]
fn score_to_audio_end_to_end() {
    init_ort();
    g2p::set_dict_dir(dicts_dir());

    let aux = models_dir().join(utai_lib::models::AUX_DIR_NAME);
    let model_path = models_dir().join("sovits").join("teto_sovits_best.onnx");
    for p in [
        &model_path,
        &aux.join("score2cv_768.onnx"),
        &aux.join("contentvec_768l12.onnx"),
        &aux.join("rmvpe_e2e.onnx"),
        &aux.join("rmvpe_mel_filters.npy"),
    ] {
        assert!(p.is_file(), "fixture missing: {}", p.display());
    }

    let sidecar: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(model_path.with_extension("json")).expect("read sidecar"),
    )
    .expect("parse sidecar");
    let cfg: utai_lib::models::ModelConfig =
        serde_json::from_value(sidecar.clone()).expect("sidecar as ModelConfig");
    let dim = cfg.resolved_features_dim().expect("features dim");
    eprintln!("[e2e] features_dim = {}", dim);

    let mgr = InferenceManager::new();
    mgr.engine.set_device(DeviceConfig::Cpu);
    mgr.load_voice("teto", &model_path, VoiceBackendType::SoVits, 44100, None)
        .expect("load voice");
    let handle = mgr.voice_handle("teto").expect("voice handle");
    eprintln!("[e2e] voice loaded, sr = {}", handle.sample_rate);

    let s2cv_sid = mgr
        .ensure_aux_loaded_on(&aux.join("score2cv_768.onnx"), false)
        .expect("load score2cv");
    let cv_sid = mgr
        .ensure_aux_loaded_on(&aux.join("contentvec_768l12.onnx"), false)
        .expect("load contentvec");
    let rmvpe_sid = mgr
        .ensure_aux_loaded_on(&aux.join("rmvpe_e2e.onnx"), false)
        .expect("load rmvpe");
    let mel = mgr
        .load_npy(&aux.join("rmvpe_mel_filters.npy"))
        .expect("load mel filters");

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

    let model = utai_lib::inference::sovits::SovitsModel {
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

    // A short phrase: five sung vowels at a fixed pitch, 24 frames (0.48 s) each.
    let mut score: Vec<g2p::ScoreEvt> = Vec::new();
    for (i, lyr) in ["あ", "い", "う", "え", "お"].iter().enumerate() {
        score.push(note(lyr, 60 + i as i64, 24));
    }
    let total_frames: i64 = score.iter().map(|n| n.frames).sum();
    eprintln!("[e2e] score: {} notes, {} frames ({:.2}s)", score.len(), total_frames, total_frames as f64 / 50.0);

    let options = SovitsOptions::default();
    let shaping = utai_lib::inference::score2svc::ScoreShaping::default();
    let result = utai_lib::inference::score2svc::render_score_sovits(
        &model,
        &s2cv_sid,
        &score,
        dim,
        0, // cv_speaker_id
        &g2p::GlobalDicts,
        &options,
        0.1, // == commands::inference::VOCAL_FLAT_VOL (private crate const)
        shaping,
        0, // transpose
        0, // range_shift
        None,
        None,
        None,
        &|| false,
        &|_p| {},
        None,
    )
    .expect("render_score_sovits");

    let peak = result.audio.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
    let rms = (result.audio.iter().map(|&x| (x * x) as f64).sum::<f64>()
        / result.audio.len().max(1) as f64)
        .sqrt();
    let nan = result.audio.iter().any(|x| x.is_nan());
    eprintln!(
        "[e2e] out: n={} sr={} peak={:.4} rms={:.4} nan={} pre_norm_peak={:?}",
        result.audio.len(),
        result.sample_rate,
        peak,
        rms,
        nan,
        result.pre_norm_peak
    );

    let out = std::env::temp_dir().join("utai_score_render_e2e.wav");
    write_f32_wav(&out, &result.audio, result.sample_rate);
    eprintln!("[e2e] wrote {}", out.display());

    assert!(!nan, "output contains NaN");
    assert!(result.audio.len() > 0, "empty audio");
    assert!(peak > 0.0, "silent render (peak = 0)");
    assert!(rms > 1e-4, "render is effectively silent (rms = {})", rms);
}
