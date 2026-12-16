use crate::value::{ExecContext, Value};
use std::cmp::Ordering;
use std::sync::Arc;

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        _ => Ordering::Equal, // only homogeneous ordered lists reach this point
    }
}

pub(super) fn list_method(name: &str, list: &[Value], ctx: &ExecContext) -> Result<Value, String> {
    let optional = |v: Option<&Value>| Value::Option(v.cloned().map(Box::new));
    let values = |v| Value::List(Arc::new(v));
    match name {
        "first" => Ok(optional(list.first())),
        "last" => Ok(optional(list.last())),
        "is_empty" => Ok(Value::Bool(list.is_empty())),
        "reverse" => Ok(values(list.iter().rev().cloned().collect())),
        "unique" => {
            let mut out = Vec::new();
            let mut numbers = std::collections::HashSet::new();
            let mut strings = std::collections::HashSet::new();
            for value in list {
                if ctx.is_cancelled() {
                    return Err("task cancelled".into());
                }
                // Keep the first occurrence and match Ochre equality for NaN and signed zero.
                let fresh = match value {
                    Value::Int(n) => numbers.insert(*n as u64),
                    Value::Float(n) => {
                        n.is_nan() || numbers.insert(if *n == 0.0 { 0 } else { n.to_bits() })
                    }
                    Value::Str(s) => strings.insert(s.as_str()),
                    _ => !out.contains(value),
                };
                if fresh {
                    out.push(value.clone());
                }
            }
            Ok(values(out))
        }
        "sum" | "sum#float" => {
            let mut total = if name == "sum#float" || matches!(list.first(), Some(Value::Float(_)))
            {
                Value::Float(0.0)
            } else {
                Value::Int(0)
            };
            for item in list {
                match (&mut total, item) {
                    (Value::Int(n), Value::Int(v)) => *n = n.wrapping_add(*v),
                    (Value::Float(n), Value::Float(v)) => *n += v,
                    _ => return Err("sum expects a list of Int or Float".into()),
                }
            }
            Ok(total)
        }
        "sort" | "min" | "max" => {
            if let Some(first) = list.first() {
                if !matches!(first, Value::Int(_) | Value::Float(_) | Value::Str(_))
                    || list.iter().any(|v| v.type_name() != first.type_name())
                {
                    return Err(format!("{name} expects a list of Int, Float or Str"));
                }
            }
            match name {
                "min" => Ok(optional(list.iter().min_by(|a, b| compare(a, b)))),
                "max" => Ok(optional(list.iter().max_by(|a, b| compare(a, b)))),
                _ => {
                    let mut sorted = list.to_vec();
                    sorted.sort_by(compare);
                    Ok(values(sorted))
                }
            }
        }
        _ => Err(format!("unknown list method `{name}`")),
    }
}
