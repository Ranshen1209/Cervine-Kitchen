//! Borrowed protobuf fields. Unknown fields are consumed by wire type.
use super::{invalid, CkResult};

#[derive(Clone, Copy)]
pub(super) enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Other,
}

impl<'a> Value<'a> {
    pub fn number(self) -> CkResult<u64> {
        match self {
            Self::Number(n) => Ok(n),
            _ => Err(invalid("expected varint")),
        }
    }
    pub fn uint32(self) -> CkResult<u32> {
        self.number()?
            .try_into()
            .map_err(|_| invalid("uint32 overflow"))
    }
    pub fn bytes(self) -> CkResult<&'a [u8]> {
        match self {
            Self::Bytes(b) => Ok(b),
            _ => Err(invalid("expected length-delimited field")),
        }
    }
    pub fn string(self) -> CkResult<String> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|_| invalid("invalid UTF-8"))
    }
}

fn take<'a>(input: &mut &'a [u8], len: usize) -> CkResult<&'a [u8]> {
    let (head, tail) = input
        .split_at_checked(len)
        .ok_or_else(|| invalid("truncated protobuf field"))?;
    *input = tail;
    Ok(head)
}

fn varint(input: &mut &[u8]) -> CkResult<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = take(input, 1)?[0];
        if shift == 63 && byte > 1 {
            return Err(invalid("varint overflow"));
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    Err(invalid("unterminated varint"))
}

fn key(input: &mut &[u8]) -> CkResult<(u32, u8)> {
    let tag = varint(input)?;
    if !(8..=u32::MAX as u64).contains(&tag) {
        return Err(invalid("invalid protobuf tag"));
    }
    Ok(((tag >> 3) as u32, (tag & 7) as u8))
}

fn value<'a>(input: &mut &'a [u8], id: u32, ty: u8, depth: u8) -> CkResult<Value<'a>> {
    match ty {
        0 => return Ok(Value::Number(varint(input)?)),
        1 => {
            take(input, 8)?;
        }
        2 => {
            let len =
                usize::try_from(varint(input)?).map_err(|_| invalid("field length overflow"))?;
            return Ok(Value::Bytes(take(input, len)?));
        }
        3 if depth < 32 => loop {
            let (field, wire) = key(input)?;
            if wire == 4 {
                if field != id {
                    return Err(invalid("mismatched protobuf group"));
                }
                break;
            }
            value(input, field, wire, depth + 1)?;
        },
        5 => {
            take(input, 4)?;
        }
        _ => return Err(invalid("invalid wire type or excessive group depth")),
    }
    Ok(Value::Other)
}

pub(super) fn fields<'a>(
    mut input: &'a [u8],
    mut visit: impl FnMut(u32, Value<'a>) -> CkResult<()>,
) -> CkResult<()> {
    while !input.is_empty() {
        let (id, ty) = key(&mut input)?;
        visit(id, value(&mut input, id, ty, 0)?)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod encode {
    fn varint(mut n: u64, buf: &mut Vec<u8>) {
        while n >= 128 {
            buf.push(n as u8 | 128);
            n >>= 7;
        }
        buf.push(n as u8);
    }
    pub fn number(id: u32, n: u64) -> Vec<u8> {
        let mut buf = Vec::new();
        varint(u64::from(id) << 3, &mut buf);
        varint(n, &mut buf);
        buf
    }
    pub fn bytes(id: u32, data: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        varint((u64::from(id) << 3) | 2, &mut buf);
        varint(data.len() as u64, &mut buf);
        buf.extend_from_slice(data);
        buf
    }
}

#[cfg(test)]
#[test]
fn malformed_fields_and_unknown_wire_types() -> CkResult<()> {
    for bad in [
        &[0][..],
        &[8, 128],
        &[10, 4, 1],
        &[9, 0],
        &[13, 0],
        &[11, 20],
        &[12],
        &[14],
        &[8, 255, 255, 255, 255, 255, 255, 255, 255, 255, 2],
    ] {
        assert!(fields(bad, |_, _| Ok(())).is_err());
    }
    let mut buf = vec![11, 16, 7, 12, 9, 0, 0, 0, 0, 0, 0, 0, 0, 13, 0, 0, 0, 0];
    buf.extend(encode::number(18, u64::MAX));
    let mut result = 0;
    fields(&buf, |id, v| {
        if id == 18 {
            result = v.number()?;
        }
        Ok(())
    })?;
    assert_eq!(result, u64::MAX);
    Ok(())
}
