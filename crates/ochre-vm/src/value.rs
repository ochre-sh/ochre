use ochre_diagnostics::{Diagnostic, Span};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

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

/// Result of a spawned task execution.
#[derive(Debug)]
pub enum TaskOutcome {
    Value(Value),
    Error(Diagnostic),
    Cancelled,
    Panicked,
}

enum TaskState {
    Running,
    Finished(TaskOutcome),
}

struct TaskInner {
    state: Mutex<TaskState>,
    done_cvar: Condvar,
    /// Marked true when user code invokes `join(task)`.
    explicitly_joined: AtomicBool,
    /// Underlying OS thread handle, reaped once `state` transitions to `Finished`.
    join_handle: Mutex<Option<JoinHandle<()>>>,
}

/// Error returned by cancellation-aware `TaskHandle::join_cancellable`.
#[derive(Debug)]
pub enum JoinStop {
    Cancelled,
    Error(Diagnostic),
}

/// Error returned by cancellation-aware `ChannelHandle::recv_cancellable`.
#[derive(Debug)]
pub enum RecvStop {
    Cancelled,
    Error(String),
}

/// Outcome of draining and cancelling tasks in an `ExecContext`.
#[derive(Debug, Default)]
pub struct TeardownReport {
    /// Number of tasks spawned in this execution context (direct or nested) that were not explicitly joined.
    pub unjoined_count: usize,
    /// Number of tasks that did NOT stop within the teardown grace period.
    pub still_running: usize,
    /// First non-cancellation error produced by an unjoined task, if any.
    pub first_error: Option<Diagnostic>,
}

struct TaskRegistry {
    cancelled: bool,
    tasks: Vec<TaskHandle>,
}

type ChannelShared = (Mutex<ChannelState>, Condvar);

/// Shared execution context owned by a root `Vm` and inherited by all spawned descendant tasks.
///
/// Lock hierarchy (no two locks are ever held simultaneously):
/// - `registry` (brief snapshot/register/cancel flag)
/// - `channels` (brief weak-ref registration/snapshot)
/// - leaf locks: `cancel_lock`, `task_done_lock`, `TaskInner::state`, `TaskInner::join_handle`, `ChannelState`
pub struct ExecContext {
    cancelled: AtomicBool,
    registry: Mutex<TaskRegistry>,
    cancel_lock: Mutex<()>,
    cancel_cvar: Condvar,
    task_done_lock: Mutex<()>,
    task_done_cvar: Condvar,
    channels: Mutex<Vec<Weak<ChannelShared>>>,
}

impl ExecContext {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            registry: Mutex::new(TaskRegistry {
                cancelled: false,
                tasks: Vec::new(),
            }),
            cancel_lock: Mutex::new(()),
            cancel_cvar: Condvar::new(),
            task_done_lock: Mutex::new(()),
            task_done_cvar: Condvar::new(),
            channels: Mutex::new(Vec::new()),
        })
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Register a channel so `cancel()` can wake any worker blocked in `recv()`.
    fn register_channel(&self, ch: &Arc<ChannelShared>) {
        if let Ok(mut list) = self.channels.lock() {
            // Prune dead weak references lazily to keep the list bounded.
            list.retain(|w| w.strong_count() > 0);
            let target = Arc::as_ptr(ch);
            if !list.iter().any(|w| w.as_ptr() == target) {
                list.push(Arc::downgrade(ch));
            }
        }
    }

    /// Notify teardown waiters that a task has transitioned to `Finished`.
    fn notify_task_finished(&self) {
        let _guard = self.task_done_lock.lock();
        self.task_done_cvar.notify_all();
    }

    /// Atomically check cancellation, spawn a task thread, and register it in this context.
    /// Returns `Err(())` if cancellation has already been requested.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn_task<F>(self: &Arc<Self>, f: F) -> Result<TaskHandle, ()>
    where
        F: FnOnce() -> TaskOutcome + Send + 'static,
    {
        let mut reg = self.registry.lock().map_err(|_| ())?;
        if reg.cancelled {
            return Err(());
        }

        let inner = Arc::new(TaskInner {
            state: Mutex::new(TaskState::Running),
            done_cvar: Condvar::new(),
            explicitly_joined: AtomicBool::new(false),
            join_handle: Mutex::new(None),
        });

        let inner_worker = inner.clone();
        let ctx_worker = self.clone();

        struct CompletionGuard {
            inner: Arc<TaskInner>,
            ctx: Arc<ExecContext>,
            completed: bool,
        }
        impl CompletionGuard {
            fn finish(mut self, outcome: TaskOutcome) {
                self.completed = true;
                if let Ok(mut st) = self.inner.state.lock() {
                    *st = TaskState::Finished(outcome);
                    self.inner.done_cvar.notify_all();
                }
                self.ctx.notify_task_finished();
            }
        }
        impl Drop for CompletionGuard {
            fn drop(&mut self) {
                if !self.completed {
                    if let Ok(mut st) = self.inner.state.lock() {
                        *st = TaskState::Finished(TaskOutcome::Panicked);
                        self.inner.done_cvar.notify_all();
                    }
                    self.ctx.notify_task_finished();
                }
            }
        }

        let join_handle = std::thread::spawn(move || {
            let guard = CompletionGuard {
                inner: inner_worker,
                ctx: ctx_worker,
                completed: false,
            };
            let outcome = f();
            guard.finish(outcome);
        });

        if let Ok(mut jh) = inner.join_handle.lock() {
            *jh = Some(join_handle);
        }

        let handle = TaskHandle { inner };
        reg.tasks.push(handle.clone());
        Ok(handle)
    }

    /// Signal cooperative cancellation to all tasks in this execution context and wake all
    /// cancellation-aware waiters (sleep, channel recv, task join) without missed wakeups.
    pub fn cancel(&self) {
        let tasks = {
            let mut reg = match self.registry.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            reg.cancelled = true;
            self.cancelled.store(true, Ordering::SeqCst);
            reg.tasks.clone()
        };

        // 1. Wake sleeping workers.
        {
            let _guard = self.cancel_lock.lock();
            self.cancel_cvar.notify_all();
        }

        // 2. Wake workers blocked in `ChannelHandle::recv_cancellable`.
        let live_channels: Vec<Arc<ChannelShared>> = {
            let mut list = match self.channels.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            let mut live = Vec::new();
            list.retain(|w| {
                if let Some(arc) = w.upgrade() {
                    live.push(arc);
                    true
                } else {
                    false
                }
            });
            live
        };
        for ch in live_channels {
            let (lock, cvar) = &*ch;
            let _guard = lock.lock();
            cvar.notify_all();
        }

        // 3. Wake workers blocked in `TaskHandle::join_cancellable`.
        for task in tasks {
            let _guard = task.inner.state.lock();
            task.inner.done_cvar.notify_all();
        }
    }

    /// Cancellation-aware sleep. Returns `true` if completed normally, `false` if cancelled.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn sleep_cancellable(&self, duration: Duration) -> bool {
        if duration.is_zero() {
            return !self.is_cancelled();
        }
        let deadline = std::time::Instant::now() + duration;
        let mut guard = match self.cancel_lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        loop {
            if self.is_cancelled() {
                return false;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return true;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (g, _) = match self.cancel_cvar.wait_timeout(guard, remaining) {
                Ok(res) => res,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard = g;
        }
    }

    /// Inspect all tasks (direct and nested) registered in this context. If any task was not
    /// explicitly joined or is still running, cooperatively cancel the entire context and wait
    /// up to `grace_period` for all workers to terminate and be reaped.
    pub fn teardown(&self, grace_period: Duration) -> TeardownReport {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = grace_period;
            return TeardownReport::default();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let snapshot: Vec<TaskHandle> = match self.registry.lock() {
                Ok(reg) => reg.tasks.clone(),
                Err(poisoned) => poisoned.into_inner().tasks.clone(),
            };
            if snapshot.is_empty() {
                return TeardownReport::default();
            }

            let needs_cancel = snapshot
                .iter()
                .any(|t| !t.is_explicitly_joined() || t.is_running());

            if !needs_cancel {
                for t in &snapshot {
                    t.reap_thread_if_finished();
                }
                return TeardownReport::default();
            }

            // Trigger cooperative cancellation and re-snapshot after `reg.cancelled = true`
            // so no task spawned concurrently just before cancellation can escape.
            self.cancel();

            let tasks: Vec<TaskHandle> = match self.registry.lock() {
                Ok(reg) => reg.tasks.clone(),
                Err(poisoned) => poisoned.into_inner().tasks.clone(),
            };

            let deadline = std::time::Instant::now() + grace_period;
            {
                let mut guard = match self.task_done_lock.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                loop {
                    if tasks.iter().all(|t| !t.is_running()) {
                        break;
                    }
                    let now = std::time::Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let remaining = deadline.saturating_duration_since(now);
                    let (g, _) = match self.task_done_cvar.wait_timeout(guard, remaining) {
                        Ok(res) => res,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    guard = g;
                }
            }

            let mut report = TeardownReport::default();
            for t in &tasks {
                if !t.is_explicitly_joined() {
                    report.unjoined_count += 1;
                }
                if t.is_running() {
                    report.still_running += 1;
                } else {
                    t.reap_thread_if_finished();
                    if !t.is_explicitly_joined() && report.first_error.is_none() {
                        report.first_error = t.finished_error();
                    }
                }
            }
            report
        }
    }
}

#[derive(Clone)]
pub struct TaskHandle {
    inner: Arc<TaskInner>,
}

impl TaskHandle {
    pub fn is_explicitly_joined(&self) -> bool {
        self.inner.explicitly_joined.load(Ordering::Acquire)
    }

    pub fn is_running(&self) -> bool {
        match self.inner.state.lock() {
            Ok(st) => matches!(*st, TaskState::Running),
            Err(poisoned) => matches!(*poisoned.into_inner(), TaskState::Running),
        }
    }

    fn finished_error(&self) -> Option<Diagnostic> {
        let st = match self.inner.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        match &*st {
            TaskState::Finished(TaskOutcome::Error(diag)) => Some(diag.clone()),
            TaskState::Finished(TaskOutcome::Panicked) => Some(Diagnostic::error(
                "spawned task panicked",
                Span::default(),
            )),
            _ => None,
        }
    }

    /// Reap the underlying OS `JoinHandle` once the task has finished.
    pub fn reap_thread_if_finished(&self) {
        if self.is_running() {
            return;
        }
        let handle = match self.inner.join_handle.lock() {
            Ok(mut jh) => jh.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
    }

    /// Wait for the task to finish, waking immediately if `ctx` is cancelled.
    pub fn join_cancellable(&self, ctx: &ExecContext, join_span: Span) -> Result<Value, JoinStop> {
        if self.inner.explicitly_joined.swap(true, Ordering::AcqRel) {
            return Err(JoinStop::Error(Diagnostic::error(
                "task was already joined",
                join_span,
            )));
        }

        let mut state = self.inner.state.lock().map_err(|_| {
            JoinStop::Error(Diagnostic::error("task mutex poisoned", join_span))
        })?;

        loop {
            match &*state {
                TaskState::Finished(outcome) => {
                    let result = match outcome {
                        TaskOutcome::Value(val) => Ok(val.clone()),
                        TaskOutcome::Error(diag) => {
                            let mut d = diag.clone();
                            if d.help.is_none() {
                                d = d.with_help("error originated inside a spawned task");
                            }
                            Err(JoinStop::Error(d))
                        }
                        TaskOutcome::Cancelled => Err(JoinStop::Cancelled),
                        TaskOutcome::Panicked => Err(JoinStop::Error(Diagnostic::error(
                            "spawned task panicked",
                            join_span,
                        ))),
                    };
                    drop(state);
                    self.reap_thread_if_finished();
                    return result;
                }
                TaskState::Running => {
                    if ctx.is_cancelled() {
                        return Err(JoinStop::Cancelled);
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        return Err(JoinStop::Error(Diagnostic::error(
                            "`join` cannot block in WebAssembly",
                            join_span,
                        )));
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        state = self.inner.done_cvar.wait(state).map_err(|_| {
                            JoinStop::Error(Diagnostic::error("task mutex poisoned", join_span))
                        })?;
                    }
                }
            }
        }
    }

    pub fn join_diag(&self, join_span: Span) -> Result<Value, Diagnostic> {
        let dummy = ExecContext::new();
        match self.join_cancellable(&dummy, join_span) {
            Ok(v) => Ok(v),
            Err(JoinStop::Error(d)) => Err(d),
            Err(JoinStop::Cancelled) => Err(Diagnostic::error("task was cancelled", join_span)),
        }
    }

    pub fn join(&self) -> Result<Value, String> {
        self.join_diag(Span::default()).map_err(|d| d.message)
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
    inner: Arc<ChannelShared>,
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
        let mut state = lock
            .lock()
            .map_err(|_| "channel mutex poisoned".to_string())?;
        if state.closed {
            return Err("cannot send on closed channel".to_string());
        }
        state.queue.push_back(val);
        cvar.notify_one();
        Ok(())
    }

    pub fn recv(&self) -> Result<Option<Value>, String> {
        let dummy = ExecContext::new();
        match self.recv_cancellable(&dummy) {
            Ok(v) => Ok(v),
            Err(RecvStop::Error(e)) => Err(e),
            Err(RecvStop::Cancelled) => Err("channel receive cancelled".to_string()),
        }
    }

    /// Receive the next value from the channel, waking immediately if `ctx` is cancelled.
    pub fn recv_cancellable(&self, ctx: &ExecContext) -> Result<Option<Value>, RecvStop> {
        ctx.register_channel(&self.inner);
        let (lock, cvar) = &*self.inner;
        let mut state = lock
            .lock()
            .map_err(|_| RecvStop::Error("channel mutex poisoned".to_string()))?;
        loop {
            if ctx.is_cancelled() {
                return Err(RecvStop::Cancelled);
            }
            if let Some(val) = state.queue.pop_front() {
                return Ok(Some(val));
            }
            if state.closed {
                return Ok(None);
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = cvar;
                return Err(RecvStop::Error(
                    "`recv` cannot block on an empty open channel in WebAssembly (close the channel or use the native Ochre CLI)"
                        .to_string(),
                ));
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                state = cvar
                    .wait(state)
                    .map_err(|_| RecvStop::Error("channel mutex poisoned".to_string()))?;
            }
        }
    }

    pub fn close(&self) -> Result<(), String> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock
            .lock()
            .map_err(|_| "channel mutex poisoned".to_string())?;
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

fn display_nominal_name(name: &str) -> &str {
    if let Some((prefix, suffix)) = name.rsplit_once('#') {
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return prefix;
        }
    }
    name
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
                write!(f, "{} {{ ", display_nominal_name(&s.name))?;
                for (i, (k, v)) in s.fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: {v}")?;
                }
                write!(f, " }}")
            }
            Value::Enum(e) => {
                write!(f, "{}.{}", display_nominal_name(&e.enum_name), e.variant)?;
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
