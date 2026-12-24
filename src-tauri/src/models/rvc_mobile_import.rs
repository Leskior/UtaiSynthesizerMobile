//! Bind a verified, weight-free dynamic Utai RVC template to an exported checkpoint.
//! Phone-side code uses Rust, ZIP, JSON, and ONNX bytes; no Python or PyTorch runtime.
use super::torch_pickle::{self, Kind, State, Tensor};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
use zip::{CompressionMethod, ZipArchive};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Plan {
    pub(super) format: u8,
    pub(super) version: String,
    pub(super) sample_rate: u32,
    pub(super) f0: u8,
    pub(super) config: Vec<serde_json::Value>,
    pub(super) initializers: Vec<Slot>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Slot {
    pub(super) name: String,
    pub(super) source: Vec<String>,
    pub(super) shape: Vec<Vec<usize>>,
    pub(super) transform: Transform,
    pub(super) dims: Vec<usize>,
    pub(super) speaker_table: bool,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Transform {
    Keep,
    Transpose,
}

pub(super) struct Checkpoint {
    pub(super) zip: ZipArchive<File>,
    pub(super) prefix: String,
    pub(super) state: State,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl Checkpoint {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        if file.metadata()?.len() > 640 * 1024 * 1024 {
            return Err(bad("RVC checkpoint exceeds 640 MiB"));
        }
        let mut zip =
            ZipArchive::new(file).map_err(|_| bad("expected a modern PyTorch ZIP checkpoint"))?;
        if zip.len() > 2048 {
            return Err(bad("too many RVC checkpoint ZIP entries"));
        }
        let mut found = None;
        let mut names = BTreeSet::new();
        for i in 0..zip.len() {
            let e = zip.by_index(i)?;
            let name = e.name();
            if name.len() > 240
                || name.contains('\\')
                || e.enclosed_name().is_none()
                || !names.insert(name.to_owned())
            {
                return Err(bad("ambiguous or invalid RVC checkpoint ZIP path"));
            }
            if let Some(prefix) = name.strip_suffix("/data.pkl") {
                if prefix.contains('/') || found.replace(prefix.to_owned()).is_some() {
                    return Err(bad("invalid RVC checkpoint root"));
                }
            }
        }
        let prefix = found.ok_or_else(|| bad("missing PyTorch ZIP data.pkl"))?;
        let mut meta = Vec::new();
        Self::entry(&mut zip, &format!("{prefix}/data.pkl"), 1024 * 1024)?
            .read_to_end(&mut meta)?;
        let byteorder = format!("{prefix}/byteorder");
        if names.contains(&byteorder) {
            let mut order = Vec::new();
            Self::entry(&mut zip, &byteorder, 8)?.read_to_end(&mut order)?;
            if order != b"little" {
                return Err(bad("unsupported checkpoint byte order"));
            }
        }
        Ok(Self {
            zip,
            prefix,
            state: torch_pickle::parse(&meta)?,
        })
    }
    fn entry<'a>(
        zip: &'a mut ZipArchive<File>,
        name: &str,
        max: u64,
    ) -> io::Result<impl Read + 'a> {
        let z = zip.by_name(name)?;
        if z.size() > max
            || z.is_dir()
            || !matches!(
                z.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(bad("unsupported or oversized checkpoint ZIP entry"));
        }
        // Do not trust the archive's declared decompressed length as a read limit.
        Ok(z.take(max + 1))
    }
    pub fn profile(&self) -> io::Result<(&str, u32)> {
        let version = self.state.text("version").unwrap_or("v1");
        if self.state.has("version") && self.state.text("version").is_none() {
            return Err(bad("invalid RVC version field"));
        }
        if !matches!(version, "v1" | "v2")
            || self.state.has("f0") && self.state.integer("f0") != Some(1)
        {
            return Err(bad(
                "only stock v1/v2 f0 RVC inference checkpoints are supported",
            ));
        }
        if self.state.has("speakers") && !self.state.speaker_labels().is_some_and(|n| n <= 1) {
            return Err(bad(
                "RVC checkpoints with speaker-blend metadata are not supported yet",
            ));
        }
        let config = self.state.config_json()?;
        let cfg = config
            .as_array()
            .filter(|a| a.len() == 18)
            .ok_or_else(|| bad("expected an 18-field RVC config"))?;
        let sr = match (cfg[17].as_u64(), cfg[17].as_str()) {
            (Some(v @ (32000 | 40000 | 48000)), _) => v as u32,
            (_, Some("32k")) => 32000,
            (_, Some("40k")) => 40000,
            (_, Some("48k")) => 48000,
            _ => return Err(bad("expected RVC sample rate 32/40/48 kHz")),
        };
        if self.state.has("sr") {
            let sr_tag = match (self.state.integer("sr"), self.state.text("sr")) {
                (Some(v @ (32000 | 40000 | 48000)), _) => v as u32,
                (_, Some("32k")) => 32000,
                (_, Some("40k")) => 40000,
                (_, Some("48k")) => 48000,
                _ => return Err(bad("invalid RVC sample-rate metadata")),
            };
            if sr_tag != sr {
                return Err(bad(
                    "RVC sample-rate metadata disagrees with architecture config",
                ));
            }
        }
        if self.state.has("vocoder")
            && !matches!(self.state.text("vocoder"), Some("HiFi-GAN" | "hifigan"))
        {
            return Err(bad("custom RVC vocoder not supported"));
        }
        Ok((version, sr))
    }
    pub fn bind(
        &mut self,
        graph: &[u8],
        plan: &[u8],
        out: &mut impl Write,
    ) -> io::Result<serde_json::Value> {
        let plan: Plan = serde_json::from_slice(plan).map_err(io::Error::other)?;
        let (version, sr) = self.profile()?;
        if plan.format != 1
            || plan.version != version
            || plan.sample_rate != sr
            || plan.f0 != 1
            || plan.config.len() != 18
            || plan.initializers.len() > 1024
        {
            return Err(bad(
                "RVC template metadata does not match the checkpoint profile",
            ));
        }
        let cfg = self.state.config_json()?;
        // Training-only FFT size, segment size, dropout, and declared speaker count aren't used by the graph.
        for i in [2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 16] {
            if cfg[i] != plan.config[i] {
                return Err(bad(format!("unsupported RVC topology (config field {i})")));
            }
        }
        let version = version.to_owned();
        let feature_dim = if version == "v1" { 256 } else { 768 };
        let state = &self.state;
        let w = state.weights()?;
        let speaker = w
            .get("emb_g.weight")
            .ok_or_else(|| bad("missing RVC speaker embedding"))?;
        if speaker.shape.len() != 2 || !(1..=1024).contains(&speaker.shape[0]) {
            return Err(bad("unsupported RVC speaker embedding"));
        }
        let speakers = speaker.shape[0];
        let mut expected = BTreeSet::new();
        let mut names = BTreeSet::new();
        for slot in &plan.initializers {
            if !names.insert(&slot.name)
                || slot.source.len() != slot.shape.len()
                || !matches!(slot.source.len(), 1 | 2)
            {
                return Err(bad("invalid RVC template slot"));
            }
            for (key, shape) in slot.source.iter().zip(&slot.shape) {
                expected.insert(key.as_str());
                let t = w
                    .get(key.as_str())
                    .ok_or_else(|| bad(format!("missing required RVC tensor {key}")))?;
                let dims = if slot.speaker_table {
                    vec![speakers, shape[1]]
                } else {
                    shape.clone()
                };
                if t.shape != dims {
                    return Err(bad(format!("wrong shape for RVC tensor {key}")));
                }
            }
        }
        if expected.len() != w.len() || !w.keys().all(|k| expected.contains(k)) {
            return Err(bad(
                "checkpoint has unmatched tensors; refusing a non-stock or training graph",
            ));
        }
        out.write_all(graph)?;
        for slot in &plan.initializers {
            let first = read_tensor(&mut self.zip, &self.prefix, w[slot.source[0].as_str()])?;
            let mut dims = slot.dims.clone();
            let mut values = if slot.source.len() == 1 {
                first
            } else {
                let mut v = read_tensor(&mut self.zip, &self.prefix, w[slot.source[1].as_str()])?;
                let width = v
                    .len()
                    .checked_div(first.len())
                    .filter(|&k| k > 0 && k * first.len() == v.len())
                    .ok_or_else(|| bad("invalid RVC weight normalization shape"))?;
                for (v, g) in v.chunks_exact_mut(width).zip(first) {
                    let norm = v.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>().sqrt();
                    if norm == 0.0 {
                        return Err(bad("zero-norm RVC convolution weight"));
                    }
                    let scale = f64::from(g) / norm;
                    for x in v {
                        *x = (f64::from(*x) * scale) as f32;
                    }
                }
                v
            };
            if slot.speaker_table {
                if !matches!(slot.transform, Transform::Keep) || dims.len() != 2 {
                    return Err(bad("invalid speaker table slot"));
                }
                dims[0] = speakers;
            }
            if matches!(slot.transform, Transform::Transpose) {
                if dims.len() != 2 || dims[0] * dims[1] != values.len() {
                    return Err(bad("invalid transpose slot"));
                }
                let (d0, d1) = (dims[0], dims[1]);
                values = (0..values.len())
                    .map(|i| values[(i % d1) * d0 + i / d1])
                    .collect();
            }
            if dims.iter().product::<usize>() != values.len()
                || values.iter().any(|x| !x.is_finite())
            {
                return Err(bad("invalid RVC initializer values"));
            }
            append_initializer(out, &slot.name, &dims, &values)?;
        }
        Ok(
            serde_json::json!({"type":"rvc","version":version,"sample_rate":sr,"features_dim":feature_dim,
            "hop_ms":10,"n_speakers":speakers,"min_frames":12,"inputs":["phone","phone_lengths","pitch","pitchf","sid","rnd"],
            "noise":{"rnd_input":[1,plan.config[2],"T"],"default_scale":0.66666}}),
        )
    }
}

fn half(x: u16) -> f32 {
    let sign = u32::from(x & 0x8000) << 16;
    let mantissa = u32::from(x & 1023);
    match (x >> 10) & 31 {
        0 => {
            f32::from_bits(sign)
                + if sign == 0 { 1.0 } else { -1.0 } * (mantissa as f32) * 2f32.powi(-24)
        }
        31 => f32::from_bits(sign | 0x7f800000 | (mantissa << 13)),
        expo => f32::from_bits(sign | ((u32::from(expo) + 112) << 23) | (mantissa << 13)),
    }
}

pub(super) fn read_tensor(
    zip: &mut ZipArchive<File>,
    prefix: &str,
    t: &Tensor,
) -> io::Result<Vec<f32>> {
    let item = match t.storage.kind {
        Kind::F32 => 4,
        Kind::F16 | Kind::BF16 => 2,
        Kind::I64Counter => return Err(bad("non-float weight tensor")),
    };
    let n = t.storage.len * item;
    let mut z = Checkpoint::entry(zip, &format!("{prefix}/data/{}", t.storage.key), n as u64)?;
    let mut raw = Vec::with_capacity(n);
    z.read_to_end(&mut raw)?;
    if raw.len() != n {
        return Err(bad("RVC tensor storage length mismatch"));
    }
    let count = t.shape.iter().product();
    let mut values = Vec::with_capacity(count);
    for flat in 0..count {
        let mut off = t.offset;
        let mut i = flat;
        for (&d, &s) in t.shape.iter().zip(&t.stride).rev() {
            off += (i % d) * s;
            i /= d;
        }
        let offset = off * item;
        let b = &raw[offset..offset + item];
        let x = match t.storage.kind {
            Kind::F16 => half(u16::from_le_bytes(b.try_into().unwrap())),
            Kind::BF16 => {
                f32::from_bits(u32::from(u16::from_le_bytes(b.try_into().unwrap())) << 16)
            }
            Kind::F32 => f32::from_le_bytes(b.try_into().unwrap()),
            Kind::I64Counter => unreachable!("non-float tensors are rejected before reading"),
        };
        if !x.is_finite() {
            return Err(bad("non-finite RVC checkpoint weight"));
        }
        values.push(x);
    }
    Ok(values)
}

fn varint(w: &mut impl Write, mut x: usize) -> io::Result<()> {
    let mut bytes = [0u8; 10];
    let mut i = 0;
    while x >= 128 {
        bytes[i] = (x as u8) | 128;
        i += 1;
        x >>= 7;
    }
    bytes[i] = x as u8;
    w.write_all(&bytes[..=i])
}

pub(super) fn append_initializer(
    out: &mut impl Write,
    name: &str,
    dims: &[usize],
    data: &[f32],
) -> io::Result<()> {
    out.write_all(&initializer_header(name, dims, data.len())?)?;
    let mut buf = [0u8; 16384];
    for chunk in data.chunks(buf.len() / 4) {
        for (bin, x) in buf.chunks_exact_mut(4).zip(chunk) {
            bin.copy_from_slice(&x.to_le_bytes());
        }
        out.write_all(&buf[..4 * chunk.len()])?;
    }
    Ok(())
}

pub(super) fn initializer_header(name: &str, dims: &[usize], count: usize) -> io::Result<Vec<u8>> {
    // Append one ModelProto.graph (7) fragment containing one GraphProto.initializer (5).
    // Protobuf merges singular submessages and appends repeated fields when decoding.
    let mut head = Vec::new();
    for &d in dims {
        head.push(1 << 3);
        varint(&mut head, d)?;
    }
    head.extend([2 << 3, 1]); // FLOAT
    head.push((8 << 3) | 2);
    varint(&mut head, name.len())?;
    head.extend(name.as_bytes());
    head.push((9 << 3) | 2);
    varint(&mut head, count * 4)?;
    let bytes = head.len() + count * 4;
    let mut wrapper = vec![(5 << 3) | 2];
    varint(&mut wrapper, bytes)?;
    let mut header = vec![(7 << 3) | 2];
    varint(&mut header, wrapper.len() + bytes)?;
    header.extend(wrapper);
    header.extend(head);
    Ok(header)
}

#[cfg(any(target_os = "android", test))]
pub(super) fn built_in(version: &str, sr: u32) -> Option<(&'static [u8], &'static [u8])> {
    macro_rules! kit {
        ($key:literal) => {
            (
                include_bytes!(concat!("../../android/rvc-import-kit/", $key, ".graph")).as_slice(),
                include_bytes!(concat!("../../android/rvc-import-kit/", $key, ".json")).as_slice(),
            )
        };
    }
    Some(match (version, sr) {
        ("v1", 32_000) => kit!("v1-32000"),
        ("v1", 40_000) => kit!("v1-40000"),
        ("v1", 48_000) => kit!("v1-48000"),
        ("v2", 32_000) => kit!("v2-32000"),
        ("v2", 40_000) => kit!("v2-40000"),
        ("v2", 48_000) => kit!("v2-48000"),
        _ => return None,
    })
}

#[cfg(target_os = "android")]
pub(super) struct Prepared(std::path::PathBuf);

#[cfg(target_os = "android")]
impl Prepared {
    pub fn onnx(&self) -> std::path::PathBuf {
        self.0.join("voice.onnx")
    }
    pub fn index(&self) -> Option<std::path::PathBuf> {
        let p = self.0.join("voice.npy");
        p.is_file().then_some(p)
    }
}

#[cfg(target_os = "android")]
impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "android")]
pub(super) fn check_dynamic_output(p: &Path, feat: i64, sr: u32) -> crate::Result<()> {
    use crate::inference::engine::{DeviceConfig, InputTensor, OnnxEngine, OutputTensor};
    let engine = OnnxEngine::new_rvc_validation_cpu();
    let id = engine.load_model_on(p, false, DeviceConfig::Cpu)?;
    for t in [16i64, 31] {
        let float = |data, shape| InputTensor::F32 { data, shape };
        let int = |data, shape| InputTensor::I64 { data, shape };
        let values = engine.run_typed(&id, vec![
            ("phone", float(vec![0.03; (t*feat) as usize], vec![1,t,feat])),
            ("phone_lengths", int(vec![t], vec![1])),
            ("pitch", int(vec![66; t as usize], vec![1,t])),
            ("pitchf", float(vec![173.; t as usize], vec![1,t])),
            ("sid", int(vec![0], vec![1])),
            ("rnd", float(vec![0.; (t*192) as usize], vec![1,192,t])),
        ])?;
        let n = t * i64::from(sr) / 100;
        if !matches!(values.as_slice(), [OutputTensor::F32{data,shape}] if shape == &[1,1,n] && data.len() == n as usize && data.iter().all(|x|x.is_finite())) {
            return Err(bad("ORT returned an invalid dynamic waveform").into());
        }
    }
    Ok(())
}

/// Preflight with a fresh staging directory. Unsupported topology, malformed weights or
/// a bad explicit FAISS index cannot evict an existing same-name voice.
#[cfg(target_os = "android")]
pub(super) fn prepare(
    dir: &Path,
    src: &Path,
    index: Option<&Path>,
    app_dir: &Path,
) -> crate::Result<Prepared> {
    use std::{fs, io::BufWriter};

    let result = (|| -> crate::Result<_> {
        let mut ckpt = Checkpoint::open(src)?;
        let (version, sr) = ckpt.profile()?;
        let feat = if version == "v1" { 256 } else { 768 };
        let (graph, plan) =
            built_in(version, sr).ok_or_else(|| bad("no matching mobile template"))?;
        let temp = dir.join(format!(".rvc-import-{:016x}", rand::random::<u64>()));
        fs::create_dir(&temp)?;
        let staged = Prepared(temp);
        let p = staged.onnx();
        let mut out = BufWriter::with_capacity(
            128 * 1024,
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&p)?,
        );
        let mut json = ckpt.bind(graph, plan, &mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        drop(ckpt);

        check_dynamic_output(&p, feat, sr)?;
        if let Some(index) = index {
            let dest = staged.0.join("voice.npy");
            match index
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("index") => {
                    super::convert::convert_index_to_npy(index, &dest, app_dir, feat as u32)?
                }
                Some("npy") => {
                    super::rvc_roundtrip::npy_info(index, feat as usize)?;
                    fs::copy(index, dest)?;
                }
                _ => return Err(bad("RVC retrieval attachment must be NPY or INDEX").into()),
            }
        }
        json["rvc_roundtrip"] =
            super::rvc_roundtrip::metadata(&p, staged.index().as_deref(), &json)?;
        super::rvc_roundtrip::check_weights(&p, &json)?;
        fs::write(p.with_extension("json"), serde_json::to_vec_pretty(&json)?)?;
        tracing::info!("Android RVC import: stock RVC {sr} Hz preflight passed, no Python runtime");
        Ok(staged)
    })();
    result.map_err(|e| crate::UtaiError::Model(format!("RVC_MOBILE_IMPORT_FAILED: {e}")))
}
