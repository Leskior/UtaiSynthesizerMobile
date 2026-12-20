//! Build one desktop-contract RVC v2 training batch from a committed mobile dataset.
//! The payload matches RvcTrainingLoop.readBatch's little-endian RVCT v1 format.
use ndarray::{Array1, Array2};
use ndarray_npy::ReadNpyError;
use rand::Rng;
use rand_distr::{Distribution, StandardNormal};
use rustfft::{num_complex::Complex, FftPlanner};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SAMPLE_RATE: usize = 40_000;
const N_FFT: usize = 2_048;
const HOP: usize = 400;
const MEL_BINS: usize = 125;
const SEGMENT_SAMPLES: usize = 12_800;
const SEGMENT_FRAMES: usize = SEGMENT_SAMPLES / HOP;
const LATENT_CHANNELS: usize = 192;
const BATCH_MAGIC: u32 = 0x5256_4354;
pub(crate) const MEL_TARGET_REVISION: &str = "desktop-slaney-full-spec-v1";
const SPEC_BINS: usize = N_FFT / 2 + 1;

fn hz_to_slaney_mel(hz: f64) -> f64 {
    const MIN_LOG_HZ: f64 = 1_000.0;
    const MIN_LOG_MEL: f64 = 15.0;
    const F_SP: f64 = 200.0 / 3.0;
    const LOGSTEP: f64 = 0.068_751_777_420_949_12; // ln(6.4) / 27
    if hz >= MIN_LOG_HZ {
        MIN_LOG_MEL + (hz / MIN_LOG_HZ).ln() / LOGSTEP
    } else {
        hz / F_SP
    }
}

fn slaney_mel_to_hz(mel: f64) -> f64 {
    if mel >= 15.0 {
        1_000.0 * ((mel - 15.0) * 0.068_751_777_420_949_12).exp()
    } else {
        mel * (200.0 / 3.0)
    }
}

fn desktop_mel_basis() -> &'static [Vec<(usize, f32)>] {
    static BASIS: OnceLock<Vec<Vec<(usize, f32)>>> = OnceLock::new();
    BASIS.get_or_init(|| {
        let mel_max = hz_to_slaney_mel(SAMPLE_RATE as f64 / 2.0);
        let edges: Vec<_> = (0..MEL_BINS + 2)
            .map(|i| slaney_mel_to_hz(i as f64 * mel_max / (MEL_BINS + 1) as f64))
            .collect();
        edges.windows(3).map(|edge| {
            let (lo, mid, hi) = (edge[0], edge[1], edge[2]);
            let area = 2.0 / (hi - lo);
            (0..SPEC_BINS).filter_map(|bin| {
                let hz = bin as f64 * SAMPLE_RATE as f64 / N_FFT as f64;
                // librosa stores the triangle in float32 before Slaney area normalization.
                let triangle = ((hz - lo) / (mid - lo)).min((hi - hz) / (hi - mid)) as f32;
                (triangle > 0.0).then_some((bin, (f64::from(triangle) * area) as f32))
            }).collect()
        }).collect()
    })
}

/// Match desktop `spec_to_mel_torch` + `slice_segments` on the already-computed
/// full-utterance magnitude spectrogram. Mel projection and log are per-frame:
/// evaluate only the selected frame columns, without creating another STFT.
fn desktop_target_mel(spec: &[f32], frames: usize, start: usize) -> Result<Vec<f32>, String> {
    if SPEC_BINS.checked_mul(frames) != Some(spec.len())
        || frames.checked_sub(SEGMENT_FRAMES).map_or(true, |max_start| start > max_start) {
        return Err("RVC_MOBILE_BATCH_MEL_SPEC_GEOMETRY_INVALID".into());
    }
    let mut target = vec![0.0f32; MEL_BINS * SEGMENT_FRAMES];
    for (band, weights) in target.chunks_exact_mut(SEGMENT_FRAMES).zip(desktop_mel_basis()) {
        for &(bin, weight) in weights {
            let begin = bin * frames + start;
            for (value, &magnitude) in band.iter_mut().zip(&spec[begin..begin + SEGMENT_FRAMES]) {
                *value += weight * magnitude;
            }
        }
        for value in band {
            if !value.is_finite() { return Err("RVC_MOBILE_BATCH_MEL_NONFINITE".into()); }
            *value = value.max(1e-5).ln();
        }
    }
    Ok(target)
}

struct Tensor<'a> {
    name: String,
    kind: u32,
    shape: Vec<u64>,
    payload: Vec<u8>,
    _keep: std::marker::PhantomData<&'a ()>,
}

impl<'a> Tensor<'a> {
    fn f32(name: impl Into<String>, shape: &[usize], data: &[f32]) -> Self {
        let mut payload = Vec::with_capacity(data.len() * 4);
        for value in data { payload.extend_from_slice(&value.to_le_bytes()); }
        Self { name: name.into(), kind: 1, shape: shape.iter().map(|&d| d as u64).collect(), payload, _keep: std::marker::PhantomData }
    }
    fn i64(name: impl Into<String>, shape: &[usize], data: &[i64]) -> Self {
        let mut payload = Vec::with_capacity(data.len() * 8);
        for value in data { payload.extend_from_slice(&value.to_le_bytes()); }
        Self { name: name.into(), kind: 4, shape: shape.iter().map(|&d| d as u64).collect(), payload, _keep: std::marker::PhantomData }
    }
}

fn write_batch(path: &Path, tensors: Vec<Tensor<'_>>) -> Result<(), String> {
    let part = path.with_extension("bin.part");
    let file = File::create(&part).map_err(|e| format!("RVC_MOBILE_BATCH_CREATE_FAILED: {e}"))?;
    let mut out = BufWriter::new(file);
    out.write_all(&BATCH_MAGIC.to_le_bytes()).and_then(|_| out.write_all(&1u32.to_le_bytes()))
        .and_then(|_| out.write_all(&(tensors.len() as u32).to_le_bytes()))
        .map_err(|e| format!("RVC_MOBILE_BATCH_HEADER_FAILED: {e}"))?;
    for tensor in tensors {
        let name = tensor.name.as_bytes();
        out.write_all(&(name.len() as u32).to_le_bytes())
            .and_then(|_| out.write_all(name))
            .and_then(|_| out.write_all(&tensor.kind.to_le_bytes()))
            .and_then(|_| out.write_all(&(tensor.shape.len() as u32).to_le_bytes()))
            .map_err(|e| format!("RVC_MOBILE_BATCH_TENSOR_HEADER_FAILED: {e}"))?;
        for dim in tensor.shape { out.write_all(&dim.to_le_bytes()).map_err(|e| format!("RVC_MOBILE_BATCH_SHAPE_FAILED: {e}"))?; }
        out.write_all(&(tensor.payload.len() as u64).to_le_bytes())
            .and_then(|_| out.write_all(&tensor.payload))
            .map_err(|e| format!("RVC_MOBILE_BATCH_PAYLOAD_FAILED: {e}"))?;
    }
    out.flush().map_err(|e| format!("RVC_MOBILE_BATCH_FLUSH_FAILED: {e}"))?;
    std::fs::rename(&part, path).map_err(|e| format!("RVC_MOBILE_BATCH_PUBLISH_FAILED: {e}"))
}

fn reflect_index(index: isize, len: usize) -> usize {
    if index < 0 { (-index) as usize } else if index as usize >= len { (2 * len as isize - 2 - index) as usize } else { index as usize }
}

fn linear_spectrogram(audio: &[f32]) -> Result<(usize, Vec<f32>), String> {
    if audio.len() <= N_FFT / 2 { return Err("RVC_MOBILE_AUDIO_TOO_SHORT_FOR_STFT".into()); }
    let pad = (N_FFT - HOP) / 2;
    let frames = (audio.len() + 2 * pad - N_FFT) / HOP + 1;
    let bins = N_FFT / 2 + 1;
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let window: Vec<f32> = (0..N_FFT).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N_FFT as f32).cos()).collect();
    let mut output = vec![0.0f32; bins * frames];
    let mut buffer = vec![Complex::new(0.0f32, 0.0f32); N_FFT];
    for frame in 0..frames {
        let start = frame * HOP;
        for i in 0..N_FFT {
            let source_index = start as isize + i as isize - pad as isize;
            let sample = audio[reflect_index(source_index, audio.len())];
            buffer[i] = Complex::new(sample * window[i], 0.0);
        }
        fft.process(&mut buffer);
        for bin in 0..bins {
            output[bin * frames + frame] = (buffer[bin].norm_sqr() + 1e-6).sqrt();
        }
    }
    Ok((frames, output))
}

fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let audio = crate::audio::load_wav(path).map_err(|e| format!("RVC_MOBILE_BATCH_WAV_FAILED: {e}"))?;
    if audio.sample_rate as usize != SAMPLE_RATE || audio.channels != 1 { return Err("RVC_MOBILE_BATCH_WAV_CONTRACT_FAILED".into()); }
    Ok(audio.samples)
}

fn make_tensors(dataset: &Path, speaker: i64) -> Result<Vec<Tensor<'static>>, String> {
    if !(0..109).contains(&speaker) {
        return Err("RVC_MOBILE_BATCH_SPEAKER_OUT_OF_RANGE".into());
    }
    let mut rng = rand::thread_rng();
    let mut candidates = Vec::<String>::new();
    for entry in std::fs::read_dir(dataset.join("0_gt_wavs")).map_err(|e| format!("RVC_MOBILE_BATCH_LIST_FAILED: {e}"))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|e| e == "wav") {
            let stem = path.file_stem().and_then(|v| v.to_str()).ok_or("RVC_MOBILE_BATCH_BAD_STEM")?.to_string();
            if dataset.join("1_16k_wavs").join(format!("{stem}.wav")).is_file()
                && dataset.join("2a_f0").join(format!("{stem}.wav.npy")).is_file()
                && dataset.join("2b-f0nsf").join(format!("{stem}.wav.npy")).is_file()
                && dataset.join("3_feature768").join(format!("{stem}.npy")).is_file() { candidates.push(stem); }
        }
    }
    candidates.sort();
    if candidates.is_empty() { return Err("RVC_MOBILE_BATCH_NO_COMPLETE_SLICE".into()); }
    let offset = rng.gen_range(0..candidates.len());
    let mut selected = None;
    for index in 0..candidates.len() {
        let stem = &candidates[(offset + index) % candidates.len()];
        let audio = read_wav(&dataset.join("0_gt_wavs").join(format!("{stem}.wav")))?;
        let (spec_frames, spec) = linear_spectrogram(&audio)?;
        let phone: Array2<f32> = ndarray_npy::read_npy(dataset.join("3_feature768").join(format!("{stem}.npy")))
            .map_err(|e| format!("RVC_MOBILE_BATCH_FEATURE_READ_FAILED: {e}"))?;
        // Android writes the graph's int64/float32 directly. Desktop datasets
        // store int32/float64, so accept both formats without rebuilding them.
        let coarse_path = dataset.join("2a_f0").join(format!("{stem}.wav.npy"));
        let coarse: Array1<i64> = ndarray_npy::read_npy(&coarse_path)
            .or_else(|error| match error {
                ReadNpyError::WrongDescriptor(_) => {
                    ndarray_npy::read_npy::<_, Array1<i32>>(&coarse_path).map(|values| values.mapv(i64::from))
                }
                _ => Err(error),
            })
            .map_err(|error| format!("RVC_MOBILE_BATCH_F0_READ_FAILED: {error}"))?;
        let pitchf_path = dataset.join("2b-f0nsf").join(format!("{stem}.wav.npy"));
        let pitchf: Array1<f32> = ndarray_npy::read_npy(&pitchf_path)
            .or_else(|error| match error {
                ReadNpyError::WrongDescriptor(_) => {
                    ndarray_npy::read_npy::<_, Array1<f64>>(&pitchf_path).map(|values| values.mapv(|value| value as f32))
                }
                _ => Err(error),
            })
            .map_err(|error| format!("RVC_MOBILE_BATCH_PITCHF_READ_FAILED: {error}"))?;
        if phone.ncols() != 768 { return Err(format!("RVC_MOBILE_BATCH_FEATURE_DIM_INVALID:{}", phone.ncols())); }
        let frames = spec_frames
            .min(phone.nrows().saturating_mul(2))
            .min(coarse.len())
            .min(pitchf.len())
            .min(900);
        if frames < SEGMENT_FRAMES { continue; }
        let segment_start = rng.gen_range(0..=frames - SEGMENT_FRAMES);
        // Desktop TextAudioLoaderMultiNSFsid truncates every modality to the same
        // minimum frame count (and caps phone features at 900 before truncation).
        let mut aligned_spec = Vec::with_capacity((N_FFT / 2 + 1) * frames);
        for bin in 0..=N_FFT / 2 {
            let begin = bin * spec_frames;
            aligned_spec.extend_from_slice(&spec[begin..begin + frames]);
        }
        let mut phone_data = Vec::with_capacity(frames * 768);
        for frame in 0..frames {
            let row = phone.row(frame / 2);
            phone_data.extend_from_slice(row.as_slice().ok_or("RVC_MOBILE_BATCH_FEATURE_LAYOUT_INVALID")?);
        }
        let pitch_data = coarse.iter().copied().take(frames).collect::<Vec<_>>();
        let pitchf_data = pitchf.iter().copied().take(frames).collect::<Vec<_>>();
        let audio_start = segment_start * HOP;
        let mut audio_slice = vec![0.0f32; SEGMENT_SAMPLES];
        if audio_start < audio.len() {
            let available = (audio.len() - audio_start).min(SEGMENT_SAMPLES);
            audio_slice[..available].copy_from_slice(&audio[audio_start..audio_start + available]);
        }
        let target_mel = desktop_target_mel(&aligned_spec, frames, segment_start)?;
        let mut posterior_noise = vec![0.0f32; LATENT_CHANNELS * frames];
        for value in &mut posterior_noise { *value = StandardNormal.sample(&mut rng); }
        let inference_noise = posterior_noise.iter().map(|value| value * 0.66666).collect::<Vec<_>>();
        let mut source_noise = vec![0.0f32; SEGMENT_SAMPLES];
        for value in &mut source_noise { *value = StandardNormal.sample(&mut rng); }
        let indices = (0..SEGMENT_FRAMES).map(|i| (segment_start + i) as i64).collect::<Vec<_>>();
        selected = Some(vec![
            Tensor::f32("geval/phone", &[1, frames, 768], &phone_data),
            Tensor::i64("geval/pitch", &[1, frames], &pitch_data),
            Tensor::f32("geval/pitchf", &[1, frames], &pitchf_data),
            Tensor::f32("geval/spec", &[1, N_FFT / 2 + 1, frames], &aligned_spec),
            Tensor::i64("geval/lengths", &[1], &[frames as i64]),
            Tensor::i64("geval/speaker", &[1], &[speaker]),
            Tensor::i64("geval/indices", &[1, SEGMENT_FRAMES], &indices),
            Tensor::f32("geval/posterior_noise", &[1, LATENT_CHANNELS, frames], &posterior_noise),
            Tensor::f32("geval/source_noise", &[1, SEGMENT_SAMPLES, 1], &source_noise),
            Tensor::f32("geval/target_mel", &[1, MEL_BINS, SEGMENT_FRAMES], &target_mel),
            Tensor::f32("geval/discriminator_vjp", &[1, 1, SEGMENT_SAMPLES], &vec![0.0; SEGMENT_SAMPLES]),
            Tensor::i64("geval/phone_lengths", &[1], &[frames as i64]),
            Tensor::i64("geval/sid", &[1], &[speaker]),
            Tensor::f32("geval/rnd", &[1, LATENT_CHANNELS, frames], &inference_noise),
            Tensor::f32("gtrain/phone", &[1, frames, 768], &phone_data),
            Tensor::i64("gtrain/pitch", &[1, frames], &pitch_data),
            Tensor::f32("gtrain/pitchf", &[1, frames], &pitchf_data),
            Tensor::f32("gtrain/spec", &[1, N_FFT / 2 + 1, frames], &aligned_spec),
            Tensor::i64("gtrain/lengths", &[1], &[frames as i64]),
            Tensor::i64("gtrain/speaker", &[1], &[speaker]),
            Tensor::i64("gtrain/indices", &[1, SEGMENT_FRAMES], &indices),
            Tensor::f32("gtrain/posterior_noise", &[1, LATENT_CHANNELS, frames], &posterior_noise),
            Tensor::f32("gtrain/source_noise", &[1, SEGMENT_SAMPLES, 1], &source_noise),
            Tensor::f32("gtrain/target_mel", &[1, MEL_BINS, SEGMENT_FRAMES], &target_mel),
            Tensor::f32("gtrain/discriminator_vjp", &[1, 1, SEGMENT_SAMPLES], &vec![0.0; SEGMENT_SAMPLES]),
            Tensor::f32("dtrain/real", &[1, 1, SEGMENT_SAMPLES], &audio_slice),
        ]);
        break;
    }
    selected.ok_or_else(|| "RVC_MOBILE_BATCH_NO_TRAINABLE_SEGMENT".into())
}

/// Build one random RVC training example. A fresh one is produced each optimizer step.
pub fn build_batch(dataset: &Path, speaker: i64, destination: &Path) -> Result<PathBuf, String> {
    let tensors = make_tensors(dataset, speaker)?;
    write_batch(destination, tensors)?;
    Ok(destination.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_crop_matches_desktop_slaney_reference() {
        let frames = 43;
        let spec: Vec<_> = (0..SPEC_BINS).flat_map(|bin| (0..frames).map(move |t| {
            if t == 7 { 0.0 } else { ((bin % 13) + 1) as f32 * (t + 1) as f32 / 16.0 }
        })).collect();
        let target = desktop_target_mel(&spec, frames, 5).unwrap();
        assert_eq!(target.len(), MEL_BINS * SEGMENT_FRAMES);
        // Reference: Hz-domain Slaney float32 weights × spec, log-clamp, then columns 5..37.
        for (band, t, expected) in [
            (0, 0, -3.049342), (16, 1, -3.032143), (38, 4, -1.063781),
            (62, 12, -0.805472), (98, 25, -0.366702), (124, 31, -0.195786),
            (40, 2, -11.512925),
        ] {
            let actual = target[band * SEGMENT_FRAMES + t];
            assert!((actual - expected).abs() < 5e-6, "band={band}, frame={t}: {actual} vs {expected}");
        }
    }

    #[test]
    fn rejects_out_of_range_crop_and_nonfinite_target() {
        let mut spec = vec![0.0; SPEC_BINS * SEGMENT_FRAMES];
        assert!(desktop_target_mel(&spec, SEGMENT_FRAMES, 1).is_err());
        assert!(desktop_target_mel(&spec[..1], SEGMENT_FRAMES, 0).is_err());
        spec[SEGMENT_FRAMES] = f32::NAN;
        assert!(desktop_target_mel(&spec, SEGMENT_FRAMES, 0).is_err());
    }
}
