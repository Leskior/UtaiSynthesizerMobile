//! Native, Android-safe first stage of RVC-v2 dataset preprocessing.
//!
//! This module deliberately contains no Python/process launch. It ports the desktop
//! RVC slicer state machine and 40 kHz one-pass high-pass; decode/resampling and model
//! feature extraction are separate stages with their own artifact/version checks.
use crate::inference::features::highpass_48hz_40k_training;
use std::path::Path;

const TARGET_SR: usize = 40_000;
const THRESHOLD_DB: f64 = -42.0;
const MIN_LENGTH_MS: usize = 1_500;
const MIN_INTERVAL_MS: usize = 400;
const HOP_MS: usize = 15;
const MAX_SILENCE_MS: usize = 500;
const SLICE_SECONDS: f64 = 3.7;
const OVERLAP_SECONDS: f64 = 0.3;

#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedSlice {
    /// The desktop `0_gt_wavs` samples, still f64 until the writer's f32 conversion.
    pub samples: Vec<f64>,
    /// Original file index and per-file slice index, including desktop-compatible holes.
    pub source_index: usize,
    pub slice_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreprocessError {
    WrongSampleRate(usize),
    EmptyAudio,
    NonFiniteAudio,
}

impl std::fmt::Display for PreprocessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongSampleRate(rate) => write!(f, "RVC_MOBILE_EXPECTED_40KHZ:{rate}"),
            Self::EmptyAudio => f.write_str("RVC_MOBILE_EMPTY_AUDIO"),
            Self::NonFiniteAudio => f.write_str("RVC_MOBILE_NONFINITE_AUDIO"),
        }
    }
}

impl std::error::Error for PreprocessError {}

/// Match the librosa RMS framing used by desktop slicer2: center=True and constant-zero
/// padding. The framed RMS sequence has `floor(samples / hop) + 1` entries.
fn centered_rms(samples: &[f64], frame: usize, hop: usize) -> Vec<f64> {
    if frame == 0 || hop == 0 {
        return Vec::new();
    }
    let n = samples.len() / hop + 1;
    let half = frame / 2;
    let mut prefix = Vec::with_capacity(samples.len() + 1);
    prefix.push(0.0f64);
    for &sample in samples {
        let square = sample * sample;
        prefix.push(prefix.last().copied().unwrap_or(0.0) + square);
    }
    (0..n)
        .map(|index| {
            // Keep the centered frame's signed start: clipping a negative start to zero
            // before adding `frame` incorrectly counts too many samples at the left edge.
            let start = index as isize * hop as isize - half as isize;
            let end = start + frame as isize;
            let lo = start.max(0).min(samples.len() as isize) as usize;
            let hi = end.max(0).min(samples.len() as isize) as usize;
            let sum = if hi > lo { prefix[hi] - prefix[lo] } else { 0.0 };
            (sum / frame as f64).sqrt()
        })
        .collect()
}

fn first_argmin(values: &[f64]) -> usize {
    let mut best = 0;
    for i in 1..values.len() {
        if values[i] < values[best] {
            best = i;
        }
    }
    best
}

/// Port of the desktop RVC `Slicer.slice` silence state machine.
/// Returns [start_sample, end_sample) ranges and retains at most the configured silence.
fn slice_ranges(audio: &[f64]) -> Vec<(usize, usize)> {
    let hop = (TARGET_SR * HOP_MS + 500) / 1000;
    let min_length = ((TARGET_SR * MIN_LENGTH_MS + 500) / 1000 + hop / 2) / hop;
    let min_interval_samples = (TARGET_SR * MIN_INTERVAL_MS + 500) / 1000;
    let min_interval = (min_interval_samples + hop / 2) / hop;
    let max_silence_samples = (TARGET_SR * MAX_SILENCE_MS + 500) / 1000;
    let max_silence = (max_silence_samples + hop / 2) / hop;
    let win = min_interval_samples.min(4 * hop);
    let rms = centered_rms(audio, win, hop);
    let threshold = 10f64.powf(THRESHOLD_DB / 20.0);

    let mut tags = Vec::<(usize, usize)>::new();
    let mut silence_start = None;
    let mut clip_start = 0usize;
    for (i, value) in rms.iter().copied().enumerate() {
        if value < threshold {
            if silence_start.is_none() {
                silence_start = Some(i);
            }
            continue;
        }
        let Some(silence) = silence_start else { continue };
        let leading = silence == 0 && i > max_silence;
        let middle = i - silence >= min_interval && i - clip_start >= min_length;
        if !leading && !middle {
            silence_start = None;
            continue;
        }
        let (left, right) = if i - silence <= max_silence {
            let pos = silence + first_argmin(&rms[silence..=i]);
            if silence == 0 { (0, pos) } else { (pos, pos) }
        } else if i - silence <= max_silence * 2 {
            let pos = i - max_silence + first_argmin(&rms[i - max_silence..=silence + max_silence]);
            let pos_l = silence + first_argmin(&rms[silence..=silence + max_silence]);
            let pos_r = i - max_silence + first_argmin(&rms[i - max_silence..=i]);
            if silence == 0 { (0, pos_r) } else { (pos_l.min(pos), pos_r.max(pos)) }
        } else {
            let pos_l = silence + first_argmin(&rms[silence..=silence + max_silence]);
            let pos_r = i - max_silence + first_argmin(&rms[i - max_silence..=i]);
            if silence == 0 { (0, pos_r) } else { (pos_l, pos_r) }
        };
        tags.push((left, right));
        clip_start = right;
        silence_start = None;
    }
    if let Some(silence) = silence_start {
        let total_frames = rms.len();
        if total_frames - silence >= min_interval {
            let end = (silence + max_silence).min(total_frames);
            let pos = silence + first_argmin(&rms[silence..=end]);
            tags.push((pos, total_frames + 1));
        }
    }

    if tags.is_empty() {
        return vec![(0, audio.len())];
    }
    let to_sample = |frame: usize| frame.saturating_mul(hop).min(audio.len());
    let mut ranges = Vec::new();
    if tags[0].0 > 0 {
        ranges.push((0, to_sample(tags[0].0)));
    }
    for pair in tags.windows(2) {
        let start = to_sample(pair[0].1);
        let end = to_sample(pair[1].0);
        if end > start { ranges.push((start, end)); }
    }
    if tags.last().is_some_and(|tag| tag.1 < rms.len()) {
        let start = to_sample(tags.last().unwrap().1);
        if audio.len() > start { ranges.push((start, audio.len())); }
    }
    ranges
}

fn normalize(slice: &[f64]) -> Option<Vec<f64>> {
    let peak = slice.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if !peak.is_finite() || peak <= 1e-12 || peak > 2.5 || slice.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(slice.iter().map(|v| (v / peak) * (0.9 * 0.75) + 0.25 * v).collect())
}

/// Filter, silence-slice, overlap-window, and apply the desktop 0.9 / 0.75 mixed peak
/// normalization to a mono 40 kHz waveform. This is an isolated preprocessing stage;
/// it does not publish output files or mutate an existing dataset.
pub fn preprocess_40k_mono(audio: &[f32], sample_rate: usize, source_index: usize) -> Result<Vec<NormalizedSlice>, PreprocessError> {
    if sample_rate != TARGET_SR { return Err(PreprocessError::WrongSampleRate(sample_rate)); }
    if audio.is_empty() { return Err(PreprocessError::EmptyAudio); }
    if audio.iter().any(|v| !v.is_finite()) { return Err(PreprocessError::NonFiniteAudio); }
    let filtered = highpass_48hz_40k_training(audio);
    // Desktop's short-audio comparison is waveform sample-count versus min_length frames;
    // retain this compatibility quirk instead of silently changing its boundary.
    let mut pieces = if filtered.len() <= 100 { vec![(0, filtered.len())] } else { slice_ranges(&filtered) };
    if pieces.is_empty() { pieces.push((0, filtered.len())); }

    let regular_samples = (TARGET_SR as f64 * (SLICE_SECONDS - OVERLAP_SECONDS)) as usize;
    let target_samples = (TARGET_SR as f64 * SLICE_SECONDS) as usize;
    let tail_samples = ((SLICE_SECONDS + OVERLAP_SECONDS) * TARGET_SR as f64) as usize;
    let mut out = Vec::new();
    let mut idx1 = 0usize;
    for (begin, end) in pieces {
        let chunk = &filtered[begin.min(filtered.len())..end.min(filtered.len())];
        let mut i = 0usize;
        loop {
            let start = regular_samples.saturating_mul(i);
            i += 1;
            if chunk.len().saturating_sub(start) > tail_samples {
                let stop = start.saturating_add(target_samples).min(chunk.len());
                if let Some(samples) = normalize(&chunk[start..stop]) {
                    out.push(NormalizedSlice { samples, source_index, slice_index: idx1 });
                }
                idx1 += 1;
            } else {
                let tail = &chunk[start.min(chunk.len())..];
                idx1 += 1;
                if let Some(samples) = normalize(tail) {
                    out.push(NormalizedSlice { samples, source_index, slice_index: idx1 });
                }
                break;
            }
        }
    }
    Ok(out)
}

/// Decode one source through the app's bundled FFmpeg/symphonia path, build the desktop
/// 40k and 16k WAV products, and publish each file with temp+rename inside the caller's
/// private staging directory. The caller publishes the whole dataset only after all
/// subsequent f0/content/index products and the final manifest are ready.
pub fn preprocess_source_file(path: &Path, pool_root: &Path, source_index: usize) -> Result<usize, String> {
    let decoded = crate::audio::load_audio_at_rate(path, TARGET_SR as u32)
        .map_err(|e| format!("RVC_MOBILE_DECODE_FAILED: {e}"))?;
    let mono = crate::audio::resample::to_mono(&decoded);
    if mono.channels != 1 || mono.sample_rate as usize != TARGET_SR {
        return Err("RVC_MOBILE_AUDIO_CONTRACT_FAILED".into());
    }
    let slices = preprocess_40k_mono(&mono.samples, TARGET_SR, source_index)
        .map_err(|e| e.to_string())?;
    if slices.is_empty() {
        return Err("RVC_MOBILE_NO_USABLE_SLICES".into());
    }
    let wav40_dir = pool_root.join("0_gt_wavs");
    let wav16_dir = pool_root.join("1_16k_wavs");
    std::fs::create_dir_all(&wav40_dir).map_err(|e| format!("RVC_MOBILE_MKDIR_FAILED: {e}"))?;
    std::fs::create_dir_all(&wav16_dir).map_err(|e| format!("RVC_MOBILE_MKDIR_FAILED: {e}"))?;
    for slice in &slices {
        let stem = format!("{}_{}", slice.source_index, slice.slice_index);
        let wav40 = wav40_dir.join(format!("{stem}.wav"));
        let wav40_part = wav40_dir.join(format!(".{stem}.wav.part"));
        let floats: Vec<f32> = slice.samples.iter().map(|&v| v as f32).collect();
        crate::audio::save_wav_f32(&wav40_part, &crate::audio::AudioBuffer::new_mono(floats, TARGET_SR as u32))
            .map_err(|e| format!("RVC_MOBILE_WRITE_40K_FAILED: {e}"))?;
        crate::util::rename_with_retry(&wav40_part, &wav40, "RVC 40k slice")
            .map_err(|e| format!("RVC_MOBILE_PUBLISH_40K_FAILED: {e}"))?;

        // Desktop librosa resamples the original f64 filtered/normalized slice after writing
        // the separate f32 40k file. Feed f64 directly to FFmpeg's soxr filter to preserve
        // that precision boundary; never derive 16k samples from a rounded or clipped file.
        let samples16 = resample_f64_to_16k_soxr(&slice.samples)
            .map_err(|e| format!("RVC_MOBILE_RESAMPLE_16K_FAILED: {e}"))?;
        if samples16.len() < 400 {
            return Err("RVC_MOBILE_16K_SLICE_INVALID".into());
        }
        let wav16 = wav16_dir.join(format!("{stem}.wav"));
        let wav16_part = wav16_dir.join(format!(".{stem}.wav.part"));
        crate::audio::save_wav_f32(&wav16_part, &crate::audio::AudioBuffer::new_mono(samples16, 16_000))
            .map_err(|e| format!("RVC_MOBILE_WRITE_16K_FAILED: {e}"))?;
        crate::util::rename_with_retry(&wav16_part, &wav16, "RVC 16k slice")
            .map_err(|e| format!("RVC_MOBILE_PUBLISH_16K_FAILED: {e}"))?;
    }
    Ok(slices.len())
}

fn resample_f64_to_16k_soxr(samples: &[f64]) -> Result<Vec<f32>, String> {
    use std::io::Write;
    use std::process::Stdio;
    let ffmpeg = crate::audio::find_ffmpeg().ok_or("FFMPEG_NOT_FOUND")?;
    let mut bytes = Vec::with_capacity(samples.len().saturating_mul(8));
    for &sample in samples { bytes.extend_from_slice(&sample.to_le_bytes()); }
    let run = |resample: &[&str]| -> Result<std::process::Output, String> {
        let mut command = std::process::Command::new(&ffmpeg);
        command.args(["-nostdin", "-f", "f64le", "-ar", "40000", "-ac", "1", "-i", "pipe:0"])
            .args(resample).args(["-f", "f32le", "-acodec", "pcm_f32le", "-v", "error", "pipe:1"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::util::hide_console(&mut command);
        let mut process = command.spawn().map_err(|e| format!("FFMPEG_START_FAILED: {e}"))?;
        let mut stdin = process.stdin.take().ok_or("FFMPEG_STDIN_UNAVAILABLE")?;
        // A full 3.7-second slice exceeds the capacities of both pipes. Drain
        // stdout/stderr while feeding stdin, not after the whole input is written.
        let (output, written) = std::thread::scope(|scope| {
            let bytes = &bytes;
            let writer = scope.spawn(move || stdin.write_all(bytes));
            let output = process.wait_with_output();
            (output, writer.join())
        });
        let output = output.map_err(|e| format!("FFMPEG_WAIT_FAILED: {e}"))?;
        if output.status.success() {
            written.map_err(|_| "FFMPEG_STDIN_UNAVAILABLE")?.map_err(|e| format!("FFMPEG_INPUT_FAILED: {e}"))?;
        }
        Ok(output)
    };
    let mut output = run(&["-af", "aresample=16000:resampler=soxr:precision=28"])?;
    if !output.status.success() {
        tracing::debug!(error = %String::from_utf8_lossy(&output.stderr), "mobile RVC soxr attempt failed");
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| tracing::warn!("mobile RVC soxr attempt failed; retrying with swresample (16000 Hz)"));
        output = run(&["-ar", "16000"])?;
    }
    if !output.status.success() { return Err(format!("RVC_MOBILE_RESAMPLE_16K_FAILED: {}", String::from_utf8_lossy(&output.stderr))); }
    if output.stdout.len() % 4 != 0 { return Err("FFMPEG_OUTPUT_LENGTH_INVALID".into()); }
    Ok(output.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

/// Desktop RVC's coarse f0 bucket conversion, keeping the NumPy f32 operation order
/// and ties-to-even rounding. This is intentionally separate from the inference helper,
/// whose half-away rounding was kept for runtime compatibility with already-shipped models.
pub fn training_f0_to_coarse(f0_hz: f32) -> i64 {
    let mel_min = 1127.0f32 * (1.0f32 + 50.0f32 / 700.0f32).ln();
    let mel_max = 1127.0f32 * (1.0f32 + 1100.0f32 / 700.0f32).ln();
    let mel = 1127.0f32 * (1.0f32 + f0_hz / 700.0f32).ln();
    let value = if mel > 0.0 {
        (mel - mel_min) * 254.0f32 / (mel_max - mel_min) + 1.0f32
    } else {
        mel
    };
    value.clamp(1.0, 255.0).round_ties_even() as i64
}

fn read_mobile_slice(wav16_path: &Path) -> Result<crate::audio::AudioBuffer, String> {
    let audio = crate::audio::load_wav(wav16_path).map_err(|e| format!("RVC_MOBILE_READ_16K_FAILED: {e}"))?;
    if audio.sample_rate != 16_000 || audio.channels != 1 || audio.samples.len() < 400 {
        return Err("RVC_MOBILE_16K_SLICE_INVALID".into());
    }
    if audio.samples.iter().any(|v| !v.is_finite()) {
        return Err("RVC_MOBILE_16K_NONFINITE".into());
    }
    Ok(audio)
}

fn write_mobile_product(path: &Path, data: &impl ndarray_npy::WriteNpyExt) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().ok_or("RVC_MOBILE_BAD_SLICE_NAME")?)
        .map_err(|e| format!("RVC_MOBILE_MKDIR_FAILED: {e}"))?;
    let part = path.with_extension("npy.part");
    ndarray_npy::write_npy(&part, data).map_err(|e| format!("RVC_MOBILE_NPY_WRITE_FAILED: {e}"))?;
    crate::util::rename_with_retry(&part, path, "RVC feature product")
        .map_err(|e| format!("RVC_MOBILE_NPY_PUBLISH_FAILED: {e}"))
}

/// Extract the desktop RVC v2 100-fps RMVPE pitch products for one slice.
pub fn extract_mobile_slice_pitch(
    inference: &crate::inference::InferenceManager, models_dir: &Path, pool_root: &Path, wav16_path: &Path,
) -> Result<(), String> {
    use ndarray::Array1;
    let audio = read_mobile_slice(wav16_path)?;
    let auxiliary = models_dir.join(crate::models::AUX_DIR_NAME);
    let rmvpe_path = auxiliary.join("rmvpe_e2e.onnx");
    let mel_path = auxiliary.join("rmvpe_mel_filters.npy");
    for path in [&rmvpe_path, &mel_path] {
        if !path.is_file() { return Err(format!("RVC_MOBILE_AUX_REQUIRED: {}", path.display())); }
    }
    let rmvpe = inference.ensure_aux_loaded(&rmvpe_path).map_err(|e| format!("RVC_MOBILE_RMVPE_LOAD_FAILED: {e}"))?;
    let mel = inference.load_npy(&mel_path).map_err(|e| format!("RVC_MOBILE_RMVPE_MEL_FAILED: {e}"))?;
    let f0 = crate::inference::f0::rmvpe_detect_chunked(
        &inference.engine, &rmvpe, &mel, &audio.samples, 0.03,
    ).map_err(|e| format!("RVC_MOBILE_RMVPE_FAILED: {e}"))?;
    if f0.is_empty() || f0.iter().any(|v| !v.is_finite()) {
        return Err("RVC_MOBILE_RMVPE_INVALID".into());
    }
    let coarse = Array1::from_iter(f0.iter().copied().map(training_f0_to_coarse));
    let stem = wav16_path.file_name().and_then(|n| n.to_str()).ok_or("RVC_MOBILE_BAD_SLICE_NAME")?;
    write_mobile_product(&pool_root.join("2a_f0").join(format!("{stem}.npy")), &coarse)?;
    write_mobile_product(&pool_root.join("2b-f0nsf").join(format!("{stem}.npy")), &Array1::from(f0))
}

/// Extract the desktop RVC v2 768-D ContentVec products independently of pitch.
pub fn extract_mobile_slice_features(
    inference: &crate::inference::InferenceManager, models_dir: &Path, pool_root: &Path, wav16_path: &Path,
) -> Result<(), String> {
    let audio = read_mobile_slice(wav16_path)?;
    let contentvec_path = models_dir.join(crate::models::AUX_DIR_NAME).join("contentvec_768l12.onnx");
    if !contentvec_path.is_file() { return Err(format!("RVC_MOBILE_AUX_REQUIRED: {}", contentvec_path.display())); }
    let features_session = inference.ensure_aux_loaded(&contentvec_path)
        .map_err(|e| format!("RVC_MOBILE_CONTENTVEC_LOAD_FAILED: {e}"))?;
    let features = crate::inference::features::contentvec_extract(
        &inference.engine, &features_session, &audio.samples, 768,
    ).map_err(|e| format!("RVC_MOBILE_CONTENTVEC_FAILED: {e}"))?;
    if features.is_empty() || features.iter().any(|v| !v.is_finite()) {
        return Err("RVC_MOBILE_CONTENTVEC_INVALID".into());
    }
    let stem = wav16_path.file_stem().and_then(|n| n.to_str()).ok_or("RVC_MOBILE_BAD_SLICE_NAME")?;
    write_mobile_product(&pool_root.join("3_feature768").join(format!("{stem}.npy")), &features)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_rms_matches_zero_padded_frame_count_and_edges() {
        let rms = centered_rms(&[1.0, 1.0, 1.0, 1.0], 4, 2);
        assert_eq!(rms.len(), 3);
        assert!((rms[0] - 0.5).abs() < 1e-12);
        assert!((rms[1] - 1.0).abs() < 1e-12);
        assert!((rms[2] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn centered_rms_short_wave_edges_match_zero_padding() {
        let rms = centered_rms(&[1.0; 4], 8, 4);
        assert_eq!(rms.len(), 2);
        assert!((rms[0] - (0.5f64).sqrt()).abs() < 1e-12);
        assert!((rms[1] - (0.5f64).sqrt()).abs() < 1e-12);
    }

    #[test]
    fn silence_slicing_keeps_speech_and_removes_long_internal_silence() {
        let mut signal = vec![0.0f64; TARGET_SR * 5];
        signal[..TARGET_SR * 2].fill(0.1);
        signal[TARGET_SR * 3..].fill(0.1);
        let ranges = slice_ranges(&signal);
        assert!(ranges.len() >= 2);
        assert!(ranges.iter().all(|(a, b)| b > a));
        assert!(ranges.iter().all(|(_, b)| *b <= signal.len()));
    }

    #[test]
    fn preprocessing_rejects_wrong_rate_and_zero_audio_without_division_by_zero() {
        assert_eq!(preprocess_40k_mono(&[0.1], 16_000, 0), Err(PreprocessError::WrongSampleRate(16_000)));
        let silence = vec![0.0f32; TARGET_SR];
        assert!(preprocess_40k_mono(&silence, TARGET_SR, 1).unwrap().is_empty());
    }

    #[test]
    fn normalization_preserves_peak_formula_and_rejects_clipped_audio() {
        let got = normalize(&[1.0]).unwrap()[0];
        assert!((got - 0.925).abs() < 1e-12);
        assert!(normalize(&[2.6]).is_none());
    }

    #[test]
    fn training_coarse_matches_desktop_reference_points_and_ties_even() {
        assert_eq!(training_f0_to_coarse(0.0), 1);
        assert_eq!(training_f0_to_coarse(50.0), 1);
        assert_eq!(training_f0_to_coarse(220.0), 60);
        assert_eq!(training_f0_to_coarse(440.0), 122);
        assert_eq!(training_f0_to_coarse(880.0), 217);
        assert_eq!(training_f0_to_coarse(1100.0), 255);
    }
}
