//! Data-only reader for community RVC FAISS IndexFlatL2 and IndexIVFFlat (64-bit LE).
//! Does not load executable model objects, FAISS, Python, or PyTorch.
use std::io::{self, Read, Seek, SeekFrom, Write};

const MAX_VECTOR_BYTES: u64 = 128 * 1024 * 1024;
const MAX_LISTS: u64 = 65_536;

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn bytes<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut v = [0; N];
    r.read_exact(&mut v)?;
    Ok(v)
}

fn u64le(r: &mut impl Read) -> io::Result<u64> {
    Ok(u64::from_le_bytes(bytes(r)?))
}

fn u32le(r: &mut impl Read) -> io::Result<u32> {
    Ok(u32::from_le_bytes(bytes(r)?))
}

fn skip(r: &mut impl Seek, size: u64, end: u64) -> io::Result<()> {
    let to = r
        .stream_position()?
        .checked_add(size)
        .filter(|n| *n <= end)
        .ok_or_else(|| bad("truncated FAISS payload"))?;
    r.seek(SeekFrom::Start(to))?;
    Ok(())
}

fn header(r: &mut impl Read) -> io::Result<(u64, u64)> {
    let dim = u64::from(u32le(r)?);
    let rows = u64le(r)?;
    let _legacy_fields = bytes::<16>(r)?;
    let trained = bytes::<1>(r)?[0];
    let metric = u32le(r)?;
    if !matches!(dim, 256 | 768) || trained != 1 || metric != 1 {
        return Err(bad(
            "expected a trained L2 RVC index with 256 or 768 features",
        ));
    }
    Ok((dim, rows))
}

/// Writes float vectors in original ID order (same as FAISS reconstruct_n).
/// The caller must write into staging and publish only after success.
pub(super) fn convert(r: &mut (impl Read + Seek), out: &mut impl Write) -> io::Result<(u64, u64)> {
    let end = r.seek(SeekFrom::End(0))?;
    r.seek(SeekFrom::Start(0))?;
    let tag = bytes::<4>(r)?;
    if !matches!(&tag, b"IxF2" | b"IwFl") {
        return Err(bad(
            "unsupported FAISS index; use IndexFlatL2/IndexIVFFlat or an existing NPY",
        ));
    }
    let (dim, rows) = header(r)?;
    let width = dim * 4;
    if rows == 0 || rows > MAX_VECTOR_BYTES / width {
        return Err(bad(
            "empty index or more than 128 MiB of RVC feature vectors",
        ));
    }
    let offsets = if &tag == b"IxF2" {
        if u64le(r)? != rows * dim {
            return Err(bad("incorrect flat index vector count"));
        }
        let origin = r.stream_position()?;
        skip(r, rows * width, end)?;
        (0..rows).map(|i| origin + i * width).collect::<Vec<_>>()
    } else {
        let lists = u64le(r)?;
        let nprobe = u64le(r)?;
        if !(1..=MAX_LISTS).contains(&lists)
            || nprobe == 0
            || nprobe > lists
            || bytes::<4>(r)? != *b"IxF2"
            || header(r)? != (dim, lists)
            || u64le(r)? != dim * lists
        {
            return Err(bad("unsupported FAISS IVF layout or quantizer"));
        }
        skip(r, lists * width, end)?;
        let map = bytes::<1>(r)?[0];
        let array = u64le(r)?;
        if map > 2 || (array != 0 && (map != 1 || array != rows)) {
            return Err(bad("invalid IVF direct map"));
        }
        skip(r, array * 8, end)?;
        if map == 2 {
            let pairs = u64le(r)?;
            if pairs != rows {
                return Err(bad("invalid IVF hash direct map"));
            }
            skip(r, pairs * 16, end)?;
        }
        if bytes::<4>(r)? != *b"ilar" || u64le(r)? != lists || u64le(r)? != width {
            return Err(bad("expected FAISS in-file flat inverted lists"));
        }
        let kind = bytes::<4>(r)?;
        let n = u64le(r)?;
        let mut sizes = vec![0u64; lists as usize];
        match &kind {
            b"full" if n == lists => {
                for count in &mut sizes {
                    *count = u64le(r)?;
                }
            }
            b"sprs" if n % 2 == 0 && n <= lists * 2 => {
                for _ in 0..n / 2 {
                    let idx = u64le(r)?;
                    let count = u64le(r)?;
                    if idx >= lists || count == 0 || sizes[idx as usize] != 0 {
                        return Err(bad("invalid sparse IVF list table"));
                    }
                    sizes[idx as usize] = count;
                }
            }
            _ => return Err(bad("unsupported IVF list table")),
        }
        if sizes.iter().any(|&n| n > rows) || sizes.iter().sum::<u64>() != rows {
            return Err(bad("incorrect IVF indexed vector count"));
        }
        let mut offsets = vec![0; rows as usize];
        for n in sizes {
            let start = r.stream_position()?;
            skip(r, width * n, end)?;
            for row in 0..n {
                let id = u64le(r)?;
                if id >= rows || offsets[id as usize] != 0 {
                    return Err(bad("RVC IVF index must have unique contiguous IDs"));
                }
                offsets[id as usize] = start + row * width;
            }
        }
        offsets
    };
    if r.stream_position()? != end {
        return Err(bad("unexpected data after FAISS index"));
    }

    let header = format!("{{'descr': '<f4', 'fortran_order': False, 'shape': ({rows}, {dim}), }}");
    let pad = (64 - ((10 + header.len() + 1) % 64)) % 64;
    out.write_all(b"\x93NUMPY\x01\x00")?;
    out.write_all(&((header.len() + pad + 1) as u16).to_le_bytes())?;
    out.write_all(header.as_bytes())?;
    out.write_all(&[b' '; 64][..pad])?;
    out.write_all(b"\n")?;
    let mut row = vec![0; width as usize];
    for pos in offsets {
        if r.stream_position()? != pos {
            r.seek(SeekFrom::Start(pos))?;
        }
        r.read_exact(&mut row)?;
        if row
            .chunks_exact(4)
            .any(|x| (x[2] & 0x80) != 0 && (x[3] & 0x7f) == 0x7f)
        {
            return Err(bad("non-finite value in RVC index"));
        }
        out.write_all(&row)?;
    }
    Ok((rows, dim))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn flat() -> Vec<u8> {
        let mut data = b"IxF2".to_vec();
        data.extend(256u32.to_le_bytes());
        data.extend(2u64.to_le_bytes());
        data.extend([0; 16]);
        data.push(1);
        data.extend(1u32.to_le_bytes());
        data.extend(512u64.to_le_bytes());
        for i in 0..512 {
            data.extend((i as f32).to_le_bytes());
        }
        data
    }

    #[test]
    fn flat_is_lossless_and_rejects_corrupt_inputs() {
        let data = flat();
        let mut out = Vec::new();
        assert_eq!(
            convert(&mut Cursor::new(&data), &mut out).unwrap(),
            (2, 256)
        );
        let data_start = 10 + usize::from(u16::from_le_bytes(out[8..10].try_into().unwrap()));
        assert_eq!(data_start % 64, 0);
        assert_eq!(&out[data_start..], &data[45..]);
        assert!(convert(&mut Cursor::new(&data[..data.len() - 1]), &mut Vec::new()).is_err());
        let mut bad = data.clone();
        bad[45..49].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(convert(&mut Cursor::new(bad), &mut Vec::new()).is_err());
    }
}
