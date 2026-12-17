//! Rehydrate a tested ONNX graph layout from the installed model's own weights.
//! Recipe files contain graph metadata and calibration constants. The source SHA-256
//! is checked by the caller before interpreting a recipe.
use std::collections::HashMap;

pub(super) type RecipeResult<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
struct Field<'a> {
    number: u64,
    wire: u64,
    payload: &'a [u8],
    encoded: &'a [u8],
}

fn varint(data: &mut &[u8]) -> RecipeResult<u64> {
    let mut value = 0;
    for shift in (0..=63).step_by(7) {
        let (byte, rest) = data.split_first().ok_or("truncated ONNX varint")?;
        *data = rest;
        if shift == 63 && *byte > 1 {
            return Err("ONNX varint overflow");
        }
        value |= u64::from(*byte & 127) << shift;
        if *byte < 128 {
            return Ok(value);
        }
    }
    Err("ONNX varint overflow")
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> RecipeResult<&'a [u8]> {
    if len > data.len() {
        return Err("truncated ONNX field");
    }
    let (value, rest) = data.split_at(len);
    *data = rest;
    Ok(value)
}

fn fields(mut data: &[u8]) -> RecipeResult<Vec<Field<'_>>> {
    let mut result = Vec::new();
    while !data.is_empty() {
        let before = data;
        let key = varint(&mut data)?;
        let wire = key & 7;
        let payload = match wire {
            0 => {
                let encoded = data;
                varint(&mut data)?;
                &encoded[..encoded.len() - data.len()]
            }
            1 => take(&mut data, 8)?,
            2 => {
                let len = usize::try_from(varint(&mut data)?).map_err(|_| "oversized ONNX field")?;
                take(&mut data, len)?
            }
            5 => take(&mut data, 4)?,
            _ => return Err("unsupported ONNX wire type"),
        };
        result.push(Field { number: key >> 3, wire, payload, encoded: &before[..before.len() - data.len()] });
    }
    Ok(result)
}

fn get(data: &[u8], number: u64) -> RecipeResult<&[u8]> {
    fields(data)?.into_iter().find(|field| field.number == number && field.wire == 2)
        .map(|field| field.payload).ok_or("missing ONNX message field")
}

fn put_varint(out: &mut Vec<u8>, mut value: usize) {
    while value >= 128 {
        out.push((value as u8) | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

fn put(out: &mut Vec<u8>, number: usize, data: &[u8]) {
    put_varint(out, (number << 3) | 2);
    put_varint(out, data.len());
    out.extend_from_slice(data);
}

type Initializers<'a> = HashMap<&'a str, &'a [u8]>;

fn initializers(graph: &[u8]) -> RecipeResult<Initializers<'_>> {
    fields(graph)?.into_iter().filter(|field| field.number == 5 && field.wire == 2)
        .map(|field| {
            let name = std::str::from_utf8(get(field.payload, 8)?).map_err(|_| "invalid tensor name")?;
            Ok((name, field.payload))
        }).collect()
}

pub(super) fn source_initializers(model: &[u8]) -> RecipeResult<Initializers<'_>> {
    initializers(get(model, 7)?)
}

fn f32_values(tensor: &[u8]) -> RecipeResult<Vec<f32>> {
    // ONNX TensorProto supports packed float_data and raw_data. These recipes use both.
    let bytes = get(tensor, 9).or_else(|_| get(tensor, 4))?;
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return Err("invalid FP32 initializer length");
    }
    let values: Vec<_> = bytes.chunks_exact(4).map(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]])).collect();
    if values.iter().any(|v| !v.is_finite()) {
        return Err("nonfinite FP32 initializer");
    }
    Ok(values)
}

fn quantized(name: &str, source: &Initializers<'_>, params: &Initializers<'_>) -> RecipeResult<Vec<u8>> {
    let float_name = name.strip_suffix("_quantized").ok_or("invalid quantized tensor name")?;
    let bias = float_name.ends_with(".bias");
    let scale = format!("{}_scale", if bias { name } else { float_name });
    let values = f32_values(*source.get(float_name).ok_or("missing FP32 source tensor")?)?;
    let scales = f32_values(*params.get(scale.as_str()).ok_or("missing INT8 scales")?)?;
    if values.len() % scales.len() != 0 || scales.iter().any(|v| *v <= 0.0) {
        return Err("invalid per-channel quantization scales");
    }
    let stride = values.len() / scales.len();
    if stride == 0 || (bias && stride != 1) {
        return Err("invalid quantized tensor dimensions");
    }
    let mut payload = Vec::with_capacity(values.len() * if bias { 4 } else { 1 });
    for (channel, &scale) in values.chunks_exact(stride).zip(&scales) {
        for value in channel {
            if bias {
                let q = (f64::from(*value) / f64::from(scale)).round_ties_even() as i32;
                payload.extend_from_slice(&q.to_le_bytes());
            } else {
                let q = (*value / scale).round_ties_even().clamp(-127.0, 127.0) as i8;
                payload.push(q as u8);
            }
        }
    }
    let mut tensor = Vec::new();
    for field in fields(source[float_name])? {
        if field.number == 1 {
            tensor.extend_from_slice(field.encoded);
        }
    }
    tensor.extend_from_slice(&[16, if bias { 6 } else { 3 }]);
    put(&mut tensor, 8, name.as_bytes());
    put(&mut tensor, 9, &payload);
    Ok(tensor)
}

pub(super) fn restore(template: &[u8], names: &str, weights: &Initializers<'_>) -> RecipeResult<Vec<u8>> {
    let graph = get(template, 7)?;
    let params = initializers(graph)?;
    let mut rebuilt = graph.to_vec();
    for name in names.lines() {
        if let Some(tensor) = weights.get(name) {
            put(&mut rebuilt, 5, tensor);
        } else {
            put(&mut rebuilt, 5, &quantized(name, weights, &params)?);
        }
    }
    let mut model = Vec::with_capacity(rebuilt.len() + template.len() - graph.len());
    for field in fields(template)? {
        if field.number == 7 {
            put(&mut model, 7, &rebuilt);
        } else {
            model.extend_from_slice(field.encoded);
        }
    }
    Ok(model)
}
