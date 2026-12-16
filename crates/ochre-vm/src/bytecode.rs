use crate::value::Value;
use ochre_diagnostics::Span;

#[derive(Debug, Clone)]
pub enum Op {
    Const(usize),
    Void,
    Pop,
    Dup,

    // Locals & Globals
    GetLocal(usize),
    SetLocal(usize),
    GetGlobal(String),
    SetGlobal(String),

    // Arithmetic & Logic
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Neg,
    Not,
    Eq,
    AssertEq,
    Neq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Concat(usize), // pop N values, stringify and concatenate
    MakeRange,

    // Collections & ADTs
    MakeList(usize),
    MakeMap(usize),
    DefineDefaults(String, Vec<String>),
    MakeStruct(String, Vec<String>),
    MakeEnum(String, String, usize),
    MakeSome,
    MakeNone,
    MakeOk,
    MakeErr,

    // Field & Index
    GetField(String),
    SetField(String),
    GetIndex,
    SetIndex,

    // Option/Result & Pattern helpers
    /// If top is `Some(v)` or `Ok(v)`, replaces with `v`; otherwise returns `None`/`Err(e)` from current function.
    TryUnwrap,
    /// Pops top; if `Some(v)` or `Ok(v)` pushes `v` and jumps forward to target; else pops nothing (consumes None/Err) and falls through.
    CoalesceJump(usize),

    /// Checks if top matches `Some`; if so pushes inner + true, else pushes false (keeps scrutinee underneath).
    MatchSome,
    MatchNone,
    MatchOk,
    MatchErr,
    /// Checks if top matches `EnumName.Variant` with `arity` fields; if so pushes fields + true, else pushes false.
    MatchEnum(String, String, usize),

    // Iteration helpers
    IterIntoList,
    ListLen,

    // Control flow & Concurrency
    Jump(usize),
    JumpIfFalse(usize),
    Call(usize),
    CallMethod(String, usize), // (method_name, argc_excluding_self)
    MakeClosure(usize, usize), // (local_fn_idx, capture_count)
    Spawn(usize, usize),       // (local_fn_idx, captured_argc)
    Return,
}

#[derive(Debug, Clone, Default)]
pub struct Chunk {
    pub code: Vec<Op>,
    pub spans: Vec<Span>,
    pub constants: Vec<Value>,
}

impl Chunk {
    pub fn emit(&mut self, op: Op, span: Span) -> usize {
        let idx = self.code.len();
        self.code.push(op);
        self.spans.push(span);
        idx
    }

    pub fn add_const(&mut self, val: Value) -> usize {
        let idx = self.constants.len();
        self.constants.push(val);
        idx
    }

    pub fn patch_jump(&mut self, idx: usize, target: usize) {
        match &mut self.code[idx] {
            Op::Jump(t) | Op::JumpIfFalse(t) | Op::CoalesceJump(t) => *t = target,
            other => panic!("attempted to patch non-jump op: {other:?}"),
        }
    }

    pub fn disasm(&self, name: &str) -> String {
        let mut out = format!("=== {name} ===\n");
        for (i, op) in self.code.iter().enumerate() {
            match op {
                Op::Const(c) => out.push_str(&format!("  {i:04}  Const({c}) ; {}\n", self.constants[*c])),
                _ => out.push_str(&format!("  {i:04}  {op:?}\n")),
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct CompiledFn {
    pub name: String,
    pub arity: usize,
    pub num_locals: usize,
    pub chunk: Chunk,
}

#[derive(Debug, Clone)]
pub struct CompiledProgram {
    pub functions: Vec<CompiledFn>,
    pub fn_indices: std::collections::HashMap<String, usize>,
    pub script: Chunk,
    pub script_locals: usize,
}

impl CompiledProgram {
    pub fn disasm(&self) -> String {
        let mut out = String::new();
        for f in &self.functions {
            out.push_str(&f.chunk.disasm(&format!("fn {} (arity {})", f.name, f.arity)));
            out.push('\n');
        }
        out.push_str(&self.script.disasm("<script>"));
        out
    }
}
