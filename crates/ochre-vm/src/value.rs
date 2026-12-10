use ochre_diagnostics::Diagnostic;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

#[derive(Debug, Clone, PartialEq)]
pub struct StructVal {
    pub name: String,
    pub fields: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVal {
    pub enum_name: String,
    pub variant: String,
    pub fields: Vec<Value>,
}

#[derive(Clone)]
pub struct TaskHandle {
    inner: Arc<Mutex<Option<JoinHandle<Result<Value, Diagnostic>>>>>,
}

impl TaskHandle {
    pub fn new(handle: JoinHandle<Result<Value, Diagnostic>>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(handle))),
        }
    }

    pub fn join_diag(&self, join_span: ochre_diagnostics::Span) -> Result<Value, Diagnostic> {
        let handle = self
            .inner
            .lock()
            .map_err(|_| Diagnostic::error("task mutex poisoned", join_span))?
            .take()
            .ok_or_else(|| Diagnostic::error("task was already joined", join_span))?;
        match handle.join() {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(mut diag)) => {
                if diag.help.is_none() {
                    diag = diag.with_help("error originated inside a spawned task");
                }
                Err(diag)
            }
            Err(_) => Err(Diagnostic::error("spawned task panicked", join_span)),
        }
    }

    pub fn join(&self) -> Result<Value, String> {
        self.join_diag(ochre_diagnostics::Span::default())
            .map_err(|d| d.message)
    }

    pub fn try_take_unjoined(&self) -> Option<JoinHandle<Result<Value, Diagnostic>>> {
        self.inner.lock().ok()?.take()
    }
}

impl fmt::Debug for TaskHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<Task>")
    }
}

impl PartialEq for TaskHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

struct ChannelState {
    queue: VecDeque<Value>,
    closed: bool,
}

#[derive(Clone)]
pub struct ChannelHandle {
    inner: Arc<(Mutex<ChannelState>, Condvar)>,
}

impl ChannelHandle {
    pub fn new() -> Self {
        Self {
            inner: Arc::new((
                Mutex::new(ChannelState {
                    queue: VecDeque::new(),
                    closed: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn send(&self, val: Value) -> Result<(), String> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().map_err(|_| "channel mutex poisoned".to_string())?;
        if state.closed {
            return Err("cannot send on closed channel".to_string());
        }
        state.queue.push_back(val);
        cvar.notify_one();
        Ok(())
    }

    pub fn recv(&self) -> Result<Option<Value>, String> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().map_err(|_| "channel mutex poisoned".to_string())?;
        loop {
            if let Some(val) = state.queue.pop_front() {
                return Ok(Some(val));
            }
            if state.closed {
                return Ok(None);
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = cvar;
                return Err(
                    "`recv` cannot block on an empty open channel in WebAssembly (close the channel or use the native Ochre CLI)"
                        .to_string(),
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                state = cvar
                    .wait(state)
                    .map_err(|_| "channel mutex poisoned".to_string())?;
            }
        }
    }

    pub fn close(&self) -> Result<(), String> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().map_err(|_| "channel mutex poisoned".to_string())?;
        state.closed = true;
        cvar.notify_all();
        Ok(())
    }
}

impl Default for ChannelHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for ChannelHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<Channel>")
    }
}

impl PartialEq for ChannelHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// Ochre runtime value with thread-safe Copy-on-Write (`Arc::make_mut`) semantics.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Void,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Arc<String>),
    Range(i64, i64),
    List(Arc<Vec<Value>>),
    Map(Arc<BTreeMap<String, Value>>),
    Struct(Arc<StructVal>),
    Enum(Arc<EnumVal>),
    Option(Option<Box<Value>>),
    Result(Result<Box<Value>, Box<Value>>),
    Task(TaskHandle),
    Channel(ChannelHandle),
    Fn(usize),
    Closure {
        fn_id: usize,
        captures: Arc<Vec<Value>>,
    },
    NativeFn(String),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Void => "Void",
            Value::Int(_) => "Int",
            Value::Float(_) => "Float",
            Value::Bool(_) => "Bool",
            Value::Str(_) => "Str",
            Value::Range(_, _) => "Range",
            Value::List(_) => "List",
            Value::Map(_) => "Map",
            Value::Struct(_) => "Struct",
            Value::Enum(_) => "Enum",
            Value::Option(_) => "Option",
            Value::Result(_) => "Result",
            Value::Task(_) => "Task",
            Value::Channel(_) => "Channel",
            Value::Fn(_) | Value::Closure { .. } | Value::NativeFn(_) => "Fn",
        }
    }

    pub fn as_key(&self) -> Result<String, String> {
        match self {
            Value::Str(s) => Ok((**s).clone()),
            Value::Int(i) => Ok(i.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            other => Err(format!("cannot use `{}` as map key", other.type_name())),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Void => write!(f, "()"),
            Value::Int(v) => write!(f, "{v}"),
            Value::Float(v) => {
                if v.fract() == 0.0 {
                    write!(f, "{v:.1}")
                } else {
                    write!(f, "{v}")
                }
            }
            Value::Bool(b) => write!(f, "{b}"),
            Value::Str(s) => write!(f, "{s}"),
            Value::Range(a, b) => write!(f, "{a}..{b}"),
            Value::List(items) => {
                write!(f, "[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Value::Map(entries) => {
                write!(f, "#{{")?;
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "\"{k}\": {v}")?;
                }
                write!(f, "}}")
            }
            Value::Struct(s) => {
                write!(f, "{} {{ ", s.name)?;
                for (i, (k, v)) in s.fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: {v}")?;
                }
                write!(f, " }}")
            }
            Value::Enum(e) => {
                write!(f, "{}.{}", e.enum_name, e.variant)?;
                if !e.fields.is_empty() {
                    write!(f, "(")?;
                    for (i, v) in e.fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{v}")?;
                    }
                    write!(f, ")")?;
                }
                Ok(())
            }
            Value::Option(Some(v)) => write!(f, "Some({v})"),
            Value::Option(None) => write!(f, "None"),
            Value::Result(Ok(v)) => write!(f, "Ok({v})"),
            Value::Result(Err(e)) => write!(f, "Err({e})"),
            Value::Task(_) => write!(f, "<Task>"),
            Value::Channel(_) => write!(f, "<Channel>"),
            Value::Fn(id) => write!(f, "<fn #{id}>"),
            Value::Closure { fn_id, .. } => write!(f, "<closure #{fn_id}>"),
            Value::NativeFn(name) => write!(f, "<native fn {name}>"),
        }
    }
}
