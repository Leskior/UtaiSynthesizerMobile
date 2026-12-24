//! Bounded reader for the canonical graph encoding produced by the mobile binder.
//! A JSON claim alone never enables export: use the baked graph and initializer headers.
use super::rvc_mobile_import::{built_in, initializer_header, Plan, Transform};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufReader, Read, Write},
    path::Path,
};

const MAX_ONNX: u64 = 256 * 1024 * 1024;
const MAX_NUMPY: u64 = 128 * 1024 * 1024;

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

pub(crate) const CORE_KEYS: &[&str] = &[
    "type",
    "version",
    "sample_rate",
    "features_dim",
    "hop_ms",
    "n_speakers",
    "min_frames",
    "inputs",
    "noise",
];

pub(crate) const TRAINED_PROFILE: &str = "rvc-v2-40k-f0-fp32-android-ort-inference-v1";

pub(crate) fn kind(sidecar: &Value) -> Option<&'static str> {
    if sidecar.get("rvc_roundtrip").is_some() {
        Some("rvc_roundtrip")
    } else if sidecar.get("rvc_training_origin").is_some() {
        Some("rvc_training_origin")
    } else {
        None
    }
}

pub(crate) fn training_origin(onnx: &Path) -> io::Result<Value> {
    Ok(
        json!({"kind":"android-ort", "version":1, "profile":TRAINED_PROFILE,
        "onnx_sha256":file_digest(onnx,MAX_ONNX)?}),
    )
}

fn check_abi(sidecar: &Value, feat: usize) -> bool {
    sidecar["type"] == "rvc"
        && sidecar["features_dim"] == feat
        && sidecar["min_frames"] == 12
        && sidecar["hop_ms"] == 10
        && sidecar["inputs"] == json!(["phone", "phone_lengths", "pitch", "pitchf", "sid", "rnd"])
        && sidecar["noise"] == json!({"rnd_input":[1,192,"T"],"default_scale":0.66666})
}

pub(crate) fn check_archive_layout(
    archive: &mut zip::ZipArchive<File>,
    size: u64,
    raw_manifest: &str,
    sidecar: &Value,
    stem: &str,
    name: &str,
    path: &Path,
) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let manifest = parse_strict_json(raw_manifest)?;
    let expected = json!({"format":"utai-model-package","version":1,"app":"UtaiSynthesizer","model_type":"rvc","stem":stem,"name":name});
    let reserved = matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if manifest != expected
        || stem.len() > 64
        || reserved
        || !stem
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        || !stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        || name.trim() != name
        || name.is_empty()
        || name.chars().count() > 128
        || name.chars().any(char::is_control)
        || size > 512 * 1024 * 1024
        || archive.offset() != 0
    {
        return Err(bad("invalid strict RVC manifest or archive size"));
    }
    let object = sidecar
        .as_object()
        .ok_or_else(|| bad("invalid RVC sidecar"))?;
    let variant = kind(sidecar).ok_or_else(|| bad("unmarked strict RVC package"))?;
    if CORE_KEYS.iter().any(|k| !object.contains_key(*k))
        || object
            .keys()
            .any(|k| k != "name" && k != variant && !CORE_KEYS.contains(&k.as_str()))
        || object.get("name").is_some_and(|v| v != name)
    {
        return Err(bad("invalid strict RVC sidecar keys or name"));
    }
    let mut members = std::collections::BTreeMap::from([
        ("utai-package/manifest.json".to_string(), 65536),
        (format!("{stem}.onnx"), MAX_ONNX),
        (format!("{stem}.json"), 65536),
    ]);
    if variant == "rvc_roundtrip" && !sidecar["rvc_roundtrip"]["retrieval"].is_null() {
        members.insert(format!("{stem}.npy"), MAX_NUMPY + 4108);
    }
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let cap = if entry.name() == "utai-package/" {
            0
        } else {
            members
                .remove(entry.name())
                .ok_or_else(|| bad("unexpected strict RVC archive member"))?
        };
        if entry.size() > cap
            || !matches!(
                entry.compression(),
                zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
            )
        {
            return Err(bad("invalid RVC archive member size or method"));
        }
    }
    if !members.is_empty() {
        return Err(bad("missing strict RVC archive member"));
    }

    // zip 2.x indexes central-directory records by name, hiding exact duplicates.
    // Strict v1 packs fit inside ordinary ZIP. Confirm the raw record count.
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(archive.central_directory_start()))?;
    for _ in 0..archive.len() {
        let mut h = [0; 46];
        file.read_exact(&mut h)?;
        let num = |i: usize| u16::from_le_bytes([h[i], h[i + 1]]);
        if h[..4] != *b"PK\x01\x02" || num(34) != 0 || num(8) & 1 != 0 {
            return Err(bad("invalid RVC ZIP central directory"));
        }
        file.seek(SeekFrom::Current(
            i64::from(num(28)) + i64::from(num(30)) + i64::from(num(32)),
        ))?;
    }
    let mut end = [0; 22];
    file.read_exact(&mut end)?;
    let num = |i: usize| u16::from_le_bytes([end[i], end[i + 1]]) as usize;
    if end[..4] != *b"PK\x05\x06"
        || num(4) != 0
        || num(6) != 0
        || num(8) != archive.len()
        || num(10) != archive.len()
        || file.stream_position()? + num(20) as u64 != size
    {
        return Err(bad("invalid or duplicate RVC ZIP directory records"));
    }
    Ok(())
}

// Compare the parsed JSON against a duplicate-free tree. serde_json::Value alone
// would otherwise silently accept a second value for the same key.
pub(crate) fn parse_strict_json(text: &str) -> io::Result<Value> {
    use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
    struct Strict(Value);
    impl<'de> Deserialize<'de> for Strict {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Strict;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("strict JSON")
                }
                fn visit_bool<E: de::Error>(self, v: bool) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_i64<E: de::Error>(self, v: i64) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_u64<E: de::Error>(self, v: u64) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_f64<E: de::Error>(self, v: f64) -> Result<Strict, E> {
                    serde_json::Number::from_f64(v)
                        .map(|v| Strict(v.into()))
                        .ok_or_else(|| E::custom("non-finite number"))
                }
                fn visit_unit<E: de::Error>(self) -> Result<Strict, E> {
                    Ok(Strict(Value::Null))
                }
                fn visit_str<E: de::Error>(self, s: &str) -> Result<Strict, E> {
                    Ok(Strict(s.into()))
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
                    let mut seq = Vec::new();
                    while let Some(Strict(v)) = a.next_element()? {
                        seq.push(v);
                    }
                    Ok(Strict(seq.into()))
                }
                fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
                    let mut map = serde_json::Map::new();
                    while let Some((key, Strict(v))) = a.next_entry::<String, Strict>()? {
                        if map.insert(key, v).is_some() {
                            return Err(de::Error::custom("duplicate JSON key"));
                        }
                    }
                    Ok(Strict(map.into()))
                }
            }
            d.deserialize_any(V)
        }
    }
    serde_json::from_str::<Strict>(text)
        .map(|v| v.0)
        .map_err(io::Error::other)
}

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(super) fn file_digest(path: &Path, cap: u64) -> io::Result<String> {
    let file = File::open(path)?;
    let mut h = Sha256::new();
    if io::copy(&mut file.take(cap + 1), &mut h)? > cap {
        return Err(bad("RVC file exceeds limit"));
    }
    Ok(format!("{:x}", h.finalize()))
}

pub(super) fn npy_info(path: &Path, dim: usize) -> io::Result<usize> {
    let mut r = BufReader::new(File::open(path)?);
    let mut magic = [0; 8];
    r.read_exact(&mut magic)?;
    if &magic[..6] != b"\x93NUMPY" {
        return Err(bad("expected a NumPy NPY file"));
    }
    let mut size = [0; 4];
    match magic[6..] {
        [1, 0] => r.read_exact(&mut size[..2])?,
        [2, 0] => r.read_exact(&mut size)?,
        _ => return Err(bad("unsupported NPY version")),
    }
    let n = u32::from_le_bytes(size) as usize;
    if n == 0 || n > 4096 {
        return Err(bad("invalid NPY header length"));
    }
    let mut head = vec![0; n];
    r.read_exact(&mut head)?;
    let s = std::str::from_utf8(&head).map_err(io::Error::other)?;
    if !s.is_ascii() || !s.ends_with('\n') {
        return Err(bad("invalid NPY header"));
    }
    let fields = s
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or_else(|| bad("invalid NPY dictionary"))?;
    let mut dtype = false;
    let mut order = false;
    let mut rows = None;
    let mut rest = fields.trim();
    while !rest.is_empty() {
        let (key, value) = rest
            .split_once(':')
            .ok_or_else(|| bad("invalid NPY dictionary key"))?;
        let value = value.trim_start();
        let (entry, tail) = if value.starts_with('(') {
            let (a, b) = value
                .split_once(')')
                .ok_or_else(|| bad("invalid NPY shape"))?;
            (&value[..a.len() + 1], b)
        } else {
            match value.split_once(',') {
                Some((a, _)) => (a, &value[a.len()..]),
                None => (value, ""),
            }
        };
        match key.trim() {
            "'descr'" | "\"descr\"" if !dtype && matches!(entry.trim(), "'<f4'" | "\"<f4\"") => {
                dtype = true
            }
            "'fortran_order'" | "\"fortran_order\"" if !order && entry.trim() == "False" => {
                order = true
            }
            "'shape'" | "\"shape\"" if rows.is_none() => {
                let shape = entry
                    .trim()
                    .strip_prefix('(')
                    .and_then(|s| s.strip_suffix(')'))
                    .ok_or_else(|| bad("invalid NPY shape"))?;
                let mut dims = shape.split(',').map(str::trim);
                let row = dims.next().and_then(|s| s.parse::<usize>().ok());
                let width = dims.next().and_then(|s| s.parse::<usize>().ok());
                if row.is_none()
                    || width != Some(dim)
                    || !matches!((dims.next(), dims.next()), (None, None) | (Some(""), None))
                {
                    return Err(bad(format!("RVC retrieval requires an N×{dim} matrix")));
                }
                rows = row;
            }
            _ => {
                return Err(bad(
                    "NPY requires finite C-order little-endian float32 data",
                ))
            }
        }
        let tail = tail.trim_start();
        rest = if tail.is_empty() {
            ""
        } else {
            tail.strip_prefix(',')
                .ok_or_else(|| bad("invalid NPY separator"))?
                .trim_start()
        };
    }
    let rows = rows
        .filter(|&n| n != 0 && dtype && order)
        .ok_or_else(|| bad("incomplete NPY header"))?;
    let mut bytes = rows
        .checked_mul(dim)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n as u64 <= MAX_NUMPY)
        .ok_or_else(|| bad("NPY exceeds the RVC index limit"))?;
    let mut buf = [0; 16 * 1024];
    while bytes > 0 {
        let n = bytes.min(buf.len());
        r.read_exact(&mut buf[..n])?;
        if buf[..n]
            .chunks_exact(4)
            .any(|x| !f32::from_le_bytes(x.try_into().unwrap()).is_finite())
        {
            return Err(bad("non-finite NPY retrieval value"));
        }
        bytes -= n;
    }
    if r.read(&mut buf[..1])? != 0 {
        return Err(bad("trailing bytes after NPY matrix"));
    }
    Ok(rows)
}

fn kit(version: &str, rate: u32) -> io::Result<(&'static [u8], &'static [u8], Plan)> {
    let (graph, recipe) =
        built_in(version, rate).ok_or_else(|| bad("unknown RVC rebuild template"))?;
    let plan: Plan = serde_json::from_slice(recipe).map_err(io::Error::other)?;
    if (
        plan.format,
        plan.f0,
        plan.version.as_str(),
        plan.sample_rate,
    ) != (1, 1, version, rate)
    {
        return Err(bad("invalid built-in RVC template"));
    }
    Ok((graph, recipe, plan))
}

pub(super) fn metadata(onnx: &Path, npy: Option<&Path>, sidecar: &Value) -> io::Result<Value> {
    let version = sidecar["version"]
        .as_str()
        .ok_or_else(|| bad("missing RVC version"))?;
    let rate = sidecar["sample_rate"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad("missing RVC sample rate"))?;
    let rows = sidecar["n_speakers"]
        .as_u64()
        .filter(|&n| (1..=1024).contains(&n))
        .ok_or_else(|| bad("invalid RVC speaker table"))?;
    let dim = if version == "v1" { 256 } else { 768 };
    let (graph, recipe, mut plan) = kit(version, rate)?;
    plan.config[15] = json!(rows);
    let retrieval = match npy {
        Some(p) => {
            json!({"rows":npy_info(p, dim)?, "dim": dim, "dtype":"float32-le", "order":"C", "ids":"zero-based-row", "metric":"l2", "export_index":"flat-l2", "npy_sha256":file_digest(p, MAX_NUMPY+4108)?})
        }
        None => Value::Null,
    };
    let rate_k = rate / 1000;
    let mode = if npy.is_some() {
        "rebuild"
    } else {
        "rebuild-no-index"
    };
    Ok(
        json!({"profile":format!("rvc-{version}-{rate_k}k-f0-fp32-{mode}-v1"), "f0":1, "precision":"fp32", "config":plan.config,
        "template":{"id":format!("utai-stock-rvc-{version}-{rate}-f0"), "map_version":1, "graph_sha256":digest(graph), "recipe_sha256":digest(recipe)},
        "onnx_sha256":file_digest(onnx,MAX_ONNX)?, "retrieval":retrieval}),
    )
}

fn read_match(reader: &mut impl Read, expected: &[u8]) -> io::Result<()> {
    let mut buf = [0; 4096];
    for b in expected.chunks(buf.len()) {
        reader.read_exact(&mut buf[..b.len()])?;
        if b != &buf[..b.len()] {
            return Err(bad("ONNX does not match the canonical RVC template"));
        }
    }
    Ok(())
}

fn walk(
    onnx: &Path,
    sidecar: &Value,
    mut on_weight: impl FnMut(&str, &[usize], &[f32]) -> io::Result<()>,
) -> io::Result<()> {
    let version = sidecar["version"]
        .as_str()
        .ok_or_else(|| bad("missing RVC version"))?;
    let rate = sidecar["sample_rate"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad("missing RVC rate"))?;
    let rows = sidecar["n_speakers"]
        .as_u64()
        .filter(|&n| (1..=1024).contains(&n))
        .ok_or_else(|| bad("invalid RVC speaker table"))? as usize;
    let (graph, _, plan) = kit(version, rate)?;
    let file = File::open(onnx)?;
    if file.metadata()?.len() > MAX_ONNX {
        return Err(bad("ONNX exceeds the RVC limit"));
    }
    let mut r = BufReader::new(file);
    read_match(&mut r, graph)?;
    for slot in plan.initializers {
        let mut dims = slot.dims;
        let mut shapes = slot.shape;
        if slot.speaker_table {
            dims[0] = rows;
            shapes[0][0] = rows;
        }
        let count = dims.iter().product::<usize>();
        read_match(&mut r, &initializer_header(&slot.name, &dims, count)?)?;
        let mut values = Vec::with_capacity(count);
        let mut buf = [0; 16384];
        while values.len() < count {
            let n = (count - values.len()).min(buf.len() / 4) * 4;
            r.read_exact(&mut buf[..n])?;
            for x in buf[..n].chunks_exact(4) {
                let f = f32::from_le_bytes(x.try_into().unwrap());
                if !f.is_finite() {
                    return Err(bad("non-finite RVC initializer"));
                }
                values.push(f);
            }
        }
        if matches!(slot.transform, Transform::Transpose) {
            values = (0..count)
                .map(|i| values[(i % dims[0]) * dims[1] + i / dims[0]])
                .collect();
        }
        if slot.source.len() == 1 {
            on_weight(&slot.source[0], &shapes[0], &values)?;
        } else {
            let width = count / shapes[0][0];
            let mut norms = Vec::with_capacity(shapes[0][0]);
            for v in values.chunks_exact_mut(width) {
                let n = v.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>().sqrt();
                if n == 0.0 {
                    v[0] = 1.;
                } else if !(1e-12..=1e12).contains(&n) {
                    return Err(bad("RVC weight norm outside rebuild bounds"));
                }
                norms.push(n as f32);
            }
            on_weight(&slot.source[0], &shapes[0], &norms)?;
            on_weight(&slot.source[1], &shapes[1], &values)?;
        }
    }
    if r.read(&mut [0])? != 0 {
        return Err(bad("trailing bytes in canonical RVC ONNX"));
    }
    Ok(())
}

pub(super) fn check_weights(onnx: &Path, sidecar: &Value) -> io::Result<()> {
    walk(onnx, sidecar, |_, _, _| Ok(()))
}

pub(super) fn validate(onnx: &Path, npy: Option<&Path>, sidecar: &Value) -> io::Result<Value> {
    let meta = metadata(onnx, npy, sidecar)?;
    let feat = if sidecar["version"] == "v1" { 256 } else { 768 };
    if sidecar["rvc_roundtrip"] != meta || !check_abi(sidecar, feat) {
        return Err(bad(
            "RVC package metadata does not match the model and retrieval files",
        ));
    }
    check_weights(onnx, sidecar)?;
    Ok(meta)
}

pub(crate) fn read_sidecar(onnx: &Path) -> io::Result<Value> {
    let mut bytes = Vec::new();
    File::open(onnx.with_extension("json"))?
        .take(65537)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(bad("RVC sidecar exceeds limit"));
    }
    parse_strict_json(std::str::from_utf8(&bytes).map_err(io::Error::other)?)
}

pub(crate) fn validate_if_marked(onnx: &Path) -> io::Result<Option<(Value, Value)>> {
    let sidecar = match read_sidecar(onnx) {
        Ok(sidecar) => sidecar,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if sidecar.get("rvc_roundtrip").is_none() {
        return Ok(None);
    }
    if sidecar.get("rvc_training_origin").is_some() {
        return Err(bad("conflicting RVC profiles"));
    }
    let npy = onnx.with_extension("npy");
    let meta = validate(onnx, npy.is_file().then_some(npy.as_path()), &sidecar)?;
    Ok(Some((sidecar, meta)))
}

pub(crate) fn validate_portable(onnx: &Path) -> io::Result<Option<Value>> {
    let sidecar = match read_sidecar(onnx) {
        Ok(sidecar) => sidecar,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            // Legacy sidecars may need the registry's tolerant recovery path.
            // Never downgrade a readable claim of a strict profile.
            let mut bytes = Vec::new();
            File::open(onnx.with_extension("json"))?
                .take(65_537)
                .read_to_end(&mut bytes)?;
            if bytes
                .windows(b"rvc_roundtrip".len())
                .any(|x| x == b"rvc_roundtrip")
                || bytes
                    .windows(b"rvc_training_origin".len())
                    .any(|x| x == b"rvc_training_origin")
            {
                return Err(e);
            }
            return Ok(None);
        }
    };
    let npy = onnx.with_extension("npy");
    match kind(&sidecar) {
        Some("rvc_roundtrip") => {
            if sidecar.get("rvc_training_origin").is_some() {
                return Err(bad("conflicting RVC profiles"));
            }
            validate(onnx, npy.is_file().then_some(npy.as_path()), &sidecar)?;
        }
        Some("rvc_training_origin") => {
            if !check_abi(&sidecar, 768)
                || sidecar["version"] != "v2"
                || sidecar["sample_rate"] != 40000
                || sidecar["n_speakers"] != 1
                || npy.exists()
                || sidecar["rvc_training_origin"] != training_origin(onnx)?
            {
                return Err(bad("invalid Android ORT inference package"));
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(sidecar))
}

fn text(p: &mut Vec<u8>, s: &str) {
    p.push(b'X');
    p.extend((s.len() as u32).to_le_bytes());
    p.extend(s.as_bytes());
}
fn integer(p: &mut Vec<u8>, n: i32) {
    p.push(b'J');
    p.extend(n.to_le_bytes());
}

fn pickle_value(p: &mut Vec<u8>, value: &Value) -> io::Result<()> {
    match value {
        Value::String(s) => text(p, s),
        Value::Number(n) if n.is_i64() => integer(
            p,
            i32::try_from(n.as_i64().unwrap()).map_err(io::Error::other)?,
        ),
        Value::Number(n) => {
            p.push(b'G');
            p.extend(
                n.as_f64()
                    .ok_or_else(|| bad("invalid number"))?
                    .to_be_bytes(),
            );
        }
        Value::Array(a) => {
            p.push(b']');
            if !a.is_empty() {
                p.push(b'(');
                for x in a {
                    pickle_value(p, x)?;
                }
                p.push(b'e');
            }
        }
        _ => return Err(bad("unsupported RVC config value")),
    }
    Ok(())
}

pub(crate) fn export_pth(out: File, onnx: &Path, sidecar: &Value, meta: &Value) -> io::Result<()> {
    let rate = sidecar["sample_rate"]
        .as_u64()
        .ok_or_else(|| bad("missing RVC rate"))?;
    let version = sidecar["version"]
        .as_str()
        .ok_or_else(|| bad("missing RVC version"))?;
    write_pth(
        out,
        version,
        rate,
        &meta["config"],
        "Inference weights reconstructed by Utai",
        |sink| walk(onnx, sidecar, sink),
    )
}

pub(super) type WeightSink<'a> = dyn FnMut(&str, &[usize], &[f32]) -> io::Result<()> + 'a;

pub(super) fn write_pth(
    out: File,
    version: &str,
    rate: u64,
    config: &Value,
    info: &str,
    weights: impl FnOnce(&mut WeightSink<'_>) -> io::Result<()>,
) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new(out);
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut pickle = b"\x80\x02}(".to_vec();
    text(&mut pickle, "weight");
    pickle.extend(b"}(");
    let mut i = 0;
    weights(&mut |key, shape, data| {
        let storage = format!("{i}");
        i += 1;
        zip.start_file(format!("archive/data/{storage}"), opts)?;
        let mut buf = [0; 16384];
        for xs in data.chunks(buf.len() / 4) {
            for (bytes, x) in buf.chunks_exact_mut(4).zip(xs) {
                bytes.copy_from_slice(&x.to_le_bytes());
            }
            zip.write_all(&buf[..xs.len() * 4])?;
        }
        text(&mut pickle, key);
        pickle.extend(b"ctorch._utils\n_rebuild_tensor_v2\n((");
        text(&mut pickle, "storage");
        pickle.extend(b"ctorch\nFloatStorage\n");
        text(&mut pickle, &storage);
        text(&mut pickle, "cpu");
        integer(&mut pickle, data.len() as i32);
        pickle.extend(b"tQ");
        integer(&mut pickle, 0);
        pickle.push(b'(');
        for &size in shape {
            integer(&mut pickle, size as i32);
        }
        pickle.push(b't');
        pickle.push(b'(');
        let mut stride = data.len();
        for &size in shape {
            stride /= size;
            integer(&mut pickle, stride as i32);
        }
        pickle.push(b't');
        pickle.extend(b"\x89ccollections\nOrderedDict\n)RtR");
        Ok(())
    })?;
    pickle.push(b'u');
    for (key, value) in [
        ("config", config.clone()),
        ("version", json!(version)),
        ("f0", json!(1)),
        ("sr", json!(format!("{}k", rate / 1000))),
        ("info", json!(info)),
    ] {
        text(&mut pickle, key);
        pickle_value(&mut pickle, &value)?;
    }
    pickle.extend(b"u.");
    for (name, bytes) in [
        ("archive/data.pkl", pickle.as_slice()),
        ("archive/version", b"3\n"),
        ("archive/byteorder", b"little"),
    ] {
        zip.start_file(name, opts)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?.sync_all()
}
