//! Pure recipe evaluation.
//!
//! The executor never touches the graph. The scheduler resolves a read plan
//! (which declared inputs will be read), supplies those values, and installs the
//! result. Separating reads from evaluation is what allows a cache hit to skip
//! computation while still recording precise dynamic dependencies.

use std::cmp::Ordering;
use weave_core::error::{invalid, limit, Error, ErrorKind, Result};
use weave_core::limits::{MAX_LIST_LEN, MAX_STRING_LEN};
use weave_core::{ReadStrategy, Recipe, Value};

/// The declared input indices a recipe will read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadPlan {
    /// Indices in argument order.
    pub indices: Vec<usize>,
}

/// Determine which declared inputs would be read, validating short-circuit
/// conditions and missing values.
pub fn plan_reads(recipe: Recipe, inputs: &[Option<Value>]) -> Result<ReadPlan> {
    match recipe.read_strategy() {
        ReadStrategy::None => Ok(ReadPlan { indices: vec![] }),
        ReadStrategy::All => {
            for (index, value) in inputs.iter().enumerate() {
                if value.is_none() {
                    return Err(missing(recipe, index));
                }
            }
            Ok(ReadPlan {
                indices: (0..inputs.len()).collect(),
            })
        }
        ReadStrategy::Select => {
            if inputs.len() != 3 {
                return Err(invalid(format!(
                    "select expects 3 inputs, got {}",
                    inputs.len()
                )));
            }
            let condition = required(recipe, inputs, 0)?;
            let branch = match condition {
                Value::Bool(true) => 1,
                Value::Bool(false) => 2,
                other => {
                    return Err(invalid(format!(
                        "select condition must be bool, got {}",
                        other.type_name()
                    )))
                }
            };
            if inputs[branch].is_none() {
                return Err(missing(recipe, branch));
            }
            Ok(ReadPlan {
                indices: vec![0, branch],
            })
        }
        ReadStrategy::And | ReadStrategy::Or => {
            if inputs.len() != 2 {
                return Err(invalid(format!(
                    "{} expects 2 inputs, got {}",
                    recipe.name(),
                    inputs.len()
                )));
            }
            let first = required(recipe, inputs, 0)?;
            let first = match first {
                Value::Bool(value) => *value,
                other => {
                    return Err(invalid(format!(
                        "{} operands must be bool, got {}",
                        recipe.name(),
                        other.type_name()
                    )))
                }
            };
            let short_circuit = match recipe {
                Recipe::And => !first,
                Recipe::Or => first,
                _ => false,
            };
            if short_circuit {
                Ok(ReadPlan { indices: vec![0] })
            } else {
                if inputs[1].is_none() {
                    return Err(missing(recipe, 1));
                }
                Ok(ReadPlan {
                    indices: vec![0, 1],
                })
            }
        }
        ReadStrategy::Fixed(_) => {
            // Kept for forward compatibility; no current recipe uses it.
            Ok(ReadPlan {
                indices: (0..inputs.len()).collect(),
            })
        }
    }
}

fn required<'a>(recipe: Recipe, inputs: &'a [Option<Value>], index: usize) -> Result<&'a Value> {
    inputs
        .get(index)
        .and_then(Option::as_ref)
        .ok_or_else(|| missing(recipe, index))
}

fn missing(recipe: Recipe, index: usize) -> Error {
    Error::new(
        ErrorKind::Eval,
        format!("recipe `{}` input {index} has no value", recipe.name()),
    )
}

fn wrong(recipe: Recipe, message: impl Into<String>) -> Error {
    Error::new(
        ErrorKind::Eval,
        format!("recipe `{}`: {}", recipe.name(), message.into()),
    )
}

fn need(recipe: Recipe, values: &[Value], count: usize) -> Result<()> {
    if values.len() != count {
        return Err(wrong(
            recipe,
            format!("expected {count} read values, got {}", values.len()),
        ));
    }
    Ok(())
}

/// Evaluate a recipe over its read values.
pub fn evaluate(recipe: Recipe, values: &[Value]) -> Result<Value> {
    let value = match recipe {
        Recipe::Const => {
            return Err(wrong(
                recipe,
                "const nodes are not evaluated; they receive values",
            ))
        }
        Recipe::Add => fold_numeric(recipe, values, NumericOp::Add)?,
        Recipe::Sub => fold_numeric(recipe, values, NumericOp::Sub)?,
        Recipe::Mul => fold_numeric(recipe, values, NumericOp::Mul)?,
        Recipe::Div => {
            need(recipe, values, 2)?;
            let left = number(recipe, &values[0])?;
            let right = number(recipe, &values[1])?;
            if right.is_zero() {
                return Err(wrong(recipe, "division by zero"));
            }
            finite(recipe, left.as_f64() / right.as_f64())?
        }
        Recipe::Rem => {
            need(recipe, values, 2)?;
            let left = as_int(recipe, &values[0])?;
            let right = as_int(recipe, &values[1])?;
            if right == 0 {
                return Err(wrong(recipe, "remainder by zero"));
            }
            Value::Int(
                left.checked_rem(right)
                    .ok_or_else(|| wrong(recipe, "integer remainder overflow"))?,
            )
        }
        Recipe::Neg => {
            need(recipe, values, 1)?;
            match &values[0] {
                Value::Int(v) => Value::Int(
                    v.checked_neg()
                        .ok_or_else(|| wrong(recipe, "integer negation overflow"))?,
                ),
                Value::Float(v) => finite(recipe, -*v)?,
                other => {
                    return Err(wrong(
                        recipe,
                        format!("cannot negate {}", other.type_name()),
                    ))
                }
            }
        }
        Recipe::Abs => {
            need(recipe, values, 1)?;
            match &values[0] {
                Value::Int(v) => Value::Int(
                    v.checked_abs()
                        .ok_or_else(|| wrong(recipe, "integer negation overflow"))?,
                ),
                Value::Float(v) => finite(recipe, v.abs())?,
                other => return Err(wrong(recipe, format!("cannot abs {}", other.type_name()))),
            }
        }
        Recipe::Min | Recipe::Max => extremum(recipe, values)?,
        Recipe::Eq => {
            need(recipe, values, 2)?;
            Value::Bool(values[0] == values[1])
        }
        Recipe::Ne => {
            need(recipe, values, 2)?;
            Value::Bool(values[0] != values[1])
        }
        Recipe::Lt | Recipe::Le | Recipe::Gt | Recipe::Ge => {
            need(recipe, values, 2)?;
            let ordering = compare(recipe, &values[0], &values[1])?;
            let result = match recipe {
                Recipe::Lt => ordering == Ordering::Less,
                Recipe::Le => ordering != Ordering::Greater,
                Recipe::Gt => ordering == Ordering::Greater,
                Recipe::Ge => ordering != Ordering::Less,
                _ => false,
            };
            Value::Bool(result)
        }
        Recipe::And => {
            if values.is_empty() || values.len() > 2 {
                return Err(wrong(recipe, "and expects 1 or 2 read values"));
            }
            let first = as_bool(recipe, &values[0])?;
            if !first {
                Value::Bool(false)
            } else {
                if values.len() != 2 {
                    return Err(wrong(recipe, "and missing second operand"));
                }
                Value::Bool(as_bool(recipe, &values[1])?)
            }
        }
        Recipe::Or => {
            if values.is_empty() || values.len() > 2 {
                return Err(wrong(recipe, "or expects 1 or 2 read values"));
            }
            let first = as_bool(recipe, &values[0])?;
            if first {
                Value::Bool(true)
            } else {
                if values.len() != 2 {
                    return Err(wrong(recipe, "or missing second operand"));
                }
                Value::Bool(as_bool(recipe, &values[1])?)
            }
        }
        Recipe::Not => {
            need(recipe, values, 1)?;
            Value::Bool(!as_bool(recipe, &values[0])?)
        }
        Recipe::Concat => {
            let mut out = String::new();
            for value in values {
                let text = match value {
                    Value::Str(text) => text,
                    other => {
                        return Err(wrong(
                            recipe,
                            format!("concat expects strings, got {}", other.type_name()),
                        ))
                    }
                };
                if out.len().saturating_add(text.len()) > MAX_STRING_LEN {
                    return Err(limit("string bytes", MAX_STRING_LEN));
                }
                out.push_str(text);
            }
            Value::Str(out)
        }
        Recipe::Len => {
            need(recipe, values, 1)?;
            let count = match &values[0] {
                Value::Str(text) => text.chars().count(),
                Value::Blob(bytes) => bytes.len(),
                Value::List(items) => items.len(),
                other => {
                    return Err(wrong(
                        recipe,
                        format!(
                            "len expects string, blob or list, got {}",
                            other.type_name()
                        ),
                    ))
                }
            };
            Value::Int(count as i64)
        }
        Recipe::Slice => {
            need(recipe, values, 3)?;
            let start = non_negative(recipe, &values[1])?;
            let end = non_negative(recipe, &values[2])?;
            match &values[0] {
                Value::Str(text) => {
                    let chars: Vec<char> = text.chars().collect();
                    let (start, end) = clamp_range(start, end, chars.len());
                    Value::Str(chars[start..end].iter().collect())
                }
                Value::List(items) => {
                    let (start, end) = clamp_range(start, end, items.len());
                    Value::List(items[start..end].to_vec())
                }
                other => {
                    return Err(wrong(
                        recipe,
                        format!("slice expects string or list, got {}", other.type_name()),
                    ))
                }
            }
        }
        Recipe::Upper => {
            need(recipe, values, 1)?;
            let text = as_str(recipe, &values[0])?;
            let upper = text.to_uppercase();
            if upper.len() > MAX_STRING_LEN {
                return Err(limit("string bytes", MAX_STRING_LEN));
            }
            Value::Str(upper)
        }
        Recipe::Lower => {
            need(recipe, values, 1)?;
            let text = as_str(recipe, &values[0])?;
            let lower = text.to_lowercase();
            if lower.len() > MAX_STRING_LEN {
                return Err(limit("string bytes", MAX_STRING_LEN));
            }
            Value::Str(lower)
        }
        Recipe::List => {
            if values.len() > MAX_LIST_LEN {
                return Err(limit("list items", MAX_LIST_LEN));
            }
            Value::List(values.to_vec())
        }
        Recipe::Index => {
            need(recipe, values, 2)?;
            let index = non_negative(recipe, &values[1])?;
            match &values[0] {
                Value::List(items) => items
                    .get(index)
                    .cloned()
                    .ok_or_else(|| wrong(recipe, format!("index {index} out of bounds")))?,
                Value::Str(text) => {
                    let chars: Vec<char> = text.chars().collect();
                    chars
                        .get(index)
                        .map(|ch| Value::Str(ch.to_string()))
                        .ok_or_else(|| wrong(recipe, format!("index {index} out of bounds")))?
                }
                other => {
                    return Err(wrong(
                        recipe,
                        format!("index expects list or string, got {}", other.type_name()),
                    ))
                }
            }
        }
        Recipe::Sum => sum(recipe, values)?,
        Recipe::Count => {
            let count = if values.len() == 1 {
                match &values[0] {
                    Value::List(items) => items.len(),
                    Value::Str(text) => text.chars().count(),
                    Value::Blob(bytes) => bytes.len(),
                    _ => 1,
                }
            } else {
                values.len()
            };
            Value::Int(count as i64)
        }
        Recipe::Any | Recipe::All => {
            let mut any = false;
            let mut all = true;
            let mut visit = |value: &Value| {
                let truthy = value.truthy();
                any |= truthy;
                all &= truthy;
            };
            if values.len() == 1 {
                if let Value::List(items) = &values[0] {
                    for item in items {
                        visit(item);
                    }
                } else {
                    visit(&values[0]);
                }
            } else {
                for value in values {
                    visit(value);
                }
            }
            Value::Bool(if recipe == Recipe::Any { any } else { all })
        }
        Recipe::Select => {
            need(recipe, values, 2)?;
            let condition = as_bool(recipe, &values[0])?;
            let _ = condition;
            values[1].clone()
        }
        Recipe::Clamp => {
            need(recipe, values, 3)?;
            let value = number(recipe, &values[0])?;
            let min = number(recipe, &values[1])?;
            let max = number(recipe, &values[2])?;
            if min.as_f64() > max.as_f64() {
                return Err(wrong(recipe, "clamp minimum exceeds maximum"));
            }
            if value.as_f64() < min.as_f64() {
                values[1].clone()
            } else if value.as_f64() > max.as_f64() {
                values[2].clone()
            } else {
                values[0].clone()
            }
        }
    };
    value.validate()?;
    Ok(value)
}

#[derive(Clone, Copy)]
enum NumericOp {
    Add,
    Sub,
    Mul,
}

#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn as_f64(self) -> f64 {
        match self {
            Num::Int(v) => v as f64,
            Num::Float(v) => v,
        }
    }

    fn is_zero(self) -> bool {
        match self {
            Num::Int(v) => v == 0,
            Num::Float(v) => v == 0.0,
        }
    }
}

fn number(recipe: Recipe, value: &Value) -> Result<Num> {
    match value {
        Value::Int(v) => Ok(Num::Int(*v)),
        Value::Float(v) => Ok(Num::Float(*v)),
        other => Err(wrong(
            recipe,
            format!("expected a number, got {}", other.type_name()),
        )),
    }
}

fn as_int(recipe: Recipe, value: &Value) -> Result<i64> {
    match value {
        Value::Int(v) => Ok(*v),
        other => Err(wrong(
            recipe,
            format!("expected an int, got {}", other.type_name()),
        )),
    }
}

fn non_negative(recipe: Recipe, value: &Value) -> Result<usize> {
    let value = as_int(recipe, value)?;
    if value < 0 {
        return Err(wrong(recipe, "expected a non-negative index"));
    }
    usize::try_from(value).map_err(|_| wrong(recipe, "index too large"))
}

fn as_bool(recipe: Recipe, value: &Value) -> Result<bool> {
    match value {
        Value::Bool(v) => Ok(*v),
        other => Err(wrong(
            recipe,
            format!("expected a bool, got {}", other.type_name()),
        )),
    }
}

fn as_str<'a>(recipe: Recipe, value: &'a Value) -> Result<&'a str> {
    match value {
        Value::Str(v) => Ok(v),
        other => Err(wrong(
            recipe,
            format!("expected a string, got {}", other.type_name()),
        )),
    }
}

fn finite(recipe: Recipe, value: f64) -> Result<Value> {
    if !value.is_finite() {
        return Err(wrong(recipe, "numeric result is not finite"));
    }
    Ok(Value::Float(value))
}

fn clamp_range(start: usize, end: usize, len: usize) -> (usize, usize) {
    let start = start.min(len);
    let end = end.min(len);
    if end < start {
        (start, start)
    } else {
        (start, end)
    }
}

fn combine(recipe: Recipe, op: NumericOp, left: Num, right: Num) -> Result<Num> {
    match (left, right) {
        (Num::Int(a), Num::Int(b)) => {
            let value = match op {
                NumericOp::Add => a.checked_add(b),
                NumericOp::Sub => a.checked_sub(b),
                NumericOp::Mul => a.checked_mul(b),
            }
            .ok_or_else(|| wrong(recipe, "integer arithmetic overflow"))?;
            Ok(Num::Int(value))
        }
        (left, right) => {
            let a = left.as_f64();
            let b = right.as_f64();
            let value = match op {
                NumericOp::Add => a + b,
                NumericOp::Sub => a - b,
                NumericOp::Mul => a * b,
            };
            if !value.is_finite() {
                return Err(wrong(recipe, "numeric result is not finite"));
            }
            Ok(Num::Float(value))
        }
    }
}

fn num_to_value(value: Num) -> Value {
    match value {
        Num::Int(v) => Value::Int(v),
        Num::Float(v) => Value::Float(v),
    }
}

fn fold_numeric(recipe: Recipe, values: &[Value], op: NumericOp) -> Result<Value> {
    if values.is_empty() {
        return Err(wrong(recipe, "requires at least one value"));
    }
    let mut acc = number(recipe, &values[0])?;
    for value in &values[1..] {
        acc = combine(recipe, op, acc, number(recipe, value)?)?;
    }
    Ok(num_to_value(acc))
}

fn sum(recipe: Recipe, values: &[Value]) -> Result<Value> {
    if values.len() == 1 {
        if let Value::List(items) = &values[0] {
            if items.is_empty() {
                return Ok(Value::Int(0));
            }
            if items.len() > MAX_LIST_LEN {
                return Err(limit("list items", MAX_LIST_LEN));
            }
            let mut acc = number(recipe, &items[0])?;
            for item in &items[1..] {
                acc = combine(recipe, NumericOp::Add, acc, number(recipe, item)?)?;
            }
            return Ok(num_to_value(acc));
        }
    }
    if values.is_empty() {
        return Ok(Value::Int(0));
    }
    let mut acc = number(recipe, &values[0])?;
    for value in &values[1..] {
        acc = combine(recipe, NumericOp::Add, acc, number(recipe, value)?)?;
    }
    Ok(num_to_value(acc))
}

fn extremum(recipe: Recipe, values: &[Value]) -> Result<Value> {
    let items: Vec<&Value> = if values.len() == 1 {
        match &values[0] {
            Value::List(items) => items.iter().collect(),
            other => vec![other],
        }
    } else {
        values.iter().collect()
    };
    if items.is_empty() {
        return Err(wrong(recipe, "min/max requires at least one value"));
    }
    let mut chosen = items[0];
    for item in &items[1..] {
        let ordering = compare(recipe, item, chosen)?;
        let replace = if recipe == Recipe::Min {
            ordering == Ordering::Less
        } else {
            ordering == Ordering::Greater
        };
        if replace {
            chosen = item;
        }
    }
    Ok(chosen.clone())
}

fn compare(recipe: Recipe, left: &Value, right: &Value) -> Result<Ordering> {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => Ok(a.cmp(b)),
        (Value::Float(a), Value::Float(b)) => a
            .partial_cmp(b)
            .ok_or_else(|| wrong(recipe, "cannot compare non-finite floats")),
        (Value::Int(a), Value::Float(b)) => (*a as f64)
            .partial_cmp(b)
            .ok_or_else(|| wrong(recipe, "cannot compare non-finite floats")),
        (Value::Float(a), Value::Int(b)) => a
            .partial_cmp(&(*b as f64))
            .ok_or_else(|| wrong(recipe, "cannot compare non-finite floats")),
        (Value::Str(a), Value::Str(b)) => Ok(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Ok(a.cmp(b)),
        (Value::Blob(a), Value::Blob(b)) => Ok(a.cmp(b)),
        _ => Err(wrong(
            recipe,
            format!(
                "cannot compare {} with {}",
                left.type_name(),
                right.type_name()
            ),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(recipe: Recipe, values: Vec<Value>) -> Result<Value> {
        evaluate(recipe, &values)
    }

    #[test]
    fn arithmetic_is_typed_and_checked() {
        assert_eq!(
            eval(Recipe::Add, vec![Value::Int(2), Value::Int(3)]).unwrap(),
            Value::Int(5)
        );
        assert_eq!(
            eval(Recipe::Add, vec![Value::Int(2), Value::Float(0.5)]).unwrap(),
            Value::Float(2.5)
        );
        assert_eq!(
            eval(Recipe::Div, vec![Value::Int(3), Value::Int(2)]).unwrap(),
            Value::Float(1.5)
        );
        assert!(eval(Recipe::Add, vec![Value::Int(i64::MAX), Value::Int(1)]).is_err());
        assert!(eval(Recipe::Div, vec![Value::Int(1), Value::Int(0)]).is_err());
        assert!(eval(Recipe::Rem, vec![Value::Int(1), Value::Int(0)]).is_err());
        assert!(eval(Recipe::Neg, vec![Value::Int(i64::MIN)]).is_err());
        assert!(eval(Recipe::Add, vec![Value::Str("x".into())]).is_err());
    }

    #[test]
    fn comparisons_and_booleans() {
        assert_eq!(
            eval(Recipe::Lt, vec![Value::Int(1), Value::Int(2)]).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            eval(Recipe::Lt, vec![Value::Int(1), Value::Float(2.5)]).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            eval(Recipe::Eq, vec![Value::Int(1), Value::Float(1.0)]).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            eval(
                Recipe::Eq,
                vec![Value::Str("a".into()), Value::Str("a".into())]
            )
            .unwrap(),
            Value::Bool(true)
        );
        assert!(eval(Recipe::Lt, vec![Value::Int(1), Value::Str("a".into())]).is_err());
        assert_eq!(
            eval(Recipe::And, vec![Value::Bool(true), Value::Bool(false)]).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            eval(Recipe::And, vec![Value::Bool(false)]).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            eval(Recipe::Or, vec![Value::Bool(true)]).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            eval(Recipe::Not, vec![Value::Bool(true)]).unwrap(),
            Value::Bool(false)
        );
        assert!(eval(Recipe::Not, vec![Value::Int(1)]).is_err());
    }

    #[test]
    fn select_plan_reads_only_taken_branch() {
        let plan = plan_reads(
            Recipe::Select,
            &[Some(Value::Bool(true)), Some(Value::Int(1)), None],
        )
        .unwrap();
        assert_eq!(plan.indices, vec![0, 1]);
        let plan = plan_reads(
            Recipe::Select,
            &[Some(Value::Bool(false)), None, Some(Value::Str("b".into()))],
        )
        .unwrap();
        assert_eq!(plan.indices, vec![0, 2]);
        assert!(plan_reads(
            Recipe::Select,
            &[Some(Value::Bool(true)), None, Some(Value::Int(2))]
        )
        .is_err());
        assert!(plan_reads(
            Recipe::Select,
            &[
                Some(Value::Int(1)),
                Some(Value::Int(1)),
                Some(Value::Int(2))
            ]
        )
        .is_err());
    }

    #[test]
    fn boolean_short_circuit_plan() {
        let plan = plan_reads(Recipe::And, &[Some(Value::Bool(false)), None]).unwrap();
        assert_eq!(plan.indices, vec![0]);
        let plan = plan_reads(Recipe::Or, &[Some(Value::Bool(true)), None]).unwrap();
        assert_eq!(plan.indices, vec![0]);
        let plan = plan_reads(
            Recipe::And,
            &[Some(Value::Bool(true)), Some(Value::Bool(true))],
        )
        .unwrap();
        assert_eq!(plan.indices, vec![0, 1]);
        assert!(plan_reads(Recipe::And, &[Some(Value::Bool(true)), None]).is_err());
    }

    #[test]
    fn all_reads_require_every_value() {
        let plan = plan_reads(Recipe::Add, &[Some(Value::Int(1)), Some(Value::Int(2))]).unwrap();
        assert_eq!(plan.indices, vec![0, 1]);
        assert!(plan_reads(Recipe::Add, &[Some(Value::Int(1)), None]).is_err());
    }

    #[test]
    fn const_reads_nothing() {
        assert!(plan_reads(Recipe::Const, &[]).unwrap().indices.is_empty());
    }

    #[test]
    fn strings_are_bounded_unicode_aware() {
        assert_eq!(
            eval(
                Recipe::Concat,
                vec![Value::Str("hé".into()), Value::Str("llo".into())]
            )
            .unwrap(),
            Value::Str("héllo".into())
        );
        assert_eq!(
            eval(Recipe::Upper, vec![Value::Str("straße".into())]).unwrap(),
            Value::Str("STRASSE".into())
        );
        assert_eq!(
            eval(Recipe::Len, vec![Value::Str("héllo".into())]).unwrap(),
            Value::Int(5)
        );
        assert_eq!(
            eval(
                Recipe::Slice,
                vec![Value::Str("héllo".into()), Value::Int(1), Value::Int(3)]
            )
            .unwrap(),
            Value::Str("él".into())
        );
        assert_eq!(
            eval(
                Recipe::Slice,
                vec![Value::Str("abc".into()), Value::Int(2), Value::Int(99)]
            )
            .unwrap(),
            Value::Str("c".into())
        );
        assert!(eval(Recipe::Concat, vec![Value::Int(1)]).is_err());
    }

    #[test]
    fn list_operations() {
        let list = Value::List(vec![Value::Int(3), Value::Int(1), Value::Int(2)]);
        assert_eq!(
            eval(Recipe::Len, vec![list.clone()]).unwrap(),
            Value::Int(3)
        );
        assert_eq!(
            eval(Recipe::Index, vec![list.clone(), Value::Int(1)]).unwrap(),
            Value::Int(1)
        );
        assert!(eval(Recipe::Index, vec![list.clone(), Value::Int(9)]).is_err());
        assert!(eval(Recipe::Index, vec![list, Value::Int(-1)]).is_err());
        assert_eq!(
            eval(Recipe::List, vec![Value::Int(1), Value::Int(2)]).unwrap(),
            Value::List(vec![Value::Int(1), Value::Int(2)])
        );
        assert_eq!(
            eval(Recipe::Count, vec![Value::List(vec![Value::Int(1); 4])]).unwrap(),
            Value::Int(4)
        );
    }

    #[test]
    fn numeric_aggregates() {
        let list = Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
        assert_eq!(
            eval(Recipe::Sum, vec![list.clone()]).unwrap(),
            Value::Int(6)
        );
        assert_eq!(
            eval(Recipe::Sum, vec![Value::Int(1), Value::Float(2.5)]).unwrap(),
            Value::Float(3.5)
        );
        assert_eq!(
            eval(Recipe::Sum, vec![Value::List(vec![])]).unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            eval(Recipe::Min, vec![list.clone()]).unwrap(),
            Value::Int(1)
        );
        assert_eq!(eval(Recipe::Max, vec![list]).unwrap(), Value::Int(3));
        assert_eq!(
            eval(
                Recipe::Clamp,
                vec![Value::Int(9), Value::Int(0), Value::Int(5)]
            )
            .unwrap(),
            Value::Int(5)
        );
        assert!(eval(
            Recipe::Clamp,
            vec![Value::Int(1), Value::Int(5), Value::Int(0)]
        )
        .is_err());
    }

    #[test]
    fn any_all_truthiness() {
        let values = Value::List(vec![Value::Int(0), Value::Str("x".into())]);
        assert_eq!(
            eval(Recipe::Any, vec![values.clone()]).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(eval(Recipe::All, vec![values]).unwrap(), Value::Bool(false));
        assert_eq!(
            eval(Recipe::All, vec![Value::List(vec![])]).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            eval(Recipe::Any, vec![Value::List(vec![])]).unwrap(),
            Value::Bool(false)
        );
    }

    #[test]
    fn select_returns_branch_value() {
        assert_eq!(
            eval(
                Recipe::Select,
                vec![Value::Bool(true), Value::Str("yes".into())]
            )
            .unwrap(),
            Value::Str("yes".into())
        );
        assert!(eval(
            Recipe::Select,
            vec![Value::Int(1), Value::Str("yes".into())]
        )
        .is_err());
    }

    #[test]
    fn results_are_validated() {
        let deep = Value::List(vec![Value::Int(1)]);
        assert!(eval(Recipe::List, vec![deep]).is_ok());
    }
}
