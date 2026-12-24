//! Restricted data reader for modern ZIP-based PyTorch state dictionaries.
//! This is not a general unpickler: no opcode can execute external code or instantiate a class.
use std::{
    collections::BTreeMap,
    io::{self, Cursor, Read},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    F16,
    BF16,
    F32,
    // Recognized as metadata for scalar BatchNorm counters only; not read as floats.
    I64Counter,
}

#[derive(Clone, Debug)]
pub(super) struct Storage {
    pub kind: Kind,
    pub key: String,
    pub len: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Tensor {
    pub storage: Storage,
    pub offset: usize,
    pub shape: Vec<usize>,
    pub stride: Vec<usize>,
}

#[derive(Debug)]
enum Value {
    None,
    Mark,
    Int(i64),
    Float(f64),
    Text(String),
    Seq(Vec<usize>),
    Map(BTreeMap<String, usize>),
    Global(String, String),
    Storage(Storage),
    Tensor(Tensor),
}

pub(super) struct State {
    arena: Vec<Value>,
    root: usize,
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl State {
    pub fn integer(&self, name: &str) -> Option<i64> {
        match self.get(self.root, name)? {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }
    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(self.root, name)? {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn has(&self, name: &str) -> bool {
        self.get(self.root, name).is_some()
    }
    pub fn speaker_labels(&self) -> Option<usize> {
        match self.get(self.root, "speakers")? {
            Value::Seq(s) => Some(s.len()),
            _ => None,
        }
    }
    pub fn config_json(&self) -> io::Result<serde_json::Value> {
        fn go(
            arena: &[Value],
            v: &Value,
            depth: u8,
            left: &mut usize,
        ) -> io::Result<serde_json::Value> {
            use serde_json::Value as J;
            if depth > 4 || *left == 0 {
                return Err(invalid("RVC config size or nesting exceeds limit"));
            }
            *left -= 1;
            match v {
                Value::Int(i) => Ok((*i).into()),
                Value::Float(f) if f.is_finite() => Ok((*f).into()),
                Value::Text(s) if s.len() <= 128 => Ok(s.clone().into()),
                Value::Seq(s) if s.len() <= 24 => Ok(J::Array(
                    s.iter()
                        .map(|&i| go(arena, &arena[i], depth + 1, left))
                        .collect::<io::Result<_>>()?,
                )),
                _ => Err(invalid("unsupported RVC config value")),
            }
        }
        let mut budget = 256;
        go(
            &self.arena,
            self.get(self.root, "config")
                .ok_or_else(|| invalid("missing RVC config"))?,
            0,
            &mut budget,
        )
    }
    pub fn weights(&self) -> io::Result<BTreeMap<&str, &Tensor>> {
        let Some(Value::Map(m)) = self.get(self.root, "weight") else {
            return Err(invalid(
                "expected an exported RVC weight dictionary, not a trainer checkpoint",
            ));
        };
        self.tensor_map(m)
    }
    pub fn state_dict(&self) -> io::Result<BTreeMap<&str, &Tensor>> {
        let Value::Map(m) = &self.arena[self.root] else {
            return Err(invalid("expected a plain state_dict"));
        };
        self.tensor_map(m)
    }
    fn tensor_map<'a>(
        &'a self,
        m: &'a BTreeMap<String, usize>,
    ) -> io::Result<BTreeMap<&'a str, &'a Tensor>> {
        m.iter()
            .map(|(k, &i)| match &self.arena[i] {
                Value::Tensor(t) => Ok((k.as_str(), t)),
                _ => Err(invalid("state dictionary entry is not a tensor")),
            })
            .collect()
    }
    fn get(&self, id: usize, k: &str) -> Option<&Value> {
        match &self.arena[id] {
            Value::Map(m) => m.get(k).map(|&i| &self.arena[i]),
            _ => None,
        }
    }
}

struct Parser<'a> {
    r: Cursor<&'a [u8]>,
    a: Vec<Value>,
    stack: Vec<usize>,
    memo: BTreeMap<u32, usize>,
}

impl<'a> Parser<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let p = self.r.position() as usize;
        let end = p
            .checked_add(n)
            .ok_or_else(|| invalid("invalid pickle offset"))?;
        let v = self
            .r
            .get_ref()
            .get(p..end)
            .ok_or_else(|| invalid("truncated pickle"))?;
        self.r.set_position(end as u64);
        Ok(v)
    }
    fn number<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut n = [0; N];
        self.r.read_exact(&mut n)?;
        Ok(n)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.number::<1>()?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.number()?))
    }
    fn line(&mut self) -> io::Result<String> {
        let p = self.r.position() as usize;
        let max = self.r.get_ref().len().min(p + 129);
        let n = self.r.get_ref()[p..max]
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(|| invalid("invalid pickle global name"))?;
        let v = self.text(n)?;
        self.u8()?;
        Ok(v)
    }
    fn text(&mut self, n: usize) -> io::Result<String> {
        if n > 4096 {
            return Err(invalid("pickle string exceeds limit"));
        }
        std::str::from_utf8(self.take(n)?)
            .map(str::to_owned)
            .map_err(|_| invalid("invalid pickle utf8"))
    }
    fn push(&mut self, v: Value) {
        self.stack.push(self.a.len());
        self.a.push(v);
    }
    fn pop(&mut self) -> io::Result<usize> {
        self.stack
            .pop()
            .ok_or_else(|| invalid("pickle stack underflow"))
    }
    fn top(&self) -> io::Result<usize> {
        self.stack
            .last()
            .copied()
            .ok_or_else(|| invalid("pickle stack underflow"))
    }
    fn marked(&mut self) -> io::Result<Vec<usize>> {
        let p = self
            .stack
            .iter()
            .rposition(|&i| matches!(self.a[i], Value::Mark))
            .ok_or_else(|| invalid("pickle mark missing"))?;
        let tail = self.stack.split_off(p + 1);
        self.stack.pop();
        Ok(tail)
    }
    fn str_at(&self, i: usize) -> io::Result<&str> {
        match &self.a[i] {
            Value::Text(s) => Ok(s),
            _ => Err(invalid("invalid pickle text value")),
        }
    }
    fn seq_at(&self, i: usize) -> io::Result<&[usize]> {
        match &self.a[i] {
            Value::Seq(s) => Ok(s),
            _ => Err(invalid("invalid pickle tuple")),
        }
    }
    fn size_at(&self, i: usize) -> io::Result<usize> {
        match self.a[i] {
            Value::Int(v) => usize::try_from(v).map_err(|_| invalid("invalid tensor size")),
            _ => Err(invalid("invalid integer value")),
        }
    }
    fn global(&mut self, m: String, n: String) -> io::Result<()> {
        if !matches!(
            (m.as_str(), n.as_str()),
            ("collections", "OrderedDict")
                | (
                    "torch._utils",
                    "_rebuild_tensor_v2" | "_rebuild_tensor" | "_rebuild_parameter"
                )
                | (
                    "torch",
                    "FloatStorage" | "HalfStorage" | "BFloat16Storage" | "LongStorage"
                )
        ) {
            return Err(invalid(
                "unsupported pickle global; custom serialized code is not accepted",
            ));
        }
        self.push(Value::Global(m, n));
        Ok(())
    }
    fn add_map(&mut self, target: usize, kv: &[usize]) -> io::Result<()> {
        if kv.len() % 2 != 0 {
            return Err(invalid("invalid pickle map"));
        }
        for p in kv.chunks_exact(2) {
            let key = self.str_at(p[0])?.to_owned();
            let Value::Map(m) = &mut self.a[target] else {
                return Err(invalid("invalid pickle map target"));
            };
            if m.insert(key, p[1]).is_some() {
                return Err(invalid("duplicate pickle map key"));
            }
        }
        Ok(())
    }
    fn set_memo(&mut self, k: u32) -> io::Result<()> {
        if self.memo.insert(k, self.top()?).is_some() {
            return Err(invalid("reused pickle memo id"));
        }
        Ok(())
    }
    fn get_memo(&mut self, k: u32) -> io::Result<()> {
        self.stack.push(
            *self
                .memo
                .get(&k)
                .ok_or_else(|| invalid("invalid pickle memo reference"))?,
        );
        Ok(())
    }
    fn persistent(&self, p: usize) -> io::Result<Storage> {
        let [tag, kind, key, location, len] = self.seq_at(p)? else {
            return Err(invalid("invalid storage reference"));
        };
        if self.str_at(*tag)? != "storage" {
            return Err(invalid("unsupported storage tag"));
        }
        let location = self.str_at(*location)?;
        if location != "cpu"
            && !location
                .strip_prefix("cuda:")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|x| x.is_ascii_digit()))
        {
            return Err(invalid("unsupported storage device"));
        }
        let Value::Global(module, t) = &self.a[*kind] else {
            return Err(invalid("invalid storage type"));
        };
        if module != "torch" {
            return Err(invalid("invalid storage type"));
        }
        let kind = match t.as_str() {
            "FloatStorage" => Kind::F32,
            "HalfStorage" => Kind::F16,
            "BFloat16Storage" => Kind::BF16,
            "LongStorage" => Kind::I64Counter,
            _ => return Err(invalid("unsupported storage dtype")),
        };
        let key = self.str_at(*key)?;
        let len = self.size_at(*len)?;
        if key.is_empty()
            || key.len() > 12
            || !key.bytes().all(|x| x.is_ascii_digit())
            || len == 0
            || len > 16_777_216
        {
            return Err(invalid("invalid storage key or size"));
        }
        Ok(Storage {
            kind,
            key: key.to_owned(),
            len,
        })
    }
    fn reduce(&self, g: usize, args: usize) -> io::Result<Value> {
        let Value::Global(m, n) = &self.a[g] else {
            return Err(invalid("invalid pickle callable"));
        };
        let s = self.seq_at(args)?;
        match (m.as_str(), n.as_str(), s) {
            ("collections", "OrderedDict", []) => Ok(Value::Map(BTreeMap::new())),
            ("torch._utils", "_rebuild_parameter", [t, _, _]) => match &self.a[*t] {
                Value::Tensor(t) => Ok(Value::Tensor(t.clone())),
                _ => Err(invalid("invalid tensor parameter")),
            },
            (
                "torch._utils",
                "_rebuild_tensor" | "_rebuild_tensor_v2",
                [store, offset, shape, stride, ..],
            ) => {
                let Value::Storage(storage) = &self.a[*store] else {
                    return Err(invalid("invalid tensor storage"));
                };
                let shape = self
                    .seq_at(*shape)?
                    .iter()
                    .map(|&i| self.size_at(i))
                    .collect::<io::Result<Vec<_>>>()?;
                let stride = self
                    .seq_at(*stride)?
                    .iter()
                    .map(|&i| self.size_at(i))
                    .collect::<io::Result<Vec<_>>>()?;
                if (shape.is_empty() && storage.kind != Kind::I64Counter)
                    || (storage.kind == Kind::I64Counter && (!shape.is_empty() || storage.len != 1))
                    || shape.len() > 6
                    || shape.len() != stride.len()
                    || shape.contains(&0)
                {
                    return Err(invalid("invalid tensor rank or shape"));
                }
                let offset = self.size_at(*offset)?;
                let end = shape.iter().zip(&stride).try_fold(offset, |a, (&d, &s)| {
                    (d - 1).checked_mul(s).and_then(|i| a.checked_add(i))
                });
                let count = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d));
                if !end.is_some_and(|e| e < storage.len) || !count.is_some_and(|n| n <= 16_777_216)
                {
                    return Err(invalid("tensor would exceed its storage"));
                }
                Ok(Value::Tensor(Tensor {
                    storage: storage.clone(),
                    offset,
                    shape,
                    stride,
                }))
            }
            _ => Err(invalid("unsupported pickle reduction")),
        }
    }
}

pub(super) fn parse(data: &[u8]) -> io::Result<State> {
    if data.len() > 1024 * 1024 {
        return Err(invalid("pickle metadata exceeds 1 MiB"));
    }
    let mut p = Parser {
        r: Cursor::new(data),
        a: Vec::new(),
        stack: Vec::new(),
        memo: BTreeMap::new(),
    };
    if p.u8()? != 0x80 || !matches!(p.u8()?, 2..=5) {
        return Err(invalid(
            "expected modern binary PyTorch pickle protocol 2–5",
        ));
    }
    while p.a.len() < 65536 && p.stack.len() < 8192 && p.memo.len() < 65536 {
        let op = p.u8()?;
        match op {
            0x95 => {
                let n = u64::from_le_bytes(p.number()?);
                if n > data.len() as u64 - p.r.position() {
                    return Err(invalid("truncated pickle frame"));
                }
            }
            b'.' => {
                let root = p.pop()?;
                if !p.stack.is_empty()
                    || p.r.position() != data.len() as u64
                    || !matches!(p.a[root], Value::Map(_))
                {
                    return Err(invalid("invalid pickle root or trailing bytes"));
                }
                return Ok(State { arena: p.a, root });
            }
            b'(' => p.push(Value::Mark),
            b'N' => p.push(Value::None),
            b'}' => p.push(Value::Map(BTreeMap::new())),
            b']' | b')' => p.push(Value::Seq(Vec::new())),
            0x88 | 0x89 => p.push(Value::Int(i64::from(op == 0x88))),
            b'K' => {
                let v = p.u8()?;
                p.push(Value::Int(i64::from(v)));
            }
            b'M' => {
                let v = u16::from_le_bytes(p.number()?);
                p.push(Value::Int(i64::from(v)));
            }
            b'J' => {
                let v = i32::from_le_bytes(p.number()?);
                p.push(Value::Int(i64::from(v)));
            }
            b'G' => {
                let v = f64::from_be_bytes(p.number()?);
                p.push(Value::Float(v));
            }
            0x8a => {
                let n = usize::from(p.u8()?);
                if n > 8 {
                    return Err(invalid("pickle integer is too large"));
                }
                let v = p.take(n)?;
                let mut b = [if v.last().is_some_and(|x| x & 128 != 0) {
                    255
                } else {
                    0
                }; 8];
                b[..n].copy_from_slice(v);
                p.push(Value::Int(i64::from_le_bytes(b)));
            }
            b'X' | 0x8c | 0x8d => {
                let n = match op {
                    b'X' => p.u32()? as usize,
                    0x8c => usize::from(p.u8()?),
                    _ => usize::try_from(u64::from_le_bytes(p.number()?))
                        .map_err(|_| invalid("pickle string exceeds limit"))?,
                };
                let s = p.text(n)?;
                p.push(Value::Text(s));
            }
            b'c' => {
                let m = p.line()?;
                let n = p.line()?;
                p.global(m, n)?;
            }
            0x93 => {
                let n = p.pop()?;
                let m = p.pop()?;
                p.global(p.str_at(m)?.to_owned(), p.str_at(n)?.to_owned())?;
            }
            b'q' => {
                let k = u32::from(p.u8()?);
                p.set_memo(k)?;
            }
            b'r' => {
                let k = p.u32()?;
                p.set_memo(k)?;
            }
            0x94 => p.set_memo(p.memo.len() as u32)?,
            b'h' => {
                let k = u32::from(p.u8()?);
                p.get_memo(k)?;
            }
            b'j' => {
                let k = p.u32()?;
                p.get_memo(k)?;
            }
            b't' | b'l' => {
                let seq = p.marked()?;
                p.push(Value::Seq(seq));
            }
            0x85..=0x87 => {
                let n = usize::from(op - 0x84);
                if p.stack.len() < n {
                    return Err(invalid("invalid pickle tuple"));
                }
                let seq = p.stack.split_off(p.stack.len() - n);
                p.push(Value::Seq(seq));
            }
            b'e' | b'a' => {
                let seq = if op == b'e' {
                    p.marked()?
                } else {
                    vec![p.pop()?]
                };
                let t = p.top()?;
                let Value::Seq(v) = &mut p.a[t] else {
                    return Err(invalid("invalid pickle list"));
                };
                if v.len() + seq.len() > 8192 {
                    return Err(invalid("pickle list exceeds limit"));
                }
                v.extend(seq);
            }
            b'u' | b's' | b'd' => {
                let seq = if op == b's' {
                    let value = p.pop()?;
                    vec![p.pop()?, value]
                } else {
                    p.marked()?
                };
                if op == b'd' {
                    p.push(Value::Map(BTreeMap::new()));
                }
                p.add_map(p.top()?, &seq)?;
            }
            b'Q' => {
                let i = p.pop()?;
                let v = p.persistent(i)?;
                p.push(Value::Storage(v));
            }
            b'R' => {
                let args = p.pop()?;
                let g = p.pop()?;
                let v = p.reduce(g, args)?;
                p.push(v);
            }
            b'b' => {
                let i = p.pop()?;
                let t = p.top()?;
                if !matches!((&p.a[t], &p.a[i]), (Value::Map(_), Value::Map(_))) {
                    return Err(invalid("unsupported pickle state"));
                }
            }
            _ => return Err(invalid("unsupported pickle opcode")),
        }
    }
    Err(invalid("pickle object limits exceeded"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_limits_expansion_through_shared_references() {
        let mut fields = BTreeMap::new();
        fields.insert("config".into(), 3);
        let state = State {
            arena: vec![
                Value::Map(fields),
                Value::Int(1),
                Value::Seq(vec![1; 24]),
                Value::Seq(vec![2; 24]),
            ],
            root: 0,
        };
        assert!(state.config_json().is_err());
    }

    #[test]
    fn parses_safe_values_and_refuses_unsafe_globals_or_reductions() {
        let p = parse(
            b"\x80\x02}(X\x07\x00\x00\x00versionX\x02\x00\x00\x00v2X\x02\x00\x00\x00f0K\x01u.",
        )
        .unwrap();
        assert_eq!(p.text("version"), Some("v2"));
        assert_eq!(p.integer("f0"), Some(1));
        assert!(parse(b"\x80\x02cos\nsystem\n)R.").is_err());
        assert!(parse(b"\x80\x02}.)R.").is_err());
    }
}
