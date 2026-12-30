use crate::bytecode::{Chunk, CompiledFn, CompiledProgram, Op};
use crate::stdlib::{call_native, BUILTIN_NAMES};
use crate::value::{
    EnumVal, ExecContext, JoinStop, RecvStop, StructVal, TaskOutcome, TeardownReport, Value,
};
use ochre_diagnostics::{Diagnostic, Span};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

/// Authoritative outcome of a VM execution.
#[derive(Debug, Clone, PartialEq)]
pub enum VmOutcome {
    /// Normal completion yielding a value.
    Value(Value),
    /// Explicit process termination requested via `exit(code)`.
    Exit(u8),
}

enum ExecStop {
    Exit(u8),
    Error(Diagnostic),
    Cancelled,
}

impl ExecStop {
    fn error(msg: impl Into<String>, span: Span) -> Self {
        Self::Error(Diagnostic::error(msg, span))
    }
}

impl From<Diagnostic> for ExecStop {
    fn from(d: Diagnostic) -> Self {
        Self::Error(d)
    }
}

struct CallFrame {
    /// `None` for top-level script, `Some(fn_id)` for a compiled function.
    fn_id: Option<usize>,
    ip: usize,
    locals: Vec<Value>,
    /// Operand stack height when this frame was entered; restored on every frame exit.
    stack_base: usize,
}

pub struct Vm {
    pub globals: HashMap<String, Value>,
    functions: Vec<CompiledFn>,
    defaults: HashMap<String, BTreeMap<String, Value>>,
    stack: Vec<Value>,
    script_args: Vec<String>,
    allow_exit: bool,
    captured_stderr: Option<Vec<u8>>,
    ctx: Arc<ExecContext>,
}

impl Vm {
    pub fn new() -> Self {
        Self::with_args(Vec::new())
    }

    pub fn with_args(script_args: Vec<String>) -> Self {
        let mut globals = HashMap::new();
        for &name in BUILTIN_NAMES {
            globals.insert(name.to_string(), Value::NativeFn(name.to_string()));
        }
        Self {
            globals,
            functions: Vec::new(),
            defaults: HashMap::new(),
            stack: Vec::with_capacity(256),
            script_args,
            allow_exit: true,
            captured_stderr: None,
            ctx: ExecContext::new(),
        }
    }

    /// Cancel and drain any spawned tasks (direct or nested descendants) that were not explicitly
    /// joined before execution ended, waiting up to `grace_period` for workers to stop cleanly.
    pub fn teardown_tasks(&mut self, grace_period: Duration) -> TeardownReport {
        self.ctx.teardown(grace_period)
    }

    /// Access this VM's shared execution context (e.g. for independent-context cancellation tests).
    pub fn exec_context(&self) -> Arc<ExecContext> {
        self.ctx.clone()
    }

    pub fn enable_stderr_capture(&mut self) {
        self.captured_stderr = Some(Vec::new());
    }

    pub fn take_captured_stderr(&mut self) -> String {
        self.captured_stderr
            .as_mut()
            .map(|buf| {
                let bytes = std::mem::take(buf);
                String::from_utf8_lossy(&bytes).into_owned()
            })
            .unwrap_or_default()
    }

    fn write_stderr_line(&mut self, text: Option<&Value>) -> Result<(), String> {
        if let Some(ref mut buf) = self.captured_stderr {
            match text {
                Some(v) => writeln!(buf, "{v}").map_err(|e| e.to_string()),
                None => writeln!(buf).map_err(|e| e.to_string()),
            }
        } else {
            let mut stderr = std::io::stderr();
            match text {
                Some(v) => writeln!(stderr, "{v}").map_err(|e| e.to_string()),
                None => writeln!(stderr).map_err(|e| e.to_string()),
            }
        }
    }

    fn spawn_child(&self) -> Self {
        Self {
            globals: self.globals.clone(),
            functions: self.functions.clone(),
            defaults: self.defaults.clone(),
            stack: Vec::with_capacity(64),
            script_args: self.script_args.clone(),
            allow_exit: false,
            captured_stderr: None,
            ctx: self.ctx.clone(),
        }
    }

    fn finish_stop(res: Result<Value, ExecStop>) -> Result<VmOutcome, Diagnostic> {
        match res {
            Ok(v) => Ok(VmOutcome::Value(v)),
            Err(ExecStop::Exit(code)) => Ok(VmOutcome::Exit(code)),
            Err(ExecStop::Error(diag)) => Err(diag),
            Err(ExecStop::Cancelled) => Err(Diagnostic::error(
                "execution cancelled",
                Span::default(),
            )),
        }
    }

    /// Execute a compiled program, writing `print`/`println` output to `stdout`.
    pub fn run(
        &mut self,
        program: CompiledProgram,
        stdout: &mut dyn Write,
    ) -> Result<VmOutcome, Diagnostic> {
        let base_fn_id = self.functions.len();
        for (name, local_id) in &program.fn_indices {
            self.globals
                .insert(name.clone(), Value::Fn(base_fn_id + local_id));
        }
        self.functions.extend(program.functions);

        let frames = vec![CallFrame {
            fn_id: None,
            ip: 0,
            locals: vec![Value::Void; program.script_locals],
            stack_base: self.stack.len(),
        }];
        let res = self.exec_loop(&program.script, base_fn_id, frames, stdout);
        Self::finish_stop(res)
    }

    /// Call a registered global Ochre function by name (used by `ochre test`).
    pub fn call_by_name(
        &mut self,
        name: &str,
        args: Vec<Value>,
        stdout: &mut dyn Write,
    ) -> Result<VmOutcome, Diagnostic> {
        let fn_id = match self.globals.get(name) {
            Some(Value::Fn(id)) => *id,
            _ => {
                return Err(Diagnostic::error(
                    format!("function `{name}` not found"),
                    Span::default(),
                ))
            }
        };
        self.call_fn_id(fn_id, args, stdout)
    }

    /// Call a compiled function by its global function ID.
    pub fn call_fn_id(
        &mut self,
        fn_id: usize,
        args: Vec<Value>,
        stdout: &mut dyn Write,
    ) -> Result<VmOutcome, Diagnostic> {
        let res = self.call_fn_id_inner(fn_id, args, stdout);
        Self::finish_stop(res)
    }

    fn call_fn_id_inner(
        &mut self,
        fn_id: usize,
        args: Vec<Value>,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        let f = &self.functions[fn_id];
        if f.arity != args.len() {
            return Err(Diagnostic::error(
                format!(
                    "function `{}` expects {} argument(s), got {}",
                    f.name,
                    f.arity,
                    args.len()
                ),
                Span::default(),
            )
            .into());
        }
        let mut locals = vec![Value::Void; f.num_locals];
        for (i, a) in args.into_iter().enumerate() {
            locals[i] = a;
        }
        let frames = vec![CallFrame {
            fn_id: Some(fn_id),
            ip: 0,
            locals,
            stack_base: self.stack.len(),
        }];
        let empty = Chunk::default();
        self.exec_loop(&empty, 0, frames, stdout)
    }

    /// Centralized frame exit: restores the operand stack to `frame.stack_base`
    /// (discarding any pending temporaries from nested early returns or `?`),
    /// and either returns the final value or pushes it onto the caller's stack.
    fn exit_frame(&mut self, frames: &mut Vec<CallFrame>, ret: Value) -> Option<Value> {
        let frame = frames.pop().expect("call frame stack underflow");
        debug_assert!(
            self.stack.len() >= frame.stack_base,
            "operand stack underflow below frame stack_base ({} < {})",
            self.stack.len(),
            frame.stack_base
        );
        self.stack.truncate(frame.stack_base);
        if frames.is_empty() {
            Some(ret)
        } else {
            self.stack.push(ret);
            None
        }
    }

    fn exec_loop(
        &mut self,
        script_chunk: &Chunk,
        base_fn_id: usize,
        frames: Vec<CallFrame>,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        let entry_stack_base = frames
            .first()
            .map(|f| f.stack_base)
            .unwrap_or(self.stack.len());
        let res = self.exec_loop_inner(script_chunk, base_fn_id, frames, stdout);
        if res.is_err() {
            self.stack.truncate(entry_stack_base);
        }
        res
    }

    fn exec_loop_inner(
        &mut self,
        script_chunk: &Chunk,
        base_fn_id: usize,
        mut frames: Vec<CallFrame>,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        if self.ctx.is_cancelled() {
            return Err(ExecStop::Cancelled);
        }
        loop {
            let (op, span) = {
                let frame = frames.last_mut().unwrap();
                let chunk = match frame.fn_id {
                    None => script_chunk,
                    Some(id) => &self.functions[id].chunk,
                };
                if frame.ip >= chunk.code.len() {
                    let stack_base = frame.stack_base;
                    let ret = if self.stack.len() > stack_base {
                        self.stack.pop().unwrap()
                    } else {
                        Value::Void
                    };
                    if let Some(final_val) = self.exit_frame(&mut frames, ret) {
                        return Ok(final_val);
                    }
                    continue;
                }
                let ip = frame.ip;
                frame.ip += 1;
                (chunk.code[ip].clone(), chunk.spans[ip])
            };

            match op {
                Op::Const(idx) => {
                    let frame = frames.last().unwrap();
                    let chunk = match frame.fn_id {
                        None => script_chunk,
                        Some(id) => &self.functions[id].chunk,
                    };
                    self.stack.push(chunk.constants[idx].clone());
                }
                Op::Void => self.stack.push(Value::Void),
                Op::Pop => {
                    self.stack.pop();
                }
                Op::Dup => {
                    let top = self.stack.last().cloned().unwrap_or(Value::Void);
                    self.stack.push(top);
                }
                Op::GetLocal(slot) => {
                    let v = frames.last().unwrap().locals[slot].clone();
                    self.stack.push(v);
                }
                Op::SetLocal(slot) => {
                    let v = self.pop(span)?;
                    frames.last_mut().unwrap().locals[slot] = v;
                }
                Op::GetGlobal(name) => {
                    let v = self
                        .globals
                        .get(&name)
                        .cloned()
                        .ok_or_else(|| {
                            Diagnostic::error(format!("undefined variable `{name}`"), span)
                        })?;
                    self.stack.push(v);
                }
                Op::SetGlobal(name) => {
                    let v = self.pop(span)?;
                    self.globals.insert(name, v);
                }
                Op::Add => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    let res = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => Value::Int(x.wrapping_add(y)),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x + y),
                        (Value::Str(x), Value::Str(y)) => Value::Str(Arc::new(format!("{x}{y}"))),
                        (x, y) => {
                            return Err(ExecStop::error(
                                format!("cannot add `{}` and `{}`", x.type_name(), y.type_name()),
                                span,
                            ))
                        }
                    };
                    self.stack.push(res);
                }
                Op::Sub => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    let res = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => Value::Int(x.wrapping_sub(y)),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x - y),
                        (x, y) => {
                            return Err(ExecStop::error(
                                format!(
                                    "cannot subtract `{}` and `{}`",
                                    x.type_name(),
                                    y.type_name()
                                ),
                                span,
                            ))
                        }
                    };
                    self.stack.push(res);
                }
                Op::Mul => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    let res = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => Value::Int(x.wrapping_mul(y)),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x * y),
                        (x, y) => {
                            return Err(ExecStop::error(
                                format!(
                                    "cannot multiply `{}` and `{}`",
                                    x.type_name(),
                                    y.type_name()
                                ),
                                span,
                            ))
                        }
                    };
                    self.stack.push(res);
                }
                Op::Div => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    let res = match (a, b) {
                        (Value::Int(_), Value::Int(0)) => {
                            return Err(ExecStop::error("integer division by zero", span))
                        }
                        (Value::Int(i64::MIN), Value::Int(-1)) => {
                            return Err(ExecStop::error("integer division overflow", span))
                        }
                        (Value::Int(x), Value::Int(y)) => Value::Int(x / y),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x / y),
                        (x, y) => {
                            return Err(ExecStop::error(
                                format!(
                                    "cannot divide `{}` and `{}`",
                                    x.type_name(),
                                    y.type_name()
                                ),
                                span,
                            ))
                        }
                    };
                    self.stack.push(res);
                }
                Op::Mod => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    let res = match (a, b) {
                        (Value::Int(_), Value::Int(0)) => {
                            return Err(ExecStop::error("modulo by zero", span))
                        }
                        (Value::Int(i64::MIN), Value::Int(-1)) => {
                            return Err(ExecStop::error("integer remainder overflow", span))
                        }
                        (Value::Int(x), Value::Int(y)) => Value::Int(x % y),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x % y),
                        (x, y) => {
                            return Err(ExecStop::error(
                                format!(
                                    "cannot apply `%` to `{}` and `{}`",
                                    x.type_name(),
                                    y.type_name()
                                ),
                                span,
                            ))
                        }
                    };
                    self.stack.push(res);
                }
                Op::Neg => {
                    let v = self.pop(span)?;
                    let res = match v {
                        Value::Int(x) => Value::Int(x.wrapping_neg()),
                        Value::Float(x) => Value::Float(-x),
                        other => {
                            return Err(ExecStop::error(
                                format!("cannot negate `{}`", other.type_name()),
                                span,
                            ))
                        }
                    };
                    self.stack.push(res);
                }
                Op::Not => {
                    let v = self.pop(span)?;
                    match v {
                        Value::Bool(b) => self.stack.push(Value::Bool(!b)),
                        other => {
                            return Err(ExecStop::error(
                                format!("cannot apply `!` to `{}`", other.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::Eq | Op::AssertEq => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    let equal = a == b;
                    // Only enrich a real builtin assertion. A local binding named
                    // assert still receives the comparison as an ordinary Bool.
                    if !equal && matches!(op, Op::AssertEq)
                        && matches!(self.stack.last(), Some(Value::NativeFn(n)) if n == "assert")
                    {
                        return Err(ExecStop::error(
                            format!("assertion failed: expected {b}, received {a}"), span,
                        ));
                    }
                    self.stack.push(Value::Bool(equal));
                }
                Op::Neq => {
                    let b = self.pop(span)?;
                    let a = self.pop(span)?;
                    self.stack.push(Value::Bool(a != b));
                }
                Op::Lt => self.compare(span, |o| o.is_lt())?,
                Op::LtEq => self.compare(span, |o| o.is_le())?,
                Op::Gt => self.compare(span, |o| o.is_gt())?,
                Op::GtEq => self.compare(span, |o| o.is_ge())?,
                Op::Concat(n) => {
                    let start = self.stack.len().saturating_sub(n);
                    let mut out = String::new();
                    for v in self.stack.drain(start..) {
                        out.push_str(&v.to_string());
                    }
                    self.stack.push(Value::Str(Arc::new(out)));
                }
                Op::MakeRange => {
                    let end = self.pop(span)?;
                    let start = self.pop(span)?;
                    match (start, end) {
                        (Value::Int(a), Value::Int(b)) => self.stack.push(Value::Range(a, b)),
                        _ => return Err(ExecStop::error("range bounds must be Int", span)),
                    }
                }
                Op::MakeList(n) => {
                    let start = self.stack.len().saturating_sub(n);
                    let elems: Vec<Value> = self.stack.drain(start..).collect();
                    self.stack.push(Value::List(Arc::new(elems)));
                }
                Op::MakeMap(n) => {
                    let start = self.stack.len().saturating_sub(n * 2);
                    let flat: Vec<Value> = self.stack.drain(start..).collect();
                    let mut map = BTreeMap::new();
                    for pair in flat.chunks_exact(2) {
                        let k = pair[0]
                            .as_key()
                            .map_err(|m| Diagnostic::error(m, span))?;
                        map.insert(k, pair[1].clone());
                    }
                    self.stack.push(Value::Map(Arc::new(map)));
                }
                Op::DefineDefaults(name, names) => {
                    let start = self.stack.len().saturating_sub(names.len());
                    let fields = names.into_iter().zip(self.stack.drain(start..)).collect();
                    self.defaults.insert(name, fields);
                }
                Op::MakeStruct(name, field_names) => {
                    let start = self.stack.len().saturating_sub(field_names.len());
                    // Clone the template using Value's copy-on-write collection semantics.
                    let mut fields = self.defaults.get(&name).cloned().unwrap_or_default();
                    fields.extend(field_names.into_iter().zip(self.stack.drain(start..)));
                    self.stack
                        .push(Value::Struct(Arc::new(StructVal { name, fields })));
                }
                Op::MakeEnum(enum_name, variant, arity) => {
                    let start = self.stack.len().saturating_sub(arity);
                    let fields: Vec<Value> = self.stack.drain(start..).collect();
                    self.stack.push(Value::Enum(Arc::new(EnumVal {
                        enum_name,
                        variant,
                        fields,
                    })));
                }
                Op::MakeSome => {
                    let v = self.pop(span)?;
                    self.stack.push(Value::Option(Some(Box::new(v))));
                }
                Op::MakeNone => self.stack.push(Value::Option(None)),
                Op::MakeOk => {
                    let v = self.pop(span)?;
                    self.stack.push(Value::Result(Ok(Box::new(v))));
                }
                Op::MakeErr => {
                    let v = self.pop(span)?;
                    self.stack.push(Value::Result(Err(Box::new(v))));
                }
                Op::GetField(field) => {
                    let obj = self.pop(span)?;
                    match obj {
                        Value::Struct(s) => {
                            let v = s.fields.get(&field).cloned().ok_or_else(|| {
                                Diagnostic::error(
                                    format!("struct `{}` has no field `{field}`", s.name),
                                    span,
                                )
                            })?;
                            self.stack.push(v);
                        }
                        other => {
                            return Err(ExecStop::error(
                                format!(
                                    "cannot access field `{field}` on `{}`",
                                    other.type_name()
                                ),
                                span,
                            ))
                        }
                    }
                }
                Op::SetField(field) => {
                    let val = self.pop(span)?;
                    let obj = self.pop(span)?;
                    match obj {
                        Value::Struct(mut s) => {
                            Arc::make_mut(&mut s).fields.insert(field, val);
                            self.stack.push(Value::Struct(s));
                        }
                        other => {
                            return Err(ExecStop::error(
                                format!("cannot set field `{field}` on `{}`", other.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::GetIndex => {
                    let idx = self.pop(span)?;
                    let obj = self.pop(span)?;
                    match (obj, idx) {
                        (Value::List(l), Value::Int(i)) => {
                            let v = l.get(i as usize).cloned().ok_or_else(|| {
                                Diagnostic::error(
                                    format!("list index {i} out of bounds (len {})", l.len()),
                                    span,
                                )
                            })?;
                            self.stack.push(v);
                        }
                        (Value::Map(m), k) => {
                            let key = k.as_key().map_err(|e| Diagnostic::error(e, span))?;
                            let opt = m.get(&key).cloned().map(Box::new);
                            self.stack.push(Value::Option(opt));
                        }
                        (o, _) => {
                            return Err(ExecStop::error(
                                format!("cannot index into `{}`", o.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::SetIndex => {
                    let val = self.pop(span)?;
                    let idx = self.pop(span)?;
                    let obj = self.pop(span)?;
                    match (obj, idx) {
                        (Value::List(mut l), Value::Int(i)) => {
                            let list = Arc::make_mut(&mut l);
                            if i < 0 || (i as usize) >= list.len() {
                                return Err(ExecStop::error(
                                    format!("list index {i} out of bounds (len {})", list.len()),
                                    span,
                                ));
                            }
                            list[i as usize] = val;
                            self.stack.push(Value::List(l));
                        }
                        (Value::Map(mut m), k) => {
                            let key = k.as_key().map_err(|e| Diagnostic::error(e, span))?;
                            Arc::make_mut(&mut m).insert(key, val);
                            self.stack.push(Value::Map(m));
                        }
                        (o, _) => {
                            return Err(ExecStop::error(
                                format!("cannot index-assign into `{}`", o.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::TryUnwrap => {
                    let v = self.pop(span)?;
                    match v {
                        Value::Option(Some(inner)) | Value::Result(Ok(inner)) => {
                            self.stack.push(*inner);
                        }
                        err @ (Value::Option(None) | Value::Result(Err(_))) => {
                            if let Some(final_val) = self.exit_frame(&mut frames, err) {
                                return Ok(final_val);
                            }
                        }
                        other => {
                            return Err(ExecStop::error(
                                format!(
                                    "`?` requires Option or Result, found `{}`",
                                    other.type_name()
                                ),
                                span,
                            ))
                        }
                    }
                }
                Op::CoalesceJump(target) => {
                    let v = self.pop(span)?;
                    match v {
                        Value::Option(Some(inner)) | Value::Result(Ok(inner)) => {
                            self.stack.push(*inner);
                            frames.last_mut().unwrap().ip = target;
                        }
                        Value::Option(None) | Value::Result(Err(_)) => {}
                        other => {
                            return Err(ExecStop::error(
                                format!(
                                    "`??` requires Option or Result, found `{}`",
                                    other.type_name()
                                ),
                                span,
                            ))
                        }
                    }
                }
                Op::MatchNone => {
                    let v = self.pop(span)?;
                    self.stack
                        .push(Value::Bool(matches!(v, Value::Option(None))));
                }
                Op::MatchSome => {
                    let v = self.pop(span)?;
                    if let Value::Option(Some(inner)) = v {
                        self.stack.push(*inner);
                        self.stack.push(Value::Bool(true));
                    } else {
                        self.stack.push(Value::Bool(false));
                    }
                }
                Op::MatchOk => {
                    let v = self.pop(span)?;
                    if let Value::Result(Ok(inner)) = v {
                        self.stack.push(*inner);
                        self.stack.push(Value::Bool(true));
                    } else {
                        self.stack.push(Value::Bool(false));
                    }
                }
                Op::MatchErr => {
                    let v = self.pop(span)?;
                    if let Value::Result(Err(inner)) = v {
                        self.stack.push(*inner);
                        self.stack.push(Value::Bool(true));
                    } else {
                        self.stack.push(Value::Bool(false));
                    }
                }
                Op::MatchEnum(ename, variant, arity) => {
                    let v = self.pop(span)?;
                    if let Value::Enum(e) = v {
                        if e.enum_name == ename && e.variant == variant && e.fields.len() == arity {
                            for f in &e.fields {
                                self.stack.push(f.clone());
                            }
                            self.stack.push(Value::Bool(true));
                        } else {
                            self.stack.push(Value::Bool(false));
                        }
                    } else {
                        self.stack.push(Value::Bool(false));
                    }
                }
                Op::IterIntoList => {
                    let v = self.pop(span)?;
                    match v {
                        Value::List(_) => self.stack.push(v),
                        Value::Range(a, b) => {
                            let elems: Vec<Value> = (a..b).map(Value::Int).collect();
                            self.stack.push(Value::List(Arc::new(elems)));
                        }
                        other => {
                            return Err(ExecStop::error(
                                format!("cannot iterate over `{}`", other.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::ListLen => {
                    let v = self.pop(span)?;
                    match v {
                        Value::List(l) => self.stack.push(Value::Int(l.len() as i64)),
                        other => {
                            return Err(ExecStop::error(
                                format!("expected List, found `{}`", other.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::Jump(target) => {
                    if self.ctx.is_cancelled() {
                        return Err(ExecStop::Cancelled);
                    }
                    frames.last_mut().unwrap().ip = target;
                }
                Op::JumpIfFalse(target) => {
                    if self.ctx.is_cancelled() {
                        return Err(ExecStop::Cancelled);
                    }
                    let v = self.pop(span)?;
                    match v {
                        Value::Bool(false) => frames.last_mut().unwrap().ip = target,
                        Value::Bool(true) => {}
                        other => {
                            return Err(ExecStop::error(
                                format!("condition must be Bool, found `{}`", other.type_name()),
                                span,
                            ))
                        }
                    }
                }
                Op::MakeClosure(local_fn_id, capture_count) => {
                    let start = self.stack.len().saturating_sub(capture_count);
                    let captures: Vec<Value> = self.stack.drain(start..).collect();
                    self.stack.push(Value::Closure {
                        fn_id: base_fn_id + local_fn_id,
                        captures: Arc::new(captures),
                    });
                }
                Op::CallMethod(method_name, argc) => {
                    if self.ctx.is_cancelled() {
                        return Err(ExecStop::Cancelled);
                    }
                    let args_start = self.stack.len().saturating_sub(argc);
                    let mut args: Vec<Value> = self.stack.drain(args_start..).collect();
                    let receiver = self.pop(span)?;
                    match &receiver {
                        Value::List(_) | Value::Map(_) => {
                            args.insert(0, receiver);
                            let result = self.collection_method(&method_name, args, span, stdout)?;
                            self.stack.push(result);
                        }
                        Value::Str(text) => {
                            let result = match (method_name.as_str(), args.as_slice()) {
                                ("upper", []) => Value::Str(Arc::new(text.to_uppercase())),
                                ("lower", []) => Value::Str(Arc::new(text.to_lowercase())),
                                ("is_empty", []) => Value::Bool(text.is_empty()),
                                ("replace", [Value::Str(from), Value::Str(to)]) => {
                                    Value::Str(Arc::new(text.replace(from.as_str(), to.as_str())))
                                }
                                ("trim" | "len", []) | ("contains" | "split" | "split_once"
                                    | "starts_with" | "ends_with" | "strip_prefix" | "strip_suffix", [_])
                                | ("slice", [_, _]) => {
                                    args.insert(0, receiver);
                                    self.call_native_builtin(&method_name, args, span, stdout)?
                                }
                                _ => return Err(ExecStop::error(
                                    format!("invalid string method call `{method_name}`"), span,
                                )),
                            };
                            self.stack.push(result);
                        }
                        Value::Struct(s) => {
                            let mangled = format!("{}::{method_name}", s.name);
                            let fn_id = match self.globals.get(&mangled) {
                                Some(Value::Fn(id)) => *id,
                                _ => {
                                    return Err(ExecStop::error(
                                        format!("struct `{}` has no method `{method_name}`", s.name),
                                        span,
                                    ))
                                }
                            };
                            args.insert(0, receiver);
                            let f = &self.functions[fn_id];
                            if f.arity != args.len() {
                                return Err(ExecStop::error(
                                    format!(
                                        "method `{mangled}` expects {} argument(s), got {}",
                                        f.arity.saturating_sub(1),
                                        args.len().saturating_sub(1)
                                    ),
                                    span,
                                ));
                            }
                            let mut locals = vec![Value::Void; f.num_locals];
                            for (i, a) in args.into_iter().enumerate() {
                                locals[i] = a;
                            }
                            frames.push(CallFrame {
                                fn_id: Some(fn_id),
                                ip: 0,
                                locals,
                                stack_base: self.stack.len(),
                            });
                        }
                        other => {
                            return Err(ExecStop::error(
                                format!(
                                    "cannot call method `{method_name}` on `{}`",
                                    other.type_name()
                                ),
                                span,
                            ))
                        }
                    }
                }
                Op::Spawn(local_fn_id, argc) => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = (local_fn_id, argc);
                        return Err(ExecStop::error(
                            "`spawn` requires native threads (install the Ochre CLI to run parallel tasks)",
                            span,
                        ));
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        if self.ctx.is_cancelled() {
                            return Err(ExecStop::Cancelled);
                        }
                        let args_start = self.stack.len().saturating_sub(argc);
                        let args: Vec<Value> = self.stack.drain(args_start..).collect();
                        let mut child_vm = self.spawn_child();
                        let target_fn_id = base_fn_id + local_fn_id;
                        let task_handle = self
                            .ctx
                            .spawn_task(move || {
                                let mut out = std::io::stdout();
                                match child_vm.call_fn_id_inner(target_fn_id, args, &mut out) {
                                    Ok(v) => TaskOutcome::Value(v),
                                    Err(ExecStop::Cancelled) => TaskOutcome::Cancelled,
                                    Err(ExecStop::Exit(_)) => TaskOutcome::Error(Diagnostic::error(
                                        "`exit` cannot be called inside a spawned task or HTTP handler",
                                        span,
                                    )),
                                    Err(ExecStop::Error(diag)) => TaskOutcome::Error(diag),
                                }
                            })
                            .map_err(|()| ExecStop::Cancelled)?;
                        self.stack.push(Value::Task(task_handle));
                    }
                }
                Op::Call(argc) => {
                    if self.ctx.is_cancelled() {
                        return Err(ExecStop::Cancelled);
                    }
                    let args_start = self.stack.len().saturating_sub(argc);
                    let args: Vec<Value> = self.stack.drain(args_start..).collect();
                    let callee = self.pop(span)?;
                    match callee {
                        Value::Fn(fn_id) => {
                            let f = &self.functions[fn_id];
                            if f.arity != argc {
                                return Err(ExecStop::error(
                                    format!(
                                        "function `{}` expects {} argument(s), got {argc}",
                                        f.name, f.arity
                                    ),
                                    span,
                                ));
                            }
                            let mut locals = vec![Value::Void; f.num_locals];
                            for (i, a) in args.into_iter().enumerate() {
                                locals[i] = a;
                            }
                            frames.push(CallFrame {
                                fn_id: Some(fn_id),
                                ip: 0,
                                locals,
                                stack_base: self.stack.len(),
                            });
                        }
                        Value::Closure { fn_id, captures } => {
                            let f = &self.functions[fn_id];
                            let total_args = captures.len() + argc;
                            if f.arity != total_args {
                                return Err(ExecStop::error(
                                    format!(
                                        "closure expects {} argument(s), got {argc}",
                                        f.arity.saturating_sub(captures.len())
                                    ),
                                    span,
                                ));
                            }
                            let mut locals = vec![Value::Void; f.num_locals];
                            for (i, c) in captures.iter().enumerate() {
                                locals[i] = c.clone();
                            }
                            for (i, a) in args.into_iter().enumerate() {
                                locals[captures.len() + i] = a;
                            }
                            frames.push(CallFrame {
                                fn_id: Some(fn_id),
                                ip: 0,
                                locals,
                                stack_base: self.stack.len(),
                            });
                        }
                        Value::NativeFn(name) => {
                            let res = self.call_native_builtin(&name, args, span, stdout)?;
                            self.stack.push(res);
                        }
                        other => {
                            return Err(Diagnostic::error(
                                format!("cannot call value of type `{}`", other.type_name()),
                                span,
                            )
                            .into())
                        }
                    }
                }
                Op::Return => {
                    let ret = self.pop(span)?;
                    if let Some(final_val) = self.exit_frame(&mut frames, ret) {
                        return Ok(final_val);
                    }
                }
            }
        }
    }

    fn call_native_builtin(
        &mut self,
        name: &str,
        args: Vec<Value>,
        span: Span,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        match name {
            "join" => match args.first() {
                Some(Value::Task(handle)) => match handle.join_cancellable(&self.ctx, span) {
                    Ok(val) => Ok(val),
                    Err(JoinStop::Cancelled) => Err(ExecStop::Cancelled),
                    Err(JoinStop::Error(diag)) => Err(ExecStop::Error(diag)),
                },
                Some(other) => Err(Diagnostic::error(
                    format!("`join` expects Task, found `{}`", other.type_name()),
                    span,
                )
                .into()),
                None => Err(Diagnostic::error("`join` expects 1 argument", span).into()),
            },
            "recv" => match args.first() {
                Some(Value::Channel(ch)) => match ch.recv_cancellable(&self.ctx) {
                    Ok(opt) => Ok(Value::Option(opt.map(Box::new))),
                    Err(RecvStop::Cancelled) => Err(ExecStop::Cancelled),
                    Err(RecvStop::Error(msg)) => Err(ExecStop::error(msg, span)),
                },
                _ => Err(ExecStop::error("`recv` expects 1 Channel argument", span)),
            },
            "sleep" => match args.first() {
                Some(Value::Int(ms)) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        if *ms > 0 {
                            if !self
                                .ctx
                                .sleep_cancellable(Duration::from_millis(*ms as u64))
                            {
                                return Err(ExecStop::Cancelled);
                            }
                        } else if self.ctx.is_cancelled() {
                            return Err(ExecStop::Cancelled);
                        }
                        Ok(Value::Void)
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = ms;
                        Err(ExecStop::error(
                            "`sleep` is not supported in WebAssembly (use the native Ochre CLI)",
                            span,
                        ))
                    }
                }
                _ => Err(ExecStop::error("`sleep` expects Int milliseconds", span)),
            },
            "exit" => {
                if args.len() != 1 {
                    return Err(Diagnostic::error(
                        format!("`exit` expects 1 argument, got {}", args.len()),
                        span,
                    )
                    .into());
                }
                if !self.allow_exit {
                    return Err(Diagnostic::error(
                        "`exit` cannot be called inside a spawned task or HTTP handler",
                        span,
                    )
                    .into());
                }
                let code = match &args[0] {
                    Value::Int(c) if (0..=255).contains(c) => *c as u8,
                    Value::Int(c) => {
                        return Err(Diagnostic::error(
                            format!("`exit` code must be in 0..=255, got {c}"),
                            span,
                        )
                        .into());
                    }
                    other => {
                        return Err(Diagnostic::error(
                            format!("`exit` expects Int, found `{}`", other.type_name()),
                            span,
                        )
                        .into());
                    }
                };
                Err(ExecStop::Exit(code))
            }
            "eprintln" => {
                if args.len() > 1 {
                    return Err(Diagnostic::error(
                        format!(
                            "`eprintln` expects 0 or 1 argument(s), got {}",
                            args.len()
                        ),
                        span,
                    )
                    .into());
                }
                self.write_stderr_line(args.first())
                    .map_err(|m| Diagnostic::error(m, span))?;
                Ok(Value::Void)
            }
            "args" => {
                if !args.is_empty() {
                    return Err(Diagnostic::error(
                        format!("`args` expects 0 arguments, got {}", args.len()),
                        span,
                    )
                    .into());
                }
                let list = self
                    .script_args
                    .iter()
                    .map(|s| Value::Str(Arc::new(s.clone())))
                    .collect();
                Ok(Value::List(Arc::new(list)))
            }
            "http_serve" => Ok(self.run_http_serve(args, span)?),
            "map" => self.run_map(args, span, stdout),
            "filter" => self.run_filter(args, span, stdout),
            "reduce" => self.run_reduce(args, span, stdout),
            _ => call_native(name, args, stdout)
                .map_err(|m| ExecStop::Error(Diagnostic::error(m, span))),
        }
    }

    fn run_http_serve(&self, args: Vec<Value>, span: Span) -> Result<Value, Diagnostic> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = args;
            return Err(Diagnostic::error(
                "`http_serve` requires a native socket (install the Ochre CLI to run HTTP servers)",
                span,
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let port = match args.first() {
                Some(Value::Int(p)) if *p > 0 && *p <= 65535 => *p as u16,
                _ => {
                    return Err(Diagnostic::error(
                        "`http_serve` expects a valid port Int (1..65535)",
                        span,
                    ))
                }
            };
            let handler = match args.get(1) {
                Some(h @ Value::Fn(id)) => {
                    let arity = self.functions[*id].arity;
                    if arity != 1 {
                        return Err(Diagnostic::error(
                            format!(
                                "`http_serve` handler must accept 1 argument (request), found {arity}"
                            ),
                            span,
                        ));
                    }
                    h.clone()
                }
                Some(h @ Value::Closure { fn_id, captures }) => {
                    let arity = self.functions[*fn_id].arity.saturating_sub(captures.len());
                    if arity != 1 {
                        return Err(Diagnostic::error(
                            format!(
                                "`http_serve` handler must accept 1 argument (request), found {arity}"
                            ),
                            span,
                        ));
                    }
                    h.clone()
                }
                _ => {
                    return Err(Diagnostic::error(
                        "`http_serve` expects a handler function as its second argument",
                        span,
                    ))
                }
            };

            let listener = match TcpListener::bind(("127.0.0.1", port)) {
                Ok(l) => l,
                Err(e) => {
                    return Ok(Value::Result(Err(Box::new(Value::Str(Arc::new(
                        e.to_string(),
                    ))))))
                }
            };

            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    continue;
                };
                let mut child_vm = self.spawn_child();
                let handler_clone = handler.clone();
                std::thread::spawn(move || {
                    handle_http_connection(stream, &mut child_vm, handler_clone);
                });
            }

            Ok(Value::Result(Ok(Box::new(Value::Void))))
        }
    }

    fn call_callable(
        &mut self,
        callee: &Value,
        args: Vec<Value>,
        span: Span,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        match callee {
            Value::Fn(fn_id) => self.call_fn_id_inner(*fn_id, args, stdout),
            Value::Closure { fn_id, captures } => {
                let mut full_args = Vec::with_capacity(captures.len() + args.len());
                full_args.extend(captures.iter().cloned());
                full_args.extend(args);
                self.call_fn_id_inner(*fn_id, full_args, stdout)
            }
            Value::NativeFn(name) => self.call_native_builtin(name, args, span, stdout),
            other => Err(Diagnostic::error(
                format!("expected callable, found `{}`", other.type_name()),
                span,
            )
            .into()),
        }
    }

    fn collection_method(
        &mut self,
        name: &str,
        args: Vec<Value>,
        span: Span,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        if name == "join" {
            return self.call_native_builtin("join_strings", args, span, stdout);
        }
        if matches!(name, "map" | "filter" | "reduce" | "push" | "contains" | "len") {
            return self.call_native_builtin(name, args, span, stdout);
        }
        if let [Value::Map(map)] = args.as_slice() {
            if name == "is_empty" { return Ok(Value::Bool(map.is_empty())); }
        }
        let Some(Value::List(list)) = args.first() else {
            return Err(ExecStop::error(format!("invalid collection method `{name}`"), span));
        };
        if let [_, callback] = args.as_slice() {
            if matches!(name, "find" | "all" | "any") {
                for item in list.iter() {
                    if self.ctx.is_cancelled() { return Err(ExecStop::Cancelled); }
                    let result = self.call_callable(callback, vec![item.clone()], span, stdout)?;
                    let Value::Bool(hit) = result else {
                        return Err(ExecStop::error(format!("`{name}` predicate must return Bool"), span));
                    };
                    if name == "find" && hit {
                        return Ok(Value::Option(Some(Box::new(item.clone()))));
                    }
                    if (name == "all" && !hit) || (name == "any" && hit) {
                        return Ok(Value::Bool(hit));
                    }
                }
                return Ok(if name == "find" { Value::Option(None) } else { Value::Bool(name == "all") });
            }
        }
        if args.len() != 1 {
            return Err(ExecStop::error(format!("invalid arguments to `{name}`"), span));
        }
        crate::collections::list_method(name, list, &self.ctx)
            .map_err(|message| ExecStop::error(message, span))
    }

    fn run_map(
        &mut self,
        args: Vec<Value>,
        span: Span,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        if args.len() != 2 {
            return Err(Diagnostic::error("`map` expects (List, Fn)", span).into());
        }
        let list = match &args[0] {
            Value::List(l) => l.clone(),
            other => {
                return Err(Diagnostic::error(
                    format!("`map` expects List, found `{}`", other.type_name()),
                    span,
                )
                .into())
            }
        };
        let func = args[1].clone();
        let mut out = Vec::with_capacity(list.len());
        for item in list.iter() {
            if self.ctx.is_cancelled() {
                return Err(ExecStop::Cancelled);
            }
            out.push(self.call_callable(&func, vec![item.clone()], span, stdout)?);
        }
        Ok(Value::List(Arc::new(out)))
    }

    fn run_filter(
        &mut self,
        args: Vec<Value>,
        span: Span,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        if args.len() != 2 {
            return Err(Diagnostic::error("`filter` expects (List, Fn)", span).into());
        }
        let list = match &args[0] {
            Value::List(l) => l.clone(),
            other => {
                return Err(Diagnostic::error(
                    format!("`filter` expects List, found `{}`", other.type_name()),
                    span,
                )
                .into())
            }
        };
        let func = args[1].clone();
        let mut out = Vec::new();
        for item in list.iter() {
            if self.ctx.is_cancelled() {
                return Err(ExecStop::Cancelled);
            }
            let keep = self.call_callable(&func, vec![item.clone()], span, stdout)?;
            match keep {
                Value::Bool(true) => out.push(item.clone()),
                Value::Bool(false) => {}
                other => {
                    return Err(Diagnostic::error(
                        format!(
                            "`filter` predicate must return Bool, found `{}`",
                            other.type_name()
                        ),
                        span,
                    )
                    .into())
                }
            }
        }
        Ok(Value::List(Arc::new(out)))
    }

    fn run_reduce(
        &mut self,
        args: Vec<Value>,
        span: Span,
        stdout: &mut dyn Write,
    ) -> Result<Value, ExecStop> {
        if args.len() != 3 {
            return Err(Diagnostic::error("`reduce` expects (List, init, Fn)", span).into());
        }
        let list = match &args[0] {
            Value::List(l) => l.clone(),
            other => {
                return Err(Diagnostic::error(
                    format!("`reduce` expects List, found `{}`", other.type_name()),
                    span,
                )
                .into())
            }
        };
        let mut acc = args[1].clone();
        let func = args[2].clone();
        for item in list.iter() {
            if self.ctx.is_cancelled() {
                return Err(ExecStop::Cancelled);
            }
            acc = self.call_callable(&func, vec![acc, item.clone()], span, stdout)?;
        }
        Ok(acc)
    }

    fn pop(&mut self, span: Span) -> Result<Value, Diagnostic> {
        self.stack
            .pop()
            .ok_or_else(|| Diagnostic::error("VM stack underflow", span))
    }

    fn compare(
        &mut self,
        span: Span,
        pred: impl FnOnce(std::cmp::Ordering) -> bool,
    ) -> Result<(), Diagnostic> {
        let b = self.pop(span)?;
        let a = self.pop(span)?;
        let result = match (a, b) {
            (Value::Int(x), Value::Int(y)) => pred(x.cmp(&y)),
            // IEEE 754: any ordered comparison involving NaN evaluates to false.
            (Value::Float(x), Value::Float(y)) => x.partial_cmp(&y).map(pred).unwrap_or(false),
            (Value::Str(x), Value::Str(y)) => pred(x.cmp(&y)),
            (x, y) => {
                return Err(Diagnostic::error(
                    format!("cannot compare `{}` and `{}`", x.type_name(), y.type_name()),
                    span,
                ))
            }
        };
        self.stack.push(Value::Bool(result));
        Ok(())
    }
}

/// Return the standard HTTP/1.1 reason phrase for a final response status code.
/// Unknown codes return an empty string (valid per RFC 9112) rather than a misleading "OK".
pub fn http_reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// Parse and validate an HTTP final response status code from an Ochre response map.
/// Accepts `Int` or numeric `Str` in the final-response range `200..=599`.
/// Informational (`1xx`) and out-of-range/non-numeric values are rejected.
fn parse_http_status(val: Option<&Value>) -> Result<u16, String> {
    let Some(v) = val else {
        return Ok(200);
    };
    let code = match v {
        Value::Int(n) => *n,
        Value::Str(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("invalid HTTP status string `{s}`"))?,
        other => {
            return Err(format!(
                "invalid HTTP status type `{}` (expected Int or numeric Str)",
                other.type_name()
            ))
        }
    };
    if !(200..=599).contains(&code) {
        return Err(format!(
            "HTTP response status `{code}` is outside the supported final-response range 200..=599"
        ));
    }
    Ok(code as u16)
}

/// Build an HTTP/1.1 wire response from a handler result (defaults to `"GET"`).
pub fn format_http_response(result: Result<Value, Diagnostic>) -> String {
    format_http_response_for_method(result, "GET")
}

/// Build an HTTP/1.1 wire response from a handler result for a specific HTTP method.
/// Never leaks internal runtime errors to HTTP clients; enforces RFC 9110 body-less
/// rules for `204`, `304`, `205`, and case-sensitive `HEAD` requests.
pub fn format_http_response_for_method(result: Result<Value, Diagnostic>, method: &str) -> String {
    let internal_err = || {
        (
            500u16,
            "text/plain; charset=utf-8".to_string(),
            "Internal Server Error".to_string(),
        )
    };

    let (status, content_type, resp_body) = match result {
        Ok(Value::Map(m)) => match parse_http_status(m.get("status")) {
            Ok(st) => {
                let ct = match m.get("content_type") {
                    Some(Value::Str(s)) => (**s).clone(),
                    None => "text/plain; charset=utf-8".to_string(),
                    Some(other) => {
                        eprintln!(
                            "[ochre http] invalid response `content_type` of type `{}` (expected Str)",
                            other.type_name()
                        );
                        return format_http_response_for_method(
                            Err(Diagnostic::error("invalid content_type", Span::default())),
                            method,
                        );
                    }
                };
                let b = match m.get("body") {
                    Some(v) => v.to_string(),
                    None => String::new(),
                };
                (st, ct, b)
            }
            Err(err) => {
                eprintln!("[ochre http] {err}");
                internal_err()
            }
        },
        Ok(other) => {
            eprintln!(
                "[ochre http] invalid handler response of type `{}` (expected Map)",
                other.type_name()
            );
            internal_err()
        }
        Err(diag) => {
            eprintln!("[ochre http] handler error: {}", diag.message);
            internal_err()
        }
    };

    let reason = http_reason_phrase(status);
    let status_line = if reason.is_empty() {
        format!("HTTP/1.1 {status}")
    } else {
        format!("HTTP/1.1 {status} {reason}")
    };

    // RFC 9110: 204 No Content and 304 Not Modified MUST NOT contain a message body.
    if status == 204 || status == 304 {
        return format!("{status_line}\r\nConnection: close\r\n\r\n");
    }

    // RFC 9110 Section 15.3.6: 205 Reset Content MUST NOT contain message content.
    if status == 205 {
        return format!("{status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }

    // RFC 9110 Section 9.3.2: HEAD responses MUST NOT contain a message body,
    // while preserving representation metadata (Content-Type, Content-Length).
    if method == "HEAD" {
        return format!(
            "{status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            resp_body.len()
        );
    }

    format!(
        "{status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
        resp_body.len()
    )
}

fn handle_http_connection(mut stream: TcpStream, vm: &mut Vm, handler: Value) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    let method = parts.first().copied().unwrap_or("GET").to_string();
    let path = parts.get(1).copied().unwrap_or("/").to_string();

    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = String::new();
    if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        if reader.read_exact(&mut buf).is_ok() {
            body = String::from_utf8_lossy(&buf).into_owned();
        }
    }

    let method_for_resp = method.clone();
    let mut req_map = BTreeMap::new();
    req_map.insert("method".into(), Value::Str(Arc::new(method)));
    req_map.insert("path".into(), Value::Str(Arc::new(path)));
    req_map.insert("body".into(), Value::Str(Arc::new(body)));

    let mut out = std::io::stdout();
    let res = match vm.call_callable(
        &handler,
        vec![Value::Map(Arc::new(req_map))],
        Span::default(),
        &mut out,
    ) {
        Ok(v) => Ok(v),
        Err(ExecStop::Exit(_)) => Err(Diagnostic::error(
            "`exit` cannot be called inside a spawned task or HTTP handler",
            Span::default(),
        )),
        Err(ExecStop::Cancelled) => Err(Diagnostic::error("request cancelled", Span::default())),
        Err(ExecStop::Error(d)) => Err(d),
    };
    let response = format_http_response_for_method(res, &method_for_resp);
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}
