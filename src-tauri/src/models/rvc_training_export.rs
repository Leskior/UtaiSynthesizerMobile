//! Recover the unchanged PyTorch-layout G tensors embedded by Android ORT.
//! Never infer compatibility from a sidecar, a tensor name, or the input ABI alone.
use super::{rvc_mobile_import as mobile, rvc_roundtrip};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufReader, Read},
    ops::Range,
    path::Path,
};

// Signature of the tested Android ORT v2/40k inference branch. New artifact revisions
// must be verified and explicitly registered before being treated as this architecture.
const APPROVED: &[&str] = &["ca246074a78a175b7d6b4911a65db790f8839ee109fa4b09927e8d47239a229a"];
const LIMIT: u64 = 256 * 1024 * 1024;

fn bad(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

struct Field {
    tag: u32,
    wire: u8,
    val: u64,
    start: u64,
    payload: Range<u64>,
}

struct Wire {
    reader: BufReader<File>,
    pos: u64,
}

impl Wire {
    fn jump(&mut self, pos: u64) -> io::Result<()> {
        let delta = pos as i64 - self.pos as i64; // positions are bounded to LIMIT
        self.reader.seek_relative(delta)?;
        self.pos = pos;
        Ok(())
    }

    fn exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.reader.read_exact(buf)?;
        self.pos += buf.len() as u64;
        Ok(())
    }

    fn varint(&mut self, end: u64) -> io::Result<u64> {
        let mut value = 0;
        for shift in (0..=63).step_by(7) {
            if self.pos >= end {
                return Err(bad("truncated ONNX varint"));
            }
            let mut b = [0];
            self.exact(&mut b)?;
            if shift == 63 && b[0] > 1 {
                return Err(bad("overflowing ONNX varint"));
            }
            value |= u64::from(b[0] & 0x7f) << shift;
            if b[0] < 128 {
                return Ok(value);
            }
        }
        Err(bad("invalid ONNX varint"))
    }

    fn field(&mut self, end: u64) -> io::Result<Field> {
        let start = self.pos;
        let key = self.varint(end)?;
        let tag = u32::try_from(key >> 3).map_err(io::Error::other)?;
        if tag == 0 || tag >= 1 << 29 {
            return Err(bad("invalid ONNX field number"));
        }
        let wire = (key & 7) as u8;
        let (val, len) = match wire {
            0 => (self.varint(end)?, 0),
            1 => (0, 8),
            2 => (0, self.varint(end)?),
            5 => (0, 4),
            _ => return Err(bad("unsupported ONNX field encoding")),
        };
        if len > end - self.pos {
            return Err(bad("ONNX field exceeds its message"));
        }
        Ok(Field {
            tag,
            wire,
            val,
            start,
            payload: self.pos..self.pos + len,
        })
    }

    fn hash(&mut self, field: &Field, hash: &mut Sha256) -> io::Result<()> {
        self.jump(field.start)?;
        let mut buf = [0; 8192];
        while self.pos < field.payload.end {
            let n = (field.payload.end - self.pos).min(buf.len() as u64) as usize;
            self.exact(&mut buf[..n])?;
            hash.update(&buf[..n]);
        }
        Ok(())
    }
}

struct Parameter {
    dims: Vec<usize>,
    raw: Range<u64>,
}

fn scan_tensor(w: &mut Wire, end: u64) -> io::Result<(String, Option<Parameter>)> {
    let mut name = None;
    let mut dims = Vec::new();
    let mut dtype = None;
    let mut raw = None;
    let mut other = false;
    for _ in 0..64 {
        if w.pos == end {
            break;
        }
        let f = w.field(end)?;
        match (f.tag, f.wire) {
            (1, 0) => dims.push(usize::try_from(f.val).map_err(io::Error::other)?),
            (1, 2) => {
                while w.pos < f.payload.end {
                    dims.push(usize::try_from(w.varint(f.payload.end)?).map_err(io::Error::other)?);
                    if dims.len() > 8 {
                        return Err(bad("too many ONNX dimensions"));
                    }
                }
            }
            (2, 0) if dtype.is_none() => dtype = Some(f.val),
            (8, 2) if name.is_none() && f.payload.end - f.payload.start <= 256 => {
                let mut bytes = vec![0; (f.payload.end - f.payload.start) as usize];
                w.exact(&mut bytes)?;
                name = Some(String::from_utf8(bytes).map_err(io::Error::other)?);
            }
            (9, 2) if raw.is_none() => raw = Some(f.payload.clone()),
            _ => other = true,
        }
        if dims.len() > 8 {
            return Err(bad("too many ONNX dimensions"));
        }
        w.jump(f.payload.end)?;
    }
    if w.pos != end {
        return Err(bad("too many ONNX tensor fields"));
    }
    let name = name
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("missing ONNX initializer name"))?;
    if !name.starts_with("model.") {
        return Ok((name, None));
    }
    let raw = raw.ok_or_else(|| bad("missing embedded training weight"))?;
    if other
        || dtype != Some(1)
        || dims.is_empty()
        || dims.contains(&0)
        || dims.iter().try_fold(4u64, |n, &d| n.checked_mul(d as u64)) != Some(raw.end - raw.start)
    {
        return Err(bad(
            "expected a standalone contiguous Float32 training weight",
        ));
    }
    Ok((name, Some(Parameter { dims, raw })))
}

fn scan_graph(
    w: &mut Wire,
    end: u64,
    hash: &mut Sha256,
) -> io::Result<BTreeMap<String, Parameter>> {
    let mut names = BTreeSet::new();
    let mut params = BTreeMap::new();
    for _ in 0..20_000 {
        if w.pos == end {
            return Ok(params);
        }
        let field = w.field(end)?;
        match (field.tag, field.wire) {
            (5, 2) => {
                let (name, param) = scan_tensor(w, field.payload.end)?;
                if !names.insert(name.clone()) {
                    return Err(bad("duplicate ONNX initializer"));
                }
                match param {
                    Some(param) => {
                        params.insert(name, param);
                    }
                    None => w.hash(&field, hash)?,
                }
            }
            // Nodes (including attributes), ABI and non-weight constants are fingerprinted.
            (1 | 11 | 12, 2) => w.hash(&field, hash)?,
            // Name, doc string and intermediate annotations cannot supply parameters.
            (2 | 10 | 13, 2) => (),
            _ => return Err(bad("unrecognized Android RVC graph field")),
        }
        w.jump(field.payload.end)?;
    }
    Err(bad("too many ONNX graph fields"))
}

pub(crate) struct TrainedWeights {
    wire: Wire,
    params: BTreeMap<String, Parameter>,
    config: serde_json::Value,
}

impl TrainedWeights {
    fn inspect(onnx: &Path) -> io::Result<(Self, String)> {
        let file = File::open(onnx)?;
        let len = file.metadata()?.len();
        if len == 0 || len > LIMIT {
            return Err(bad("Android RVC ONNX exceeds export bounds"));
        }
        let mut wire = Wire {
            reader: BufReader::with_capacity(128 * 1024, file),
            pos: 0,
        };
        let mut hash = Sha256::new();
        hash.update(b"UTAI Android RVC graph signature v1\0");
        let mut params = None;
        let mut ir = false;
        for _ in 0..64 {
            if wire.pos == len {
                break;
            }
            let f = wire.field(len)?;
            match (f.tag, f.wire) {
                (1, 0) if !ir => {
                    ir = true;
                    wire.hash(&f, &mut hash)?;
                }
                (8, 2) => wire.hash(&f, &mut hash)?,
                (7, 2) if params.is_none() => {
                    hash.update(b"\0graph\0");
                    params = Some(scan_graph(&mut wire, f.payload.end, &mut hash)?);
                    hash.update(b"\0end-graph\0");
                }
                (2 | 3 | 4 | 6, 2) | (5, 0) => (),
                _ => return Err(bad("unrecognized Android RVC model field")),
            }
            wire.jump(f.payload.end)?;
        }
        if !ir || wire.pos != len {
            return Err(bad("incomplete Android RVC model header"));
        }
        let params = params.ok_or_else(|| bad("missing Android RVC inference graph"))?;
        let (_, recipe) =
            mobile::built_in("v2", 40_000).ok_or_else(|| bad("missing stock RVC template"))?;
        let plan: mobile::Plan = serde_json::from_slice(recipe).map_err(io::Error::other)?;
        let mut config = plan.config;
        let mut seen = BTreeSet::new();
        for slot in plan.initializers {
            for (key, mut shape) in slot.source.into_iter().zip(slot.shape) {
                let key = format!("model.{key}");
                let param = params
                    .get(&key)
                    .ok_or_else(|| bad("missing Android RVC parameter"))?;
                if slot.speaker_table {
                    let rows = param.dims[0];
                    if !(1..=1024).contains(&rows) {
                        return Err(bad("invalid RVC embedding table"));
                    }
                    shape[0] = rows;
                    config[15] = json!(rows);
                }
                if param.dims != shape || !seen.insert(key) {
                    return Err(bad("incompatible Android RVC parameter shape"));
                }
            }
        }
        if seen.len() != 457 || params.len() != seen.len() {
            return Err(bad("unexpected Android RVC parameter set"));
        }
        Ok((
            Self {
                wire,
                params,
                config: json!(config),
            },
            format!("{:x}", hash.finalize()),
        ))
    }

    pub(crate) fn open(onnx: &Path) -> io::Result<Self> {
        let (model, signature) = Self::inspect(onnx)?;
        if !APPROVED.contains(&signature.as_str()) {
            return Err(bad("unverified Android RVC inference graph revision"));
        }
        Ok(model)
    }

    pub(crate) fn write(mut self, out: File) -> io::Result<()> {
        let cfg = &self.config;
        let mut params: Vec<_> = self.params.into_iter().collect();
        // Follow the ONNX physical order to avoid random reads over the whole model.
        params.sort_unstable_by_key(|(_, param)| param.raw.start);
        rvc_roundtrip::write_pth(
            out,
            "v2",
            40_000,
            cfg,
            "Android ORT generator inference weights (not a training checkpoint)",
            |sink| {
                let mut buf = [0; 16384];
                for (key, param) in params {
                    self.wire.jump(param.raw.start)?;
                    let mut values =
                        Vec::with_capacity(((param.raw.end - param.raw.start) / 4) as usize);
                    while self.wire.pos < param.raw.end {
                        let n = (param.raw.end - self.wire.pos).min(buf.len() as u64) as usize;
                        self.wire.exact(&mut buf[..n])?;
                        for bytes in buf[..n].chunks_exact(4) {
                            let value = f32::from_le_bytes(bytes.try_into().unwrap());
                            if !value.is_finite() {
                                return Err(bad("non-finite Android RVC generator parameter"));
                            }
                            values.push(value);
                        }
                    }
                    if key.ends_with(".weight_v") {
                        let width = values.len() / param.dims[0];
                        for filter in values.chunks_exact(width) {
                            let norm = filter
                                .iter()
                                .map(|&x| f64::from(x).powi(2))
                                .sum::<f64>()
                                .sqrt();
                            if !(1e-12..=1e12).contains(&norm) {
                                return Err(bad("invalid Android RVC weight-normalization filter"));
                            }
                        }
                    }
                    sink(key.strip_prefix("model.").unwrap(), &param.dims, &values)?;
                }
                Ok(())
            },
        )
    }
}
