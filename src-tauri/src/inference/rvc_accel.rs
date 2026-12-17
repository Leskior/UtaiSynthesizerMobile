//! Android RVC acceleration for the calibrated `tetoRVC_best` export.
use std::borrow::Cow;
use std::path::{Path, PathBuf};

use ort::session::{Session, SessionInputValue};
use ort::value::TensorRef;
use sha2::{Digest, Sha256};

use super::android_runtime::{ScoreOptions, ScoreShape};
use super::engine::InputTensor;
use super::rvc_recipe;

const MODEL_SIZE: u64 = 115_378_941;
const MODEL_SHA256: &str = "59eb6e16cc0e6a53ecce55ef9cfe6a3bc769ad8d5cd752656eb84ebf3e5ac3f7";
const MAX_FRAMES: usize = 1200;
const MAX_SCORE_FRAMES: usize = 1600;
const SAMPLES_PER_FRAME: usize = 480;
const CONV_CONTEXT_FRAMES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Local,
    Int8,
    Both,
    Score(ScoreOptions),
}

impl Mode {
    pub(super) fn from_switches(local: bool, int8: bool) -> Option<Self> {
        match (local, int8) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::Local),
            (false, true) => Some(Self::Int8),
            (false, false) => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Key {
    path: PathBuf,
    modified: std::time::SystemTime,
    frames: usize,
    threads: usize,
    mode: Mode,
}

impl Key {
    pub(super) fn new(path: &Path, frames: usize, threads: usize, mode: Mode, rest_start: Option<usize>) -> Option<Self> {
        let max_frames = if matches!(mode, Mode::Score(_)) { MAX_SCORE_FRAMES } else { MAX_FRAMES };
        if !(1..=max_frames).contains(&frames) {
            return None;
        }
        let metadata = path.metadata().ok()?;
        if metadata.len() != MODEL_SIZE {
            return None;
        }
        let frames = match mode {
            Mode::Score(options) if options.shape == ScoreShape::FixedMiddle => {
                rest_edges(options, frames, rest_start).map_or(frames, |(left_end, _)| left_end)
            }
            Mode::Score(_) => 0,
            _ => frames,
        };
        Some(Self { path: path.to_path_buf(), modified: metadata.modified().ok()?, frames, threads, mode })
    }
}

macro_rules! recipe {
    ($name:literal) => {
        (include_bytes!(concat!("rvc_recipe/", $name, ".bin")).as_slice(), include_str!(concat!("rvc_recipe/", $name, ".txt")))
    };
}

const FADE_FRAMES: usize = 4;

fn rest_edges(options: ScoreOptions, frames: usize, rest_start: Option<usize>) -> Option<(usize, usize)> {
    let margin = FADE_FRAMES + CONV_CONTEXT_FRAMES;
    if !options.trim_silence {
        return None;
    }
    rest_start.filter(|&start| frames.saturating_sub(start) >= 2 * margin + 16)
        .map(|start| (start + margin, frames - margin))
}

type Recipe = (&'static [u8], &'static str);

fn score_recipes(options: ScoreOptions) -> [Recipe; 3] {
    let first = match (options.extra_int8, options.channels_last) {
        (true, true) => recipe!("score-first"),
        (true, false) => recipe!("score-opt-first-int8"),
        (false, _) => recipe!("score-opt-first-fp32"),
    };
    let middle = match (options.hot_int8, options.extra_int8, options.channels_last) {
        (true, true, true) => recipe!("score-middle"),
        (true, true, false) => recipe!("score-opt-middle-int8"),
        (true, false, true) => recipe!("score-opt-middle-hot-cl"),
        (true, false, false) => recipe!("score-opt-middle-hot"),
        (false, true, true) => recipe!("score-opt-middle-extra-cl"),
        (false, true, false) => recipe!("score-opt-middle-extra"),
        (false, false, _) => recipe!("score-opt-middle-fp32"),
    };
    let tail = match (options.extra_int8, options.channels_last) {
        (true, true) => recipe!("score-tail"),
        (true, false) => recipe!("score-opt-tail-int8"),
        (false, _) => recipe!("score-opt-tail-fp32"),
    };
    [first, middle, tail]
}

pub(super) struct Pipeline {
    prefix: Session,
    score_first: Option<(ScoreOptions, Session)>,
    score_edge_middle: Option<Session>,
    middle: Session,
    suffix: Session,
    frames: usize,
}

impl Pipeline {
    pub(super) fn new(key: &Key) -> Result<Self, String> {
        let weights = std::fs::read(&key.path).map_err(|e| e.to_string())?;
        if weights.len() as u64 != MODEL_SIZE || format!("{:x}", Sha256::digest(&weights)) != MODEL_SHA256 {
            return Err("the installed RVC export has no matching calibration recipe".into());
        }
        let weights = rvc_recipe::source_initializers(&weights)?;
        let mut first = None;
        let (prefix, middle, suffix) = match key.mode {
            Mode::Local => (recipe!("stage-prefix"), recipe!("stage-fp32"), recipe!("stage-suffix")),
            Mode::Both => (recipe!("stage-prefix"), recipe!("stage-int8"), recipe!("stage-suffix")),
            Mode::Int8 => (recipe!("block-prefix"), recipe!("block-int8"), recipe!("block-suffix")),
            Mode::Score(options) => {
                let [first_recipe, middle, tail] = score_recipes(options);
                first = Some((options, first_recipe));
                (recipe!("score-head"), middle, tail)
            }
        };
        let build = |(model, names): (&[u8], &str), scales: &[usize]| -> Result<Session, String> {
            let bytes = rvc_recipe::restore(model, names, &weights)?;
            let mut builder = Session::builder().map_err(|e| e.to_string())?
                .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3).map_err(|e| e.to_string())?
                .with_intra_threads(key.threads).map_err(|e| e.to_string())?
                .with_intra_op_spinning(false).map_err(|e| e.to_string())?
                .with_memory_pattern(false).map_err(|e| e.to_string())?
                .with_execution_providers([ort::ep::XNNPACK::default()
                    .with_intra_op_num_threads(std::num::NonZeroUsize::new(key.threads).ok_or("missing thread count")?)
                    .build().error_on_failure()]).map_err(|e| e.to_string())?;
            for scale in scales {
                builder = builder.with_dimension_override(format!("utai_time_{scale}"), (scale * key.frames) as i64)
                    .map_err(|e| e.to_string())?;
            }
            builder.commit_from_memory(&bytes).map_err(|e| e.to_string())
        };
        let scales: &[usize] = match key.mode {
            Mode::Score(options) if options.shape == ScoreShape::FixedMiddle => &[12, 480],
            Mode::Score(_) => &[],
            Mode::Int8 => &[120],
            _ => &[12, 480],
        };
        let score_first = first.map(|(options, recipe)| build(recipe, &[]).map(|session| (options, session))).transpose()?;
        let score_edge_middle = if matches!(key.mode, Mode::Score(options)
            if options.shape == ScoreShape::FixedMiddle && options.trim_silence) {
            Some(build(middle, &[])?)
        } else {
            None
        };
        Ok(Self { prefix: build(prefix, &[])?, score_first, score_edge_middle,
            middle: build(middle, scales)?, suffix: build(suffix, &[])?, frames: key.frames })
    }

    pub(super) fn run(&mut self, inputs: &[(&str, InputTensor)], frames: usize, rest_start: Option<usize>) -> Result<Vec<f32>, String> {
        let feeds = inputs.iter().map(|(name, input)| {
            let value: SessionInputValue = match input {
                InputTensor::F32 { shape, data } => TensorRef::from_array_view((shape.as_slice(), data.as_slice())).map_err(|e| e.to_string())?.into(),
                InputTensor::I64 { shape, data } => TensorRef::from_array_view((shape.as_slice(), data.as_slice())).map_err(|e| e.to_string())?.into(),
                InputTensor::Bool { shape, data } => TensorRef::from_array_view((shape.as_slice(), data.as_slice())).map_err(|e| e.to_string())?.into(),
            };
            Ok::<_, String>((Cow::Borrowed(*name), value))
        }).collect::<Result<Vec<_>, _>>()?;
        let prefix_start = std::time::Instant::now();
        let prefix = self.prefix.run(feeds).map_err(|e| e.to_string())?;
        if let Some((options, first)) = self.score_first.as_mut() {
            let options = *options;
            const LATENT: &str = "/dec/LeakyRelu_output_0";
            const EXCITATION: &str = "/dec/Transpose_output_0";
            const FIRST: &str = "/dec/LeakyRelu_1_output_0";
            const MIDDLE: &str = "/dec/Div_1_output_0";
            let latent = prefix.get(LATENT).ok_or("missing RVC score latent")?;
            let excitation = prefix.get(EXCITATION).ok_or("missing RVC score excitation")?;
            let (shape, latent_data) = latent.try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            if &shape[..] != [1, 512, frames as i64] {
                return Err("invalid RVC score latent shape".into());
            }
            let (shape, excitation_data) = excitation.try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            if &shape[..] != [1, 1, (frames * SAMPLES_PER_FRAME) as i64] {
                return Err("invalid RVC score excitation shape".into());
            }
            let prefix_time = prefix_start.elapsed();
            let mut decode = |start: usize, end: usize| -> Result<Vec<f32>, String> {
                let begin = std::time::Instant::now();
                let width = end - start;
                let owned;
                let latent_value: SessionInputValue<'_> = if width == frames {
                    latent.into()
                } else {
                    owned = latent_data.chunks_exact(frames)
                        .flat_map(|channel| channel[start..end].iter().copied())
                        .collect::<Vec<_>>();
                    TensorRef::from_array_view(([1usize, 512, width], owned.as_slice()))
                        .map_err(|e| e.to_string())?.into()
                };
                let excitation_input = || -> Result<SessionInputValue<'_>, String> {
                    let values = &excitation_data[start * SAMPLES_PER_FRAME..end * SAMPLES_PER_FRAME];
                    TensorRef::from_array_view(([1usize, 1, values.len()], values))
                        .map(Into::into).map_err(|e| e.to_string())
                };
                let first_outputs = first.run(vec![(LATENT, latent_value), (EXCITATION, excitation_input()?)])
                    .map_err(|e| e.to_string())?;
                let first_done = std::time::Instant::now();
                let first_value: SessionInputValue<'_> = first_outputs.get(FIRST)
                    .ok_or("missing RVC score first output")?.into();
                let middle_session = if options.shape == ScoreShape::FixedMiddle && width != self.frames {
                    self.score_edge_middle.as_mut().ok_or("missing RVC middle session for rest edge")?
                } else {
                    &mut self.middle
                };
                let middle = middle_session.run(vec![(FIRST, first_value), (EXCITATION, excitation_input()?)])
                    .map_err(|e| e.to_string())?;
                let middle_done = std::time::Instant::now();
                drop(first_outputs);
                let middle_value = middle.get(MIDDLE).ok_or("missing RVC score middle output")?;
                let excitation = &excitation_data[start * SAMPLES_PER_FRAME..end * SAMPLES_PER_FRAME];
                let samples = run_score_tail(&mut self.suffix, middle_value, excitation, width, options.tile_tail)?;
                tracing::info!(
                    "[rvc-score-stages] layout={} frames={frames} span={start}..{end} head={:.3}s first={:.3}s middle={:.3}s tail={:.3}s",
                    match (options.channels_last && (options.hot_int8 || options.extra_int8), options.tile_tail) {
                        (true, true) => "channels-last-tiled",
                        (true, false) => "channels-last",
                        (false, true) => "channels-first-tiled",
                        (false, false) => "channels-first",
                    },
                    prefix_time.as_secs_f64(),
                    (first_done - begin).as_secs_f64(),
                    (middle_done - first_done).as_secs_f64(),
                    middle_done.elapsed().as_secs_f64(),
                );
                Ok(samples)
            };
            // Rest gating fades at both edges. Decode each edge with the required
            // convolution context, and fill only the already-silent center with zeros.
            if let Some((left_end, right_start)) = rest_edges(options, frames, rest_start) {
                let rest = left_end - FADE_FRAMES - CONV_CONTEXT_FRAMES;
                let mut audio = decode(0, left_end)?;
                let right = decode(right_start, frames)?;
                let fade_samples = FADE_FRAMES * SAMPLES_PER_FRAME;
                audio.truncate((rest + FADE_FRAMES) * SAMPLES_PER_FRAME);
                audio.resize((frames - FADE_FRAMES) * SAMPLES_PER_FRAME, 0.0);
                audio.extend_from_slice(&right[right.len() - fade_samples..]);
                return Ok(audio);
            }
            return decode(0, frames);
        }
        let middle_inputs = self.middle.inputs().iter().map(|slot| {
            let name = slot.name();
            Ok::<_, String>((name.to_owned(), prefix.get(name).ok_or("missing RVC prefix output")?))
        }).collect::<Result<Vec<_>, _>>()?;
        let middle = self.middle.run(middle_inputs).map_err(|e| e.to_string())?;
        let suffix_inputs = self.suffix.inputs().iter().map(|slot| {
            let name = slot.name();
            Ok::<_, String>((name.to_owned(), middle.get(name).or_else(|| prefix.get(name)).ok_or("missing RVC suffix input")?))
        }).collect::<Result<Vec<_>, _>>()?;
        let tail = self.suffix.run(suffix_inputs).map_err(|e| e.to_string())?;
        let (_, samples) = tail.get("audio").ok_or("missing RVC audio output")?
            .try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        if samples.len() != self.frames * 480 || samples.iter().any(|x| !x.is_finite()) {
            return Err("invalid accelerated RVC output".into());
        }
        Ok(samples.to_vec())
    }
}

fn run_score_tail(
    session: &mut Session,
    middle: &ort::value::DynValue,
    excitation: &[f32],
    frames: usize,
    tiled: bool,
) -> Result<Vec<f32>, String> {
    const MIDDLE: &str = "/dec/Div_1_output_0";
    const EXCITATION: &str = "/dec/Transpose_output_0";
    const TILE: usize = 520;
    // The tail sees 120 positions per frame. Keep four frames on each side so
    // both upsampling layers retain their original convolution context.
    const CONTEXT: usize = 4;
    const CHANNELS: usize = 128;
    const POSITIONS: usize = 120;
    let (shape, values) = middle.try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
    let stride = frames * POSITIONS;
    if &shape[..] != [1, CHANNELS as i64, stride as i64] || excitation.len() != frames * SAMPLES_PER_FRAME {
        return Err("invalid RVC score tail input".into());
    }
    let mut result = Vec::with_capacity(excitation.len());
    let mut buffer = Vec::new();
    let tile = if tiled { TILE } else { frames };
    for first in (0..frames).step_by(tile) {
        let last = (first + tile).min(frames);
        let begin = first.saturating_sub(CONTEXT);
        let end = (last + CONTEXT).min(frames);
        let samples = &excitation[begin * SAMPLES_PER_FRAME..end * SAMPLES_PER_FRAME];
        let ex = TensorRef::from_array_view(([1usize, 1, samples.len()], samples)).map_err(|e| e.to_string())?;
        let activations: SessionInputValue<'_> = if end - begin == frames {
            middle.into()
        } else {
            let positions = (end - begin) * POSITIONS;
            buffer.clear();
            buffer.reserve(CHANNELS * positions);
            for row in values.chunks_exact(stride) {
                buffer.extend_from_slice(&row[begin * POSITIONS..end * POSITIONS]);
            }
            TensorRef::from_array_view(([1usize, CHANNELS, positions], buffer.as_slice()))
                .map_err(|e| e.to_string())?.into()
        };
        let outputs = session.run(vec![(MIDDLE, activations), (EXCITATION, ex.into())]).map_err(|e| e.to_string())?;
        let (_, output) = outputs.get("audio").ok_or("missing RVC audio output")?
            .try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        if output.len() != samples.len() {
            return Err("invalid accelerated RVC score output length".into());
        }
        let output = &output[(first - begin) * SAMPLES_PER_FRAME..(last - begin) * SAMPLES_PER_FRAME];
        if output.iter().any(|sample| !sample.is_finite()) {
            return Err("non-finite accelerated RVC score output".into());
        }
        result.extend_from_slice(output);
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Cache(Option<(Key, Option<Pipeline>)>);

impl Cache {
    pub(super) fn run(&mut self, key: Key, inputs: &[(&str, InputTensor)], frames: usize, rest_start: Option<usize>) -> Option<Vec<f32>> {
        if self.0.as_ref().map(|entry| &entry.0) != Some(&key) {
            self.0 = None;
            // The decoder shares the app with Score2ConVec and its UI. Avoid the larger
            // activation buffers when the OS is already under memory pressure.
            let available = std::fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
                text.lines().find_map(|line| line.strip_prefix("MemAvailable:")?
                    .split_whitespace().next()?.parse::<usize>().ok())
            });
            if available.is_some_and(|kb| kb < 512 * 1024 + frames * 768) {
                return None;
            }
            let pipeline = match Pipeline::new(&key) {
                Ok(value) => {
                    tracing::info!("[rvc-accel] {:?} enabled frames={} threads={}", key.mode, key.frames, key.threads);
                    Some(value)
                }
                Err(error) => {
                    tracing::warn!("[rvc-accel] using original decoder: {error}");
                    None
                }
            };
            self.0 = Some((key, pipeline));
        }
        let (key, pipeline) = self.0.as_mut()?;
        let start = std::time::Instant::now();
        let result = pipeline.as_mut()?.run(inputs, frames, rest_start);
        let mode = key.mode;
        let audio = match result {
            Ok(audio) => {
                let name = match mode {
                    Mode::Score(_) => "Score", Mode::Local => "Local", Mode::Int8 => "Int8", Mode::Both => "Both",
                };
                tracing::info!("[rvc-accel] {name} frames={frames} wall={:.3}s", start.elapsed().as_secs_f64());
                Some(audio)
            }
            Err(error) => {
                tracing::warn!("[rvc-accel] using original decoder: {error}");
                *pipeline = None;
                None
            }
        };
        if matches!(mode, Mode::Score(options) if !options.reuse_sessions) {
            self.0 = None;
        }
        audio
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_options_compose_without_enabling_other_options() {
        for shape in [ScoreShape::Dynamic, ScoreShape::FixedMiddle] {
            for bits in 0..64 {
                let options = ScoreOptions {
                    shape,
                    hot_int8: bits & 1 != 0,
                    extra_int8: bits & 2 != 0,
                    channels_last: bits & 4 != 0,
                    reuse_sessions: bits & 8 != 0,
                    trim_silence: bits & 16 != 0,
                    tile_tail: bits & 32 != 0,
                };
                let recipes = score_recipes(options);
                let weights: Vec<_> = recipes.iter()
                    .flat_map(|(_, names)| names.lines())
                    .filter(|name| name.ends_with(".weight_quantized"))
                    .collect();
                let hot_count = weights.iter().filter(|name| name.starts_with("dec.resblocks.5.")).count();
                assert_eq!(hot_count, 6 * usize::from(options.hot_int8));
                assert_eq!(weights.len() - hot_count, 66 * usize::from(options.extra_int8));
                assert_eq!(rest_edges(options, 1200, Some(1000)), options.trim_silence.then_some((1020, 1180)));
            }
        }
    }

    #[test]
    fn all_dynamic_score_options_reuse_the_v3_recipes() {
        let options = ScoreOptions::fast();
        assert_eq!(options.shape, ScoreShape::Dynamic);
        assert_eq!(score_recipes(options), [recipe!("score-first"), recipe!("score-middle"), recipe!("score-tail")]);
        assert_eq!(rest_edges(options, 1400, Some(1000)), Some((1020, 1380)));
        assert_eq!(rest_edges(options, 1050, Some(1000)), None);
    }
}
