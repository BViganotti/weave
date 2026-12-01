//! Canonical, versioned binary encoding for values.
//!
//! The encoding is deterministic and self-delimiting. It is used for cache keys,
//! cached payloads and trace hashes. Decoding enforces the same limits as value
//! validation and never allocates more than a bounded request can justify.

use crate::error::{invalid, limit, Error, ErrorKind, Result};
use crate::limits::{
    MAX_BLOB_LEN, MAX_ENCODED_VALUE, MAX_LIST_LEN, MAX_STRING_LEN, MAX_VALUE_BYTES, MAX_VALUE_DEPTH,
};
use crate::value::Value;

const TAG_INT: u8 = 0;
const TAG_FLOAT: u8 = 1;
const TAG_BOOL: u8 = 2;
const TAG_STR: u8 = 3;
const TAG_BLOB: u8 = 4;
const TAG_LIST: u8 = 5;

/// Encode a value into a new byte vector.
pub fn encode_value(value: &Value) -> Result<Vec<u8>> {
    value.validate()?;
    let mut out = Vec::with_capacity(32);
    encode_inner(value, &mut out, 0)?;
    if out.len() > MAX_ENCODED_VALUE {
        return Err(limit("encoded value", MAX_ENCODED_VALUE));
    }
    Ok(out)
}

/// Encode into an existing buffer, appending bytes.
pub fn encode_into(value: &Value, out: &mut Vec<u8>) -> Result<()> {
    value.validate()?;
    encode_inner(value, out, 0)?;
    if out.len() > MAX_ENCODED_VALUE {
        return Err(limit("encoded value", MAX_ENCODED_VALUE));
    }
    Ok(())
}

fn reserve(out: &mut Vec<u8>, extra: usize) -> Result<()> {
    let total = out
        .len()
        .checked_add(extra)
        .ok_or_else(|| limit("encoded value", MAX_ENCODED_VALUE))?;
    if total > MAX_ENCODED_VALUE {
        return Err(limit("encoded value", MAX_ENCODED_VALUE));
    }
    out.reserve(extra);
    Ok(())
}

fn encode_inner(value: &Value, out: &mut Vec<u8>, depth: usize) -> Result<()> {
    if depth > MAX_VALUE_DEPTH {
        return Err(limit("value nesting", MAX_VALUE_DEPTH));
    }
    match value {
        Value::Int(v) => {
            reserve(out, 9)?;
            out.push(TAG_INT);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::Float(v) => {
            if !v.is_finite() {
                return Err(invalid("float values must be finite"));
            }
            reserve(out, 9)?;
            out.push(TAG_FLOAT);
            out.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        Value::Bool(v) => {
            reserve(out, 2)?;
            out.push(TAG_BOOL);
            out.push(u8::from(*v));
        }
        Value::Str(v) => {
            if v.len() > MAX_STRING_LEN {
                return Err(limit("string bytes", MAX_STRING_LEN));
            }
            let len = u32::try_from(v.len()).map_err(|_| limit("string bytes", MAX_STRING_LEN))?;
            reserve(out, 5 + v.len())?;
            out.push(TAG_STR);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(v.as_bytes());
        }
        Value::Blob(v) => {
            if v.len() > MAX_BLOB_LEN {
                return Err(limit("blob bytes", MAX_BLOB_LEN));
            }
            let len = u32::try_from(v.len()).map_err(|_| limit("blob bytes", MAX_BLOB_LEN))?;
            reserve(out, 5 + v.len())?;
            out.push(TAG_BLOB);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(v);
        }
        Value::List(items) => {
            if items.len() > MAX_LIST_LEN {
                return Err(limit("list items", MAX_LIST_LEN));
            }
            let count =
                u32::try_from(items.len()).map_err(|_| limit("list items", MAX_LIST_LEN))?;
            reserve(out, 5)?;
            out.push(TAG_LIST);
            out.extend_from_slice(&count.to_le_bytes());
            for item in items {
                encode_inner(item, out, depth + 1)?;
            }
        }
    }
    Ok(())
}

/// Decode one complete value. Trailing bytes are rejected.
pub fn decode_value(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_ENCODED_VALUE {
        return Err(limit("encoded value", MAX_ENCODED_VALUE));
    }
    let mut cursor = Cursor { bytes, pos: 0 };
    let mut budget = MAX_VALUE_BYTES;
    let value = decode_inner(&mut cursor, 0, &mut budget)?;
    if cursor.pos != bytes.len() {
        return Err(invalid("trailing bytes after value"));
    }
    Ok(value)
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn read_u8(&mut self) -> Result<u8> {
        let byte = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| invalid("truncated value encoding"))?;
        self.pos += 1;
        Ok(byte)
    }

    fn read_u32(&mut self) -> Result<u32> {
        let end = self
            .pos
            .checked_add(4)
            .ok_or_else(|| invalid("value encoding offset overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| invalid("truncated value encoding"))?;
        let mut raw = [0u8; 4];
        raw.copy_from_slice(slice);
        self.pos = end;
        Ok(u32::from_le_bytes(raw))
    }

    fn read_i64(&mut self) -> Result<i64> {
        let end = self
            .pos
            .checked_add(8)
            .ok_or_else(|| invalid("value encoding offset overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| invalid("truncated value encoding"))?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(slice);
        self.pos = end;
        Ok(i64::from_le_bytes(raw))
    }

    fn read_bytes(&mut self, len: usize) -> Result<&[u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| invalid("value encoding offset overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| invalid("truncated value encoding"))?;
        self.pos = end;
        Ok(slice)
    }
}

fn budget_take(budget: &mut usize, amount: usize) -> Result<()> {
    if *budget < amount {
        return Err(limit("value bytes", MAX_VALUE_BYTES));
    }
    *budget -= amount;
    Ok(())
}

fn decode_inner(cursor: &mut Cursor<'_>, depth: usize, budget: &mut usize) -> Result<Value> {
    if depth > MAX_VALUE_DEPTH {
        return Err(limit("value nesting", MAX_VALUE_DEPTH));
    }
    let tag = cursor.read_u8()?;
    match tag {
        TAG_INT => Ok(Value::Int(cursor.read_i64()?)),
        TAG_FLOAT => {
            let bits = cursor.read_i64()? as u64;
            let value = f64::from_bits(bits);
            if !value.is_finite() {
                return Err(invalid("float values must be finite"));
            }
            Ok(Value::Float(value))
        }
        TAG_BOOL => match cursor.read_u8()? {
            0 => Ok(Value::Bool(false)),
            1 => Ok(Value::Bool(true)),
            _ => Err(invalid("invalid boolean encoding")),
        },
        TAG_STR => {
            let len = cursor.read_u32()? as usize;
            if len > MAX_STRING_LEN {
                return Err(limit("string bytes", MAX_STRING_LEN));
            }
            budget_take(budget, len)?;
            let bytes = cursor.read_bytes(len)?;
            let text = std::str::from_utf8(bytes)
                .map_err(|_| invalid("string payload is not valid UTF-8"))?;
            Ok(Value::Str(text.to_string()))
        }
        TAG_BLOB => {
            let len = cursor.read_u32()? as usize;
            if len > MAX_BLOB_LEN {
                return Err(limit("blob bytes", MAX_BLOB_LEN));
            }
            budget_take(budget, len)?;
            Ok(Value::Blob(cursor.read_bytes(len)?.to_vec()))
        }
        TAG_LIST => {
            let count = cursor.read_u32()? as usize;
            if count > MAX_LIST_LEN {
                return Err(limit("list items", MAX_LIST_LEN));
            }
            if count > cursor.remaining() {
                return Err(invalid("truncated list encoding"));
            }
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(decode_inner(cursor, depth + 1, budget)?);
            }
            Ok(Value::List(items))
        }
        other => Err(Error::new(
            ErrorKind::InvalidValue,
            format!("unknown value tag {other}"),
        )),
    }
}

/// Stable FNV-1a hash used for non-cryptographic UI hints.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(value: Value) {
        let bytes = encode_value(&value).unwrap();
        let decoded = decode_value(&bytes).unwrap();
        assert_eq!(decoded, value);
    }

    #[test]
    fn roundtrips_all_types() {
        roundtrip(Value::Int(i64::MIN));
        roundtrip(Value::Int(i64::MAX));
        roundtrip(Value::Float(-0.0));
        roundtrip(Value::Float(1.25));
        roundtrip(Value::Bool(true));
        roundtrip(Value::Str("héllo\nworld".into()));
        roundtrip(Value::Blob(vec![0, 1, 2, 255]));
        roundtrip(Value::List(vec![
            Value::Int(1),
            Value::List(vec![Value::Bool(false), Value::Str("x".into())]),
        ]));
    }

    #[test]
    fn encoding_is_canonical() {
        let value = Value::List(vec![Value::Int(1), Value::Str("a".into())]);
        assert_eq!(encode_value(&value).unwrap(), encode_value(&value).unwrap());
    }

    #[test]
    fn roundtrips_max_nesting_but_not_more() {
        let mut value = Value::Int(1);
        for _ in 0..MAX_VALUE_DEPTH {
            value = Value::List(vec![value]);
        }
        // depth counting starts at zero, so this is within the limit.
        let bytes = encode_value(&value).unwrap();
        assert!(decode_value(&bytes).is_ok());
        let too_deep = Value::List(vec![value]);
        assert!(encode_value(&too_deep).is_err());
    }

    #[test]
    fn rejects_truncated() {
        let bytes = encode_value(&Value::Str("hello".into())).unwrap();
        for cut in 0..bytes.len() {
            assert!(decode_value(&bytes[..cut]).is_err(), "cut {cut}");
        }
    }

    #[test]
    fn rejects_trailing_bytes() {
        let mut bytes = encode_value(&Value::Int(1)).unwrap();
        bytes.push(0);
        assert!(decode_value(&bytes).is_err());
    }

    #[test]
    fn rejects_unknown_tag() {
        assert!(decode_value(&[99]).is_err());
        assert!(decode_value(&[]).is_err());
    }

    #[test]
    fn rejects_non_finite_float_payload() {
        let mut bytes = vec![TAG_FLOAT];
        bytes.extend_from_slice(&f64::NAN.to_bits().to_le_bytes());
        assert!(decode_value(&bytes).is_err());
    }

    #[test]
    fn rejects_oversized_length_before_allocating() {
        let mut bytes = vec![TAG_STR];
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_value(&bytes).is_err());
    }

    #[test]
    fn rejects_invalid_utf8() {
        let mut bytes = vec![TAG_STR];
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&[0xff, 0xfe]);
        assert!(decode_value(&bytes).is_err());
    }

    #[test]
    fn display_hash_is_stable() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
