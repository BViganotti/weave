//! Typed values. Weave has a deliberately small value algebra: signed integers,
//! finite floats, booleans, UTF-8 strings, byte blobs and homogeneous-free
//! lists. There are no maps or user-defined types in v1.
//!
//! Floats compare by IEEE bit pattern so equality is deterministic and total
//! (including the sign of zero). Non-finite floats are rejected by
//! [`Value::validate`]; arithmetic never produces them.

use crate::error::{invalid, limit, Error, ErrorKind, Result};
use crate::limits::{MAX_BLOB_LEN, MAX_LIST_LEN, MAX_STRING_LEN, MAX_VALUE_BYTES, MAX_VALUE_DEPTH};
use std::fmt;

/// A typed Weave value.
#[derive(Clone, Debug)]
pub enum Value {
    /// Signed 64-bit integer.
    Int(i64),
    /// IEEE-754 double. Must be finite when validated.
    Float(f64),
    /// Boolean.
    Bool(bool),
    /// UTF-8 text.
    Str(String),
    /// Opaque bytes.
    Blob(Vec<u8>),
    /// Ordered list of values.
    List(Vec<Value>),
}

impl Value {
    /// Stable type name used by the API and the UI.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Bool(_) => "bool",
            Value::Str(_) => "string",
            Value::Blob(_) => "blob",
            Value::List(_) => "list",
        }
    }

    /// Truthiness used by booleans and query predicates.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Int(v) => *v != 0,
            Value::Float(v) => *v != 0.0,
            Value::Bool(v) => *v,
            Value::Str(v) => !v.is_empty(),
            Value::Blob(v) => !v.is_empty(),
            Value::List(v) => !v.is_empty(),
        }
    }

    /// Numeric view of a value, accepting only ints and floats.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Int(v) => Some(*v as f64),
            Value::Float(v) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    /// Integer view of a value.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// Approximate payload size in bytes, saturating.
    pub fn byte_size(&self) -> usize {
        match self {
            Value::Int(_) => 8,
            Value::Float(_) => 8,
            Value::Bool(_) => 1,
            Value::Str(v) => v.len(),
            Value::Blob(v) => v.len(),
            Value::List(items) => items.iter().map(Value::byte_size).sum(),
        }
    }

    /// Validate limits and invariants recursively.
    pub fn validate(&self) -> Result<()> {
        let mut budget = MAX_VALUE_BYTES;
        self.validate_inner(0, &mut budget)
    }

    fn validate_inner(&self, depth: usize, budget: &mut usize) -> Result<()> {
        if depth > MAX_VALUE_DEPTH {
            return Err(limit("value nesting", MAX_VALUE_DEPTH));
        }
        match self {
            Value::Int(_) | Value::Bool(_) => {}
            Value::Float(v) => {
                if !v.is_finite() {
                    return Err(invalid("float values must be finite"));
                }
            }
            Value::Str(v) => {
                if v.len() > MAX_STRING_LEN {
                    return Err(limit("string bytes", MAX_STRING_LEN));
                }
                if *budget < v.len() {
                    return Err(limit("value bytes", MAX_VALUE_BYTES));
                }
                *budget -= v.len();
            }
            Value::Blob(v) => {
                if v.len() > MAX_BLOB_LEN {
                    return Err(limit("blob bytes", MAX_BLOB_LEN));
                }
                if *budget < v.len() {
                    return Err(limit("value bytes", MAX_VALUE_BYTES));
                }
                *budget -= v.len();
            }
            Value::List(items) => {
                if items.len() > MAX_LIST_LEN {
                    return Err(limit("list items", MAX_LIST_LEN));
                }
                for item in items {
                    item.validate_inner(depth + 1, budget)?;
                }
            }
        }
        Ok(())
    }

    /// A short, safe rendering for logs and errors. Long strings are elided.
    pub fn preview(&self, max: usize) -> String {
        let rendered = self.render(max);
        rendered
    }

    fn render(&self, max: usize) -> String {
        match self {
            Value::Int(v) => v.to_string(),
            Value::Float(v) => {
                if v.fract() == 0.0 && v.abs() < 1e15 {
                    format!("{v:.1}")
                } else {
                    format!("{v}")
                }
            }
            Value::Bool(v) => v.to_string(),
            Value::Str(v) => {
                let truncated = if v.chars().count() > max {
                    let mut s: String = v.chars().take(max).collect();
                    s.push('…');
                    s
                } else {
                    v.clone()
                };
                format!("{:?}", truncated)
            }
            Value::Blob(v) => {
                let shown = v.len().min(max);
                let mut hex = String::with_capacity(shown * 2);
                for byte in &v[..shown] {
                    use std::fmt::Write;
                    let _ = write!(hex, "{byte:02x}");
                }
                if v.len() > shown {
                    hex.push('…');
                }
                format!("blob<{hex}>")
            }
            Value::List(items) => {
                let mut out = String::from("[");
                for (i, item) in items.iter().take(max).enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&item.render(max));
                }
                if items.len() > max {
                    out.push_str(", …");
                }
                out.push(']');
                out
            }
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Blob(a), Value::Blob(b)) => a == b,
            (Value::List(a), Value::List(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for Value {}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(32))
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Value::Int(value)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::Str(value.to_string())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::Str(value)
    }
}

impl From<Vec<Value>> for Value {
    fn from(value: Vec<Value>) -> Self {
        Value::List(value)
    }
}

/// Ensure a string label is non-empty, bounded and free of control characters.
pub fn validate_label(label: &str) -> Result<()> {
    if label.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "label must not be empty",
        ));
    }
    if label.len() > crate::limits::MAX_LABEL_LEN {
        return Err(limit("label bytes", crate::limits::MAX_LABEL_LEN));
    }
    if label.chars().any(char::is_control) {
        return Err(invalid("label must not contain control characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_and_truthiness() {
        assert!(Value::Int(1).truthy());
        assert!(!Value::Int(0).truthy());
        assert!(Value::Str(String::new()).type_name() == "string");
        assert!(Value::List(vec![Value::Bool(false)]).truthy());
        assert!(!Value::List(Vec::new()).truthy());
    }

    #[test]
    fn float_equality_is_bitwise() {
        assert_eq!(Value::Float(1.5), Value::Float(1.5));
        assert_ne!(Value::Float(0.0), Value::Float(-0.0));
        assert_eq!(Value::Float(f64::NAN), Value::Float(f64::NAN));
    }

    #[test]
    fn validation_rejects_non_finite() {
        assert!(Value::Float(f64::NAN).validate().is_err());
        assert!(Value::Float(f64::INFINITY).validate().is_err());
    }

    #[test]
    fn validation_rejects_deep_nesting() {
        let mut value = Value::Int(1);
        for _ in 0..(MAX_VALUE_DEPTH + 2) {
            value = Value::List(vec![value]);
        }
        assert!(value.validate().is_err());
    }

    #[test]
    fn validation_accepts_nested_within_limit() {
        let mut value = Value::Int(1);
        for _ in 0..(MAX_VALUE_DEPTH - 1) {
            value = Value::List(vec![value]);
        }
        assert!(value.validate().is_ok());
    }

    #[test]
    fn preview_elides_long_strings() {
        let value = Value::Str("abcdefghij".to_string());
        assert!(value.preview(3).contains('…'));
    }

    #[test]
    fn labels_are_checked() {
        assert!(validate_label("cell-A1").is_ok());
        assert!(validate_label("").is_err());
        assert!(validate_label("bad\nlabel").is_err());
        assert!(validate_label(&"x".repeat(crate::limits::MAX_LABEL_LEN + 1)).is_err());
    }

    #[test]
    fn byte_size_counts_payload() {
        assert_eq!(Value::Int(3).byte_size(), 8);
        assert_eq!(Value::Str("abcd".into()).byte_size(), 4);
        assert_eq!(
            Value::List(vec![Value::Int(1), Value::Int(2)]).byte_size(),
            16
        );
    }

    #[test]
    fn huge_string_rejected() {
        let value = Value::Str("x".repeat(MAX_STRING_LEN + 1));
        assert!(value.validate().is_err());
    }
}
