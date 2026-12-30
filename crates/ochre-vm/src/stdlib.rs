use crate::value::{ChannelHandle, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn call_native(
    name: &str,
    args: Vec<Value>,
    stdout: &mut dyn std::io::Write,
) -> Result<Value, String> {
    match name {
        "print" => {
            if let Some(v) = args.first() {
                write!(stdout, "{v}").map_err(|e| e.to_string())?;
            }
            Ok(Value::Void)
        }
        "println" | "say" => {
            if let Some(v) = args.first() {
                writeln!(stdout, "{v}").map_err(|e| e.to_string())?;
            } else {
                writeln!(stdout).map_err(|e| e.to_string())?;
            }
            Ok(Value::Void)
        }
        "len" => match args.first() {
            Some(Value::Str(s)) => Ok(Value::Int(s.chars().count() as i64)),
            Some(Value::List(l)) => Ok(Value::Int(l.len() as i64)),
            Some(Value::Map(m)) => Ok(Value::Int(m.len() as i64)),
            Some(other) => Err(format!("`len` not supported for `{}`", other.type_name())),
            None => Err("`len` expects 1 argument".into()),
        },
        "str" => match args.first() {
            Some(v) => Ok(Value::Str(Arc::new(v.to_string()))),
            None => Err("`str` expects 1 argument".into()),
        },
        "int" => match args.first() {
            Some(Value::Int(i)) => Ok(Value::Int(*i)),
            Some(Value::Float(f)) => Ok(Value::Int(*f as i64)),
            Some(Value::Str(s)) => s
                .trim()
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| format!("cannot parse `{s}` as Int")),
            Some(Value::Bool(b)) => Ok(Value::Int(if *b { 1 } else { 0 })),
            Some(other) => Err(format!("cannot convert `{}` to Int", other.type_name())),
            None => Err("`int` expects 1 argument".into()),
        },
        "float" => match args.first() {
            Some(Value::Float(f)) => Ok(Value::Float(*f)),
            Some(Value::Int(i)) => Ok(Value::Float(*i as f64)),
            Some(Value::Str(s)) => s
                .trim()
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|_| format!("cannot parse `{s}` as Float")),
            Some(other) => Err(format!("cannot convert `{}` to Float", other.type_name())),
            None => Err("`float` expects 1 argument".into()),
        },
        "type_of" => match args.first() {
            Some(v) => Ok(Value::Str(Arc::new(v.type_name().to_string()))),
            None => Err("`type_of` expects 1 argument".into()),
        },
        "assert" => match args.first() {
            Some(Value::Bool(true)) => Ok(Value::Void),
            Some(Value::Bool(false)) => Err("assertion failed".into()),
            Some(other) => Err(format!("`assert` expects Bool, found `{}`", other.type_name())),
            None => Err("`assert` expects 1 argument".into()),
        },
        "clock" => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0);
                Ok(Value::Float(secs))
            }
            #[cfg(target_arch = "wasm32")]
            {
                Err("`clock` is not supported in WebAssembly (use the native Ochre CLI)".into())
            }
        }
        "push" => {
            if args.len() != 2 {
                return Err("`push` expects 2 arguments (list, value)".into());
            }
            let mut list = match &args[0] {
                Value::List(l) => l.clone(),
                other => return Err(format!("`push` expects List, found `{}`", other.type_name())),
            };
            Arc::make_mut(&mut list).push(args[1].clone());
            Ok(Value::List(list))
        }
        "read_lines" | "append_file" => {
            let Some(Value::Str(path)) = args.first() else {
                return Err(format!("`{name}` expects a String path"));
            };
            let result = if name == "read_lines" {
                crate::files::read(path.as_str()).map(|text| {
                    let lines = text.lines().map(|s| Value::Str(Arc::new(s.to_owned()))).collect();
                    Value::List(Arc::new(lines))
                })
            } else {
                let Some(Value::Str(text)) = args.get(1) else {
                    return Err("`append_file` expects (String, String)".into());
                };
                crate::files::write(path, text, true)
                    .map(|_| Value::Void)
            };
            Ok(Value::Result(result.map(Box::new).map_err(|error| {
                Box::new(Value::Str(Arc::new(format!("{name} `{path}`: {error}"))))
            })))
        }
        "read_file" => match args.first() {
            Some(Value::Str(path)) => match crate::files::read(path.as_str()) {
                Ok(content) => Ok(Value::Result(Ok(Box::new(Value::Str(Arc::new(content)))))),
                Err(e) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(
                    e.to_string(),
                )))))),
            },
            _ => Err("`read_file` expects a Str path".into()),
        },
        "write_file" => match (args.first(), args.get(1)) {
            (Some(Value::Str(path)), Some(Value::Str(content))) => {
                match crate::files::write(path, content, false) {
                    Ok(()) => Ok(Value::Result(Ok(Box::new(Value::Void)))),
                    Err(e) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(
                        e.to_string(),
                    )))))),
                }
            }
            _ => Err("`write_file` expects (Str, Str)".into()),
        },
        // Phase 2: Concurrency
        "join" => match args.first() {
            Some(Value::Task(handle)) => handle.join(),
            Some(other) => Err(format!("`join` expects Task, found `{}`", other.type_name())),
            None => Err("`join` expects 1 argument".into()),
        },
        "channel" => Ok(Value::Channel(ChannelHandle::new())),
        "send" => match (args.first(), args.get(1)) {
            (Some(Value::Channel(ch)), Some(val)) => {
                ch.send(val.clone())?;
                Ok(Value::Void)
            }
            _ => Err("`send` expects (Channel, value)".into()),
        },
        "recv" => match args.first() {
            Some(Value::Channel(ch)) => {
                let opt = ch.recv()?.map(Box::new);
                Ok(Value::Option(opt))
            }
            _ => Err("`recv` expects 1 Channel argument".into()),
        },
        "close" => match args.first() {
            Some(Value::Channel(ch)) => {
                ch.close()?;
                Ok(Value::Void)
            }
            _ => Err("`close` expects 1 Channel argument".into()),
        },
        "sleep" => match args.first() {
            Some(Value::Int(ms)) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if *ms > 0 {
                        std::thread::sleep(Duration::from_millis(*ms as u64));
                    }
                    Ok(Value::Void)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = ms;
                    Err("`sleep` is not supported in WebAssembly (use the native Ochre CLI)".into())
                }
            }
            _ => Err("`sleep` expects Int milliseconds".into()),
        },
        // Phase 2: JSON & Backend helpers
        "json_parse" => match args.first() {
            Some(Value::Str(s)) => match serde_json::from_str::<serde_json::Value>(s.as_str()) {
                Ok(jv) => Ok(Value::Result(Ok(Box::new(json_to_ochre(jv))))),
                Err(e) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(
                    e.to_string(),
                )))))),
            },
            _ => Err("`json_parse` expects a Str".into()),
        },
        "json_stringify" => match args.first() {
            Some(v) => {
                let jv = ochre_to_json(v);
                Ok(Value::Str(Arc::new(jv.to_string())))
            }
            None => Err("`json_stringify` expects 1 argument".into()),
        },
        "starts_with" | "ends_with" | "strip_prefix" | "strip_suffix" | "split_once" => {
            let [Value::Str(text), Value::Str(pattern)] = args.as_slice() else {
                return Err(format!("`{name}` expects (Str, Str)"));
            };
            let pattern = pattern.as_str();
            let string = |s: &str| Value::Str(Arc::new(s.to_owned()));
            match name {
                "starts_with" => Ok(Value::Bool(text.starts_with(pattern))),
                "ends_with" => Ok(Value::Bool(text.ends_with(pattern))),
                "split_once" => {
                    let parts = match text.split_once(pattern) {
                        Some((left, right)) => vec![string(left), string(right)],
                        None => vec![Value::Str(text.clone())],
                    };
                    Ok(Value::List(Arc::new(parts)))
                }
                _ => {
                    let rest = if name == "strip_prefix" {
                        text.strip_prefix(pattern)
                    } else {
                        text.strip_suffix(pattern)
                    };
                    Ok(Value::Option(rest.map(|s| Box::new(string(s)))))
                }
            }
        }
        "slice" => {
            let [Value::Str(text), Value::Int(start), Value::Int(end)] = args.as_slice() else {
                return Err("`slice` expects (Str, Int, Int)".into());
            };
            let bound = |i: i64| usize::try_from(i.max(0)).unwrap_or(usize::MAX).min(text.len());
            let start = bound(*start);
            let count = bound(*end).saturating_sub(start);
            Ok(Value::Str(Arc::new(text.chars().skip(start).take(count).collect())))
        }
        "join_strings" => {
            let [Value::List(parts), Value::Str(separator)] = args.as_slice() else {
                return Err("`join_strings` expects (List<Str>, Str)".into());
            };
            let mut text = String::new();
            for (index, part) in parts.iter().enumerate() {
                let Value::Str(part) = part else {
                    return Err("`join_strings` needs a list of strings".into());
                };
                if index > 0 {
                    text.push_str(separator);
                }
                text.push_str(part);
            }
            Ok(Value::Str(Arc::new(text)))
        }
        "split" => match (args.first(), args.get(1)) {
            (Some(Value::Str(s)), Some(Value::Str(sep))) => {
                let parts: Vec<Value> = if sep.is_empty() {
                    s.chars()
                        .map(|c| Value::Str(Arc::new(c.to_string())))
                        .collect()
                } else {
                    s.split(sep.as_str())
                        .map(|p| Value::Str(Arc::new(p.to_string())))
                        .collect()
                };
                Ok(Value::List(Arc::new(parts)))
            }
            _ => Err("`split` expects (Str, Str)".into()),
        },
        "trim" => match args.first() {
            Some(Value::Str(s)) => Ok(Value::Str(Arc::new(s.trim().to_string()))),
            _ => Err("`trim` expects Str".into()),
        },
        "contains" => match (args.first(), args.get(1)) {
            (Some(Value::Str(hay)), Some(Value::Str(needle))) => {
                Ok(Value::Bool(hay.contains(needle.as_str())))
            }
            (Some(Value::List(list)), Some(val)) => Ok(Value::Bool(list.contains(val))),
            (Some(Value::Map(map)), Some(key)) => {
                let k = key.as_key()?;
                Ok(Value::Bool(map.contains_key(&k)))
            }
            _ => Err("`contains` expects (Str/List/Map, item)".into()),
        },
        "keys" => match args.first() {
            Some(Value::Map(map)) => {
                let ks: Vec<Value> = map
                    .keys()
                    .map(|k| Value::Str(Arc::new(k.clone())))
                    .collect();
                Ok(Value::List(Arc::new(ks)))
            }
            _ => Err("`keys` expects a Map".into()),
        },
        "env" => match args.first() {
            Some(Value::Str(key)) => match std::env::var(key.as_str()) {
                Ok(v) => Ok(Value::Option(Some(Box::new(Value::Str(Arc::new(v)))))),
                Err(_) => Ok(Value::Option(None)),
            },
            _ => Err("`env` expects a Str key".into()),
        },
        "input" => {
            #[cfg(target_arch = "wasm32")]
            {
                let _ = args;
                return Err("`input` requires a terminal (use the native Ochre CLI)".into());
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                if let Some(prompt) = args.first() {
                    write!(stdout, "{prompt}").map_err(|e| e.to_string())?;
                    stdout.flush().map_err(|e| e.to_string())?;
                }
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .map_err(|e| e.to_string())?;
                let trimmed = line.trim_end_matches(&['\r', '\n'][..]).to_string();
                Ok(Value::Str(Arc::new(trimmed)))
            }
        }
        "args" => {
            let cli_args: Vec<Value> = std::env::args()
                .skip(2)
                .map(|a| Value::Str(Arc::new(a)))
                .collect();
            Ok(Value::List(Arc::new(cli_args)))
        }
        "as_int" => match args.first() {
            Some(Value::Int(n)) => Ok(Value::Result(Ok(Box::new(Value::Int(*n))))),
            Some(other) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                "expected Int, found {}",
                other.type_name()
            ))))))),
            None => Err("`as_int` expects 1 argument".into()),
        },
        "as_float" => match args.first() {
            Some(Value::Float(f)) => Ok(Value::Result(Ok(Box::new(Value::Float(*f))))),
            Some(other) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                "expected Float, found {}",
                other.type_name()
            ))))))),
            None => Err("`as_float` expects 1 argument".into()),
        },
        "as_str" => match args.first() {
            Some(Value::Str(s)) => Ok(Value::Result(Ok(Box::new(Value::Str(s.clone()))))),
            Some(other) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                "expected Str, found {}",
                other.type_name()
            ))))))),
            None => Err("`as_str` expects 1 argument".into()),
        },
        "as_bool" => match args.first() {
            Some(Value::Bool(b)) => Ok(Value::Result(Ok(Box::new(Value::Bool(*b))))),
            Some(other) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                "expected Bool, found {}",
                other.type_name()
            ))))))),
            None => Err("`as_bool` expects 1 argument".into()),
        },
        "as_list" => match args.first() {
            Some(Value::List(l)) => Ok(Value::Result(Ok(Box::new(Value::List(l.clone()))))),
            Some(other) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                "expected List, found {}",
                other.type_name()
            ))))))),
            None => Err("`as_list` expects 1 argument".into()),
        },
        "as_map" => match args.first() {
            Some(Value::Map(m)) => Ok(Value::Result(Ok(Box::new(Value::Map(m.clone()))))),
            Some(other) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                "expected Map, found {}",
                other.type_name()
            ))))))),
            None => Err("`as_map` expects 1 argument".into()),
        },
        "parse_int" => match args.first() {
            Some(Value::Str(s)) => match s.trim().parse::<i64>() {
                Ok(n) => Ok(Value::Result(Ok(Box::new(Value::Int(n))))),
                Err(_) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                    "cannot parse `{s}` as Int"
                ))))))),
            },
            Some(other) => Err(format!("`parse_int` expects Str, found `{}`", other.type_name())),
            None => Err("`parse_int` expects 1 argument".into()),
        },
        "parse_float" => match args.first() {
            Some(Value::Str(s)) => match s.trim().parse::<f64>() {
                Ok(f) if f.is_finite() => Ok(Value::Result(Ok(Box::new(Value::Float(f))))),
                Ok(_) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                    "cannot parse `{s}` as finite Float"
                ))))))),
                Err(_) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(format!(
                    "cannot parse `{s}` as Float"
                ))))))),
            },
            Some(other) => Err(format!("`parse_float` expects Str, found `{}`", other.type_name())),
            None => Err("`parse_float` expects 1 argument".into()),
        },
        "is_finite" => match args.first() {
            Some(Value::Float(f)) => Ok(Value::Bool(f.is_finite())),
            Some(other) => Err(format!("`is_finite` expects Float, found `{}`", other.type_name())),
            None => Err("`is_finite` expects 1 argument".into()),
        },
        "read_line" => {
            #[cfg(target_arch = "wasm32")]
            {
                let _ = args;
                return Err("`read_line` requires a terminal (use the native Ochre CLI)".into());
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                if !args.is_empty() {
                    return Err(format!("`read_line` expects 0 arguments, got {}", args.len()));
                }
                let mut line = String::new();
                match std::io::stdin().read_line(&mut line) {
                    Ok(0) => Ok(Value::Result(Ok(Box::new(Value::Option(None))))),
                    Ok(_) => {
                        if line.ends_with('\n') {
                            line.pop();
                            if line.ends_with('\r') {
                                line.pop();
                            }
                        }
                        Ok(Value::Result(Ok(Box::new(Value::Option(Some(Box::new(
                            Value::Str(Arc::new(line)),
                        )))))))
                    }
                    Err(e) => Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(
                        e.to_string(),
                    )))))),
                }
            }
        }
        _ => Err(format!("unknown native function `{name}`")),
    }
}

pub fn json_to_ochre(jv: serde_json::Value) -> Value {
    match jv {
        serde_json::Value::Null => Value::Option(None),
        serde_json::Value::Bool(b) => Value::Bool(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => Value::Str(Arc::new(s)),
        serde_json::Value::Array(arr) => {
            let items: Vec<Value> = arr.into_iter().map(json_to_ochre).collect();
            Value::List(Arc::new(items))
        }
        serde_json::Value::Object(obj) => {
            let mut map = BTreeMap::new();
            for (k, v) in obj {
                map.insert(k, json_to_ochre(v));
            }
            Value::Map(Arc::new(map))
        }
    }
}

pub fn ochre_to_json(val: &Value) -> serde_json::Value {
    match val {
        Value::Void | Value::Option(None) => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::json!(*i),
        Value::Float(f) => serde_json::json!(*f),
        Value::Str(s) => serde_json::Value::String((**s).clone()),
        Value::List(items) => {
            serde_json::Value::Array(items.iter().map(ochre_to_json).collect())
        }
        Value::Map(entries) => {
            let mut obj = serde_json::Map::new();
            for (k, v) in entries.iter() {
                obj.insert(k.clone(), ochre_to_json(v));
            }
            serde_json::Value::Object(obj)
        }
        Value::Struct(s) => {
            let mut obj = serde_json::Map::new();
            for (k, v) in &s.fields {
                obj.insert(k.clone(), ochre_to_json(v));
            }
            serde_json::Value::Object(obj)
        }
        Value::Option(Some(v)) | Value::Result(Ok(v)) => ochre_to_json(v),
        Value::Result(Err(e)) => serde_json::json!({ "error": ochre_to_json(e) }),
        other => serde_json::Value::String(other.to_string()),
    }
}

pub const BUILTIN_NAMES: &[&str] = &[
    "print",
    "println",
    "say",
    "len",
    "str",
    "int",
    "float",
    "type_of",
    "assert",
    "clock",
    "push",
    "read_file",
    "read_lines",
    "append_file",
    "write_file",
    "join",
    "channel",
    "send",
    "recv",
    "close",
    "sleep",
    "json_parse",
    "json_stringify",
    "http_serve",
    "starts_with",
    "ends_with",
    "strip_prefix",
    "strip_suffix",
    "split_once",
    "slice",
    "join_strings",
    "split",
    "trim",
    "contains",
    "keys",
    "env",
    "input",
    "args",
    "map",
    "filter",
    "reduce",
    "as_int",
    "as_float",
    "as_str",
    "as_bool",
    "as_list",
    "as_map",
    "parse_int",
    "parse_float",
    "is_finite",
    "read_line",
    "exit",
    "eprintln",
];
