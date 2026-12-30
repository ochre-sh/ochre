mod methods;

use ochre_diagnostics::{Diagnostic, Span};
use ochre_syntax::ast::*;
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinKind {
    Push,
    Map,
    Filter,
    Reduce,
    Len,
    Contains,
    Keys,
    Channel,
    Send,
    Recv,
    Close,
    Join,
    HttpServe,
    IntCast,
    FloatCast,
    Exit,
    Eprintln,
}

impl fmt::Display for BuiltinKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            BuiltinKind::Push => "push",
            BuiltinKind::Map => "map",
            BuiltinKind::Filter => "filter",
            BuiltinKind::Reduce => "reduce",
            BuiltinKind::Len => "len",
            BuiltinKind::Contains => "contains",
            BuiltinKind::Keys => "keys",
            BuiltinKind::Channel => "channel",
            BuiltinKind::Send => "send",
            BuiltinKind::Recv => "recv",
            BuiltinKind::Close => "close",
            BuiltinKind::Join => "join",
            BuiltinKind::HttpServe => "http_serve",
            BuiltinKind::IntCast => "int",
            BuiltinKind::FloatCast => "float",
            BuiltinKind::Exit => "exit",
            BuiltinKind::Eprintln => "eprintln",
        };
        write!(f, "builtin({name})")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Bool,
    Str,
    Void,
    Range,
    List(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Task(Box<Type>),
    Channel(Box<Type>),
    Struct(String),
    Enum(String),
    Fn {
        params: Vec<Type>,
        ret: Box<Type>,
    },
    Builtin(BuiltinKind),
    /// Unification type variable (used for `channel()`, empty `[]`/`#{}`, `None`, `Ok`/`Err`).
    Var(u32),
    /// Bottom / diverging type (produced by `return`, `break`, `continue`, or exhaustive diverging branches).
    Never,
    /// Dynamically typed runtime value (e.g., `json_parse`, `as_list`, `as_map`); requires checked extraction (`as_*`) before becoming a concrete type.
    Dynamic,
    /// Error-recovery poison type to prevent cascading diagnostics after an earlier type error.
    Error,
    /// Internal polymorphic parameter wildcard for stdlib builtins (`println`, `str`, `type_of`, `json_stringify`, `as_*`).
    Any,
}

pub fn display_nominal_name(name: &str) -> &str {
    if let Some((prefix, suffix)) = name.rsplit_once('#') {
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return prefix;
        }
    }
    name
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Int => write!(f, "Int"),
            Type::Float => write!(f, "Float"),
            Type::Bool => write!(f, "Bool"),
            Type::Str => write!(f, "Str"),
            Type::Void => write!(f, "Void"),
            Type::Range => write!(f, "Range"),
            Type::List(t) => write!(f, "List<{t}>"),
            Type::Map(k, v) => write!(f, "Map<{k}, {v}>"),
            Type::Option(t) => write!(f, "{t}?"),
            Type::Result(ok, err) => write!(f, "{ok}!{err}"),
            Type::Task(t) => write!(f, "Task<{t}>"),
            Type::Channel(t) => write!(f, "Channel<{t}>"),
            Type::Struct(n) | Type::Enum(n) => write!(f, "{}", display_nominal_name(n)),
            Type::Fn { params, ret } => {
                let ps: Vec<String> = params.iter().map(|p| p.to_string()).collect();
                write!(f, "fn({}) -> {ret}", ps.join(", "))
            }
            Type::Builtin(b) => write!(f, "{b}"),
            Type::Var(_) => write!(f, "_"),
            Type::Never => write!(f, "Never"),
            Type::Dynamic => write!(f, "<dynamic>"),
            Type::Error => write!(f, "<error>"),
            Type::Any => write!(f, "_"),
        }
    }
}

impl Type {
    pub fn contains_dynamic(&self) -> bool {
        match self {
            Type::Dynamic => true,
            Type::List(t) | Type::Option(t) | Type::Task(t) | Type::Channel(t) => {
                t.contains_dynamic()
            }
            Type::Map(k, v) => k.contains_dynamic() || v.contains_dynamic(),
            Type::Result(ok, err) => ok.contains_dynamic() || err.contains_dynamic(),
            Type::Fn { params, ret } => {
                params.iter().any(|p| p.contains_dynamic()) || ret.contains_dynamic()
            }
            _ => false,
        }
    }

    pub fn is_compatible(&self, other: &Type) -> bool {
        if matches!(self, Type::Any | Type::Error | Type::Never | Type::Var(_))
            || matches!(other, Type::Any | Type::Error | Type::Never | Type::Var(_))
        {
            return true;
        }
        match (self, other) {
            (Type::Dynamic, Type::Dynamic) => true,
            (Type::List(a), Type::List(b)) => a.is_compatible(b),
            (Type::Map(k1, v1), Type::Map(k2, v2)) => k1.is_compatible(k2) && v1.is_compatible(v2),
            (Type::Option(a), Type::Option(b)) => a.is_compatible(b),
            (Type::Result(ok1, e1), Type::Result(ok2, e2)) => {
                ok1.is_compatible(ok2) && e1.is_compatible(e2)
            }
            (Type::Task(a), Type::Task(b)) => a.is_compatible(b),
            (Type::Channel(a), Type::Channel(b)) => a.is_compatible(b),
            (
                Type::Fn {
                    params: p1,
                    ret: r1,
                },
                Type::Fn {
                    params: p2,
                    ret: r2,
                },
            ) => {
                p1.len() == p2.len()
                    && p1.iter().zip(p2.iter()).all(|(a, b)| a.is_compatible(b))
                    && r1.is_compatible(r2)
            }
            _ => self == other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlFlow {
    /// Normal completion (may fall through to subsequent statements or produce a value).
    Fallthrough,
    /// Unconditionally exits the innermost loop (`break` or `continue`), NOT the enclosing function/task.
    LoopExit,
    /// Unconditionally returns from the enclosing function, closure, or `spawn` task.
    Returns,
    /// Unconditionally diverges without returning (e.g., `while true {}` without reachable `break`, or `exit()`).
    Diverges,
}

impl ControlFlow {
    fn terminates_fn(self) -> bool {
        matches!(self, ControlFlow::Returns | ControlFlow::Diverges)
    }

    fn combine_branches(a: ControlFlow, b: ControlFlow) -> ControlFlow {
        match (a, b) {
            (ControlFlow::Fallthrough, _) | (_, ControlFlow::Fallthrough) => {
                ControlFlow::Fallthrough
            }
            (ControlFlow::LoopExit, _) | (_, ControlFlow::LoopExit) => ControlFlow::LoopExit,
            (ControlFlow::Returns, ControlFlow::Returns) => ControlFlow::Returns,
            (ControlFlow::Returns, ControlFlow::Diverges)
            | (ControlFlow::Diverges, ControlFlow::Returns) => ControlFlow::Returns,
            (ControlFlow::Diverges, ControlFlow::Diverges) => ControlFlow::Diverges,
        }
    }
}

#[derive(Debug, Clone)]
enum ReturnContext {
    /// Function or annotated closure with a declared return type.
    Expected { ty: Type, label: String },
    /// Unannotated closure or `spawn` block whose return type is inferred from all exit paths.
    Inferred {
        outcomes: Vec<(Type, Span)>,
        kind: &'static str,
    },
}

#[derive(Debug, Clone)]
struct VarInfo {
    ty: Type,
    mutable: bool,
}

#[derive(Debug, Clone)]
struct StructInfo {
    defaults: HashSet<String>,
    fields: HashMap<String, Type>,
}

#[derive(Debug, Clone)]
struct EnumInfo {
    variants: HashMap<String, Vec<Type>>,
}

/// Public symbol summary used by `ochre-lsp` for hover and completions.
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    pub functions: HashMap<String, (Vec<Type>, Type)>,
    pub structs: HashMap<String, Vec<(String, Type)>>,
    pub enums: HashMap<String, Vec<(String, Vec<Type>)>>,
    pub methods: HashMap<(String, String), (Vec<Type>, Type)>,
}

pub struct TypeChecker {
    exported_types: HashSet<String>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    functions: HashMap<String, (Vec<Type>, Type)>,
    builtins: HashMap<String, BuiltinKind>,
    methods: HashMap<(String, String), (Vec<Type>, Type)>,
    scopes: Vec<HashMap<String, VarInfo>>,
    type_vars: Vec<Option<Type>>,
    float_sums: HashSet<(u32, usize, usize)>,
    pending_returns: HashMap<String, FnDef>,
    inferring: HashSet<String>,
    return_ctx: Option<ReturnContext>,
    loop_depth: usize,
    loop_breaks: Vec<bool>,
    reachable: bool,
    loop_boundary: Option<&'static str>,
    diagnostics: Vec<Diagnostic>,
}

// Limit work on long identifiers and avoid guessing when two names are equally close.
/// Return a unique one-edit spelling correction, ignoring short or oversized inputs.
pub fn spelling_hint<'a, T: AsRef<str> + ?Sized + 'a>(
    name: &str,
    names: impl Iterator<Item = &'a T>,
) -> Option<&'a str> {
    if name.len() > 64 || name.chars().count() < 3 {
        return None;
    }
    let mut suggestion = None;
    for candidate in names {
        let candidate = candidate.as_ref();
        if candidate.len() <= 64 && strsim::osa_distance(name, candidate) == 1 {
            if suggestion.is_some_and(|other| other != candidate) {
                return None;
            }
            suggestion = Some(candidate);
        }
    }
    suggestion
}

fn name_error(
    message: String,
    span: Span,
    code: &'static str,
    suggestion: Option<&str>,
    fallback: &str,
) -> Diagnostic {
    let error = Diagnostic::error(message, span).with_code(code);
    match suggestion {
        Some(candidate) => error.with_help(format!("did you mean `{candidate}`?")),
        None => error.with_help(fallback),
    }
}

impl TypeChecker {
    pub fn new() -> Self {
        let mut checker = Self {
            exported_types: HashSet::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            functions: HashMap::new(),
            builtins: HashMap::new(),
            methods: HashMap::new(),
            scopes: vec![HashMap::new()],
            type_vars: Vec::new(),
            float_sums: HashSet::new(),
            pending_returns: HashMap::new(),
            inferring: HashSet::new(),
            return_ctx: None,
            loop_depth: 0,
            loop_breaks: Vec::new(),
            reachable: true,
            loop_boundary: None,
            diagnostics: Vec::new(),
        };
        checker.register_builtins();
        checker
    }

    pub fn is_float_sum(&self, span: Span) -> bool {
        self.float_sums.contains(&(span.file_id, span.start, span.end))
    }

    fn fresh_var(&mut self) -> Type {
        let id = self.type_vars.len() as u32;
        self.type_vars.push(None);
        Type::Var(id)
    }

    fn resolve(&self, ty: &Type) -> Type {
        match ty {
            Type::Var(id) => {
                if let Some(Some(bound)) = self.type_vars.get(*id as usize) {
                    self.resolve(bound)
                } else {
                    Type::Var(*id)
                }
            }
            Type::List(t) => Type::List(Box::new(self.resolve(t))),
            Type::Map(k, v) => Type::Map(Box::new(self.resolve(k)), Box::new(self.resolve(v))),
            Type::Option(t) => Type::Option(Box::new(self.resolve(t))),
            Type::Result(ok, err) => {
                Type::Result(Box::new(self.resolve(ok)), Box::new(self.resolve(err)))
            }
            Type::Task(t) => Type::Task(Box::new(self.resolve(t))),
            Type::Channel(t) => Type::Channel(Box::new(self.resolve(t))),
            Type::Fn { params, ret } => Type::Fn {
                params: params.iter().map(|p| self.resolve(p)).collect(),
                ret: Box::new(self.resolve(ret)),
            },
            other => other.clone(),
        }
    }

    fn occurs(&self, var_id: u32, ty: &Type) -> bool {
        match self.resolve(ty) {
            Type::Var(id) => id == var_id,
            Type::List(t) | Type::Option(t) | Type::Task(t) | Type::Channel(t) => {
                self.occurs(var_id, &t)
            }
            Type::Map(k, v) => self.occurs(var_id, &k) || self.occurs(var_id, &v),
            Type::Result(ok, err) => self.occurs(var_id, &ok) || self.occurs(var_id, &err),
            Type::Fn { params, ret } => {
                params.iter().any(|p| self.occurs(var_id, p)) || self.occurs(var_id, &ret)
            }
            _ => false,
        }
    }

    fn argument_error(message: String, span: Span, expected: &Type, found: &Type) -> Diagnostic {
        let error = Diagnostic::error(message, span).with_code("E0207");
        match (expected, found) {
            (Type::Int, Type::Str) => error.with_help(
                "use an integer literal or call `parse_int(text)` and handle the Result",
            ),
            _ => match Self::dynamic_conversion_help(expected, found) {
                Some(help) => error.with_help(help),
                None => error,
            },
        }
    }

    fn dynamic_conversion_help(expected: &Type, found: &Type) -> Option<&'static str> {
        if !expected.contains_dynamic() && !found.contains_dynamic() {
            return None;
        }
        let target = if found.contains_dynamic() && !expected.contains_dynamic() {
            expected
        } else {
            found
        };
        Some(match target {
            Type::Int => "dynamic values require explicit checked extraction; use `as_int(...)`",
            Type::Float => {
                "dynamic values require explicit checked extraction; use `as_float(...)`"
            }
            Type::Str => "dynamic values require explicit checked extraction; use `as_str(...)`",
            Type::Bool => "dynamic values require explicit checked extraction; use `as_bool(...)`",
            Type::List(_) => {
                "dynamic values require explicit checked extraction; use `as_list(...)` and extract elements with `as_*`"
            }
            Type::Map(_, _) => {
                "dynamic values require explicit checked extraction; use `as_map(...)` and extract values with `as_*`"
            }
            _ => {
                "dynamic values cannot be implicitly converted to concrete types; use `as_int`, `as_float`, `as_str`, `as_bool`, `as_list`, or `as_map`"
            }
        })
    }

    /// Unify two types, binding inference variables invariantly.
    /// `Type::Never` and `Type::Error` unify with any type to yield the other type.
    /// `Type::Any` is reserved for polymorphic stdlib parameters.
    /// `Type::Dynamic` never implicitly unifies with concrete types and binds `Type::Var` to `Type::Dynamic`.
    fn unify(&mut self, a: &Type, b: &Type) -> Result<Type, ()> {
        let a = self.resolve(a);
        let b = self.resolve(b);
        if a == b {
            return Ok(a);
        }
        match (a, b) {
            (Type::Never, other) | (other, Type::Never) => Ok(other),
            (Type::Error, other) | (other, Type::Error) => Ok(other),
            (Type::Any, other) | (other, Type::Any) => Ok(other),
            (Type::Var(id1), Type::Var(id2)) => {
                if id1 != id2 {
                    self.type_vars[id1 as usize] = Some(Type::Var(id2));
                }
                Ok(Type::Var(id2))
            }
            (Type::Var(id), other) | (other, Type::Var(id)) => {
                if self.occurs(id, &other) {
                    return Err(());
                }
                self.type_vars[id as usize] = Some(other.clone());
                Ok(other)
            }
            (Type::Dynamic, _) | (_, Type::Dynamic) => Err(()),
            (Type::List(x), Type::List(y)) => Ok(Type::List(Box::new(self.unify(&x, &y)?))),
            (Type::Map(k1, v1), Type::Map(k2, v2)) => Ok(Type::Map(
                Box::new(self.unify(&k1, &k2)?),
                Box::new(self.unify(&v1, &v2)?),
            )),
            (Type::Option(x), Type::Option(y)) => Ok(Type::Option(Box::new(self.unify(&x, &y)?))),
            (Type::Result(ok1, e1), Type::Result(ok2, e2)) => Ok(Type::Result(
                Box::new(self.unify(&ok1, &ok2)?),
                Box::new(self.unify(&e1, &e2)?),
            )),
            (Type::Task(x), Type::Task(y)) => Ok(Type::Task(Box::new(self.unify(&x, &y)?))),
            (Type::Channel(x), Type::Channel(y)) => {
                Ok(Type::Channel(Box::new(self.unify(&x, &y)?)))
            }
            (
                Type::Fn {
                    params: p1,
                    ret: r1,
                },
                Type::Fn {
                    params: p2,
                    ret: r2,
                },
            ) => {
                if p1.len() != p2.len() {
                    return Err(());
                }
                let mut params = Vec::with_capacity(p1.len());
                for (a, b) in p1.iter().zip(p2.iter()) {
                    params.push(self.unify(a, b)?);
                }
                let ret = Box::new(self.unify(&r1, &r2)?);
                Ok(Type::Fn { params, ret })
            }
            _ => Err(()),
        }
    }

    fn unify_outcomes(&mut self, outcomes: Vec<(Type, Span)>, kind: &str) -> Type {
        let mut inferred = Type::Never;
        for (ty, span) in outcomes {
            let resolved = self.resolve(&ty);
            if resolved == Type::Never {
                continue;
            }
            if inferred == Type::Never {
                inferred = resolved;
            } else {
                let prev = self.resolve(&inferred);
                match self.unify(&prev, &resolved) {
                    Ok(merged) => inferred = merged,
                    Err(()) => {
                        let shown_exp = self.resolve(&prev);
                        let shown_got = self.resolve(&resolved);
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "conflicting return types in `{kind}` block: expected `{shown_exp}`, found `{shown_got}`"
                            ),
                            span,
                        ));
                    }
                }
            }
        }
        let final_ty = self.resolve(&inferred);
        if final_ty == Type::Never {
            Type::Void
        } else {
            final_ty
        }
    }

    fn register_builtins(&mut self) {
        // Core stdlib signatures
        self.functions
            .insert("print".into(), (vec![Type::Any], Type::Void));
        self.functions
            .insert("println".into(), (vec![Type::Any], Type::Void));
        self.functions
            .insert("len".into(), (vec![Type::Any], Type::Int));
        self.functions
            .insert("str".into(), (vec![Type::Any], Type::Str));
        self.functions
            .insert("int".into(), (vec![Type::Any], Type::Int));
        self.functions
            .insert("float".into(), (vec![Type::Any], Type::Float));
        self.functions
            .insert("type_of".into(), (vec![Type::Any], Type::Str));
        self.functions
            .insert("assert".into(), (vec![Type::Bool], Type::Void));
        self.functions.insert("clock".into(), (vec![], Type::Float));
        self.functions.insert(
            "push".into(),
            (vec![Type::List(Box::new(Type::Any)), Type::Any], Type::List(Box::new(Type::Any))),
        );
        self.functions.insert(
            "read_file".into(),
            (
                vec![Type::Str],
                Type::Result(Box::new(Type::Str), Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "write_file".into(),
            (
                vec![Type::Str, Type::Str],
                Type::Result(Box::new(Type::Void), Box::new(Type::Str)),
            ),
        );
        // Phase 2: Concurrency (Tasks + Channels)
        self.functions.insert(
            "join".into(),
            (vec![Type::Task(Box::new(Type::Any))], Type::Any),
        );
        self.functions.insert(
            "channel".into(),
            (vec![], Type::Channel(Box::new(Type::Any))),
        );
        self.functions.insert(
            "send".into(),
            (vec![Type::Channel(Box::new(Type::Any)), Type::Any], Type::Void),
        );
        self.functions.insert(
            "recv".into(),
            (
                vec![Type::Channel(Box::new(Type::Any))],
                Type::Option(Box::new(Type::Any)),
            ),
        );
        self.functions.insert(
            "close".into(),
            (vec![Type::Channel(Box::new(Type::Any))], Type::Void),
        );
        self.functions
            .insert("sleep".into(), (vec![Type::Int], Type::Void));
        // Phase 2: Backend (JSON, HTTP, String/Map/Env utilities)
        self.functions.insert(
            "json_parse".into(),
            (
                vec![Type::Str],
                Type::Result(Box::new(Type::Dynamic), Box::new(Type::Str)),
            ),
        );
        self.functions
            .insert("json_stringify".into(), (vec![Type::Any], Type::Str));
        self.functions.insert(
            "http_serve".into(),
            (
                vec![Type::Int, Type::Any],
                Type::Result(Box::new(Type::Void), Box::new(Type::Str)),
            ),
        );
        for (name, result) in [
            ("starts_with", Type::Bool),
            ("ends_with", Type::Bool),
            ("strip_prefix", Type::Option(Box::new(Type::Str))),
            ("strip_suffix", Type::Option(Box::new(Type::Str))),
            ("split_once", Type::List(Box::new(Type::Str))),
        ] {
            self.functions.insert(name.into(), (vec![Type::Str, Type::Str], result));
        }
        self.functions.insert("slice".into(), (vec![Type::Str, Type::Int, Type::Int], Type::Str));
        self.functions.insert("join_strings".into(), (vec![Type::List(Box::new(Type::Str)), Type::Str], Type::Str));
        self.functions.insert(
            "split".into(),
            (vec![Type::Str, Type::Str], Type::List(Box::new(Type::Str))),
        );
        self.functions
            .insert("trim".into(), (vec![Type::Str], Type::Str));
        self.functions
            .insert("contains".into(), (vec![Type::Any, Type::Any], Type::Bool));
        self.functions.insert(
            "keys".into(),
            (
                vec![Type::Map(Box::new(Type::Any), Box::new(Type::Any))],
                Type::List(Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "env".into(),
            (vec![Type::Str], Type::Option(Box::new(Type::Str))),
        );
        self.functions
            .insert("input".into(), (vec![Type::Str], Type::Str));
        self.functions
            .insert("args".into(), (vec![], Type::List(Box::new(Type::Str))));
        // Checked dynamic-value extractors (alpha.6)
        self.functions.insert(
            "as_int".into(),
            (
                vec![Type::Any],
                Type::Result(Box::new(Type::Int), Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "as_float".into(),
            (
                vec![Type::Any],
                Type::Result(Box::new(Type::Float), Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "as_str".into(),
            (
                vec![Type::Any],
                Type::Result(Box::new(Type::Str), Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "as_bool".into(),
            (
                vec![Type::Any],
                Type::Result(Box::new(Type::Bool), Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "as_list".into(),
            (
                vec![Type::Any],
                Type::Result(
                    Box::new(Type::List(Box::new(Type::Dynamic))),
                    Box::new(Type::Str),
                ),
            ),
        );
        self.functions.insert(
            "as_map".into(),
            (
                vec![Type::Any],
                Type::Result(
                    Box::new(Type::Map(Box::new(Type::Str), Box::new(Type::Dynamic))),
                    Box::new(Type::Str),
                ),
            ),
        );
        // Practical stdlib APIs (alpha.6)
        self.functions.insert(
            "parse_int".into(),
            (
                vec![Type::Str],
                Type::Result(Box::new(Type::Int), Box::new(Type::Str)),
            ),
        );
        self.functions.insert(
            "parse_float".into(),
            (
                vec![Type::Str],
                Type::Result(Box::new(Type::Float), Box::new(Type::Str)),
            ),
        );
        self.functions
            .insert("is_finite".into(), (vec![Type::Float], Type::Bool));
        self.functions.insert(
            "read_line".into(),
            (
                vec![],
                Type::Result(
                    Box::new(Type::Option(Box::new(Type::Str))),
                    Box::new(Type::Str),
                ),
            ),
        );
        self.functions
            .insert("exit".into(), (vec![Type::Int], Type::Never));
        self.functions
            .insert("eprintln".into(), (vec![Type::Any], Type::Void));
        // Phase 3: Higher-order collection functions
        self.functions.insert(
            "map".into(),
            (
                vec![Type::List(Box::new(Type::Any)), Type::Any],
                Type::List(Box::new(Type::Any)),
            ),
        );
        self.functions.insert(
            "filter".into(),
            (
                vec![Type::List(Box::new(Type::Any)), Type::Any],
                Type::List(Box::new(Type::Any)),
            ),
        );
        self.functions.insert(
            "reduce".into(),
            (
                vec![Type::List(Box::new(Type::Any)), Type::Any, Type::Any],
                Type::Any,
            ),
        );

        // Polymorphic / specially checked built-ins (tracked even through aliases & indirect calls)
        for (name, kind) in [
            ("push", BuiltinKind::Push),
            ("map", BuiltinKind::Map),
            ("filter", BuiltinKind::Filter),
            ("reduce", BuiltinKind::Reduce),
            ("len", BuiltinKind::Len),
            ("contains", BuiltinKind::Contains),
            ("keys", BuiltinKind::Keys),
            ("channel", BuiltinKind::Channel),
            ("send", BuiltinKind::Send),
            ("recv", BuiltinKind::Recv),
            ("close", BuiltinKind::Close),
            ("join", BuiltinKind::Join),
            ("http_serve", BuiltinKind::HttpServe),
            ("int", BuiltinKind::IntCast),
            ("float", BuiltinKind::FloatCast),
            ("exit", BuiltinKind::Exit),
            ("eprintln", BuiltinKind::Eprintln),
        ] {
            self.builtins.insert(name.into(), kind);
        }
    }

    pub fn symbol_table(&self) -> SymbolTable {
        let structs = self
            .structs
            .iter()
            .map(|(k, v)| {
                let mut fs: Vec<(String, Type)> =
                    v.fields.iter().map(|(fk, fv)| (fk.clone(), fv.clone())).collect();
                fs.sort_by(|a, b| a.0.cmp(&b.0));
                (k.clone(), fs)
            })
            .collect();
        let enums = self
            .enums
            .iter()
            .map(|(k, v)| {
                let mut vs: Vec<(String, Vec<Type>)> = v
                    .variants
                    .iter()
                    .map(|(vk, vv)| (vk.clone(), vv.clone()))
                    .collect();
                vs.sort_by(|a, b| a.0.cmp(&b.0));
                (k.clone(), vs)
            })
            .collect();
        SymbolTable {
            functions: self.functions.clone(),
            structs,
            enums,
            methods: self.methods.clone(),
        }
    }

    pub fn check_program(&mut self, program: &Program) -> Vec<Diagnostic> {
        const RESERVED_TYPES: &[&str] = &[
            "Int", "Float", "Bool", "Str", "Void", "List", "Map", "Task", "Channel",
        ];

        // Snapshot all built-in function names before registering user declarations.
        let builtin_fn_names: std::collections::HashSet<String> = self
            .functions
            .keys()
            .cloned()
            .chain(self.builtins.keys().cloned())
            .collect();

        // Track first declaration spans so conflicting top-level declarations report
        // both the duplicate and the original source location deterministically.
        let mut type_decls: HashMap<String, (&'static str, Span)> = HashMap::new();
        let mut fn_decls: HashMap<String, Span> = HashMap::new();
        let mut method_decls: HashMap<(String, String), Span> = HashMap::new();

        // Alpha.7 programs may already declare these names. Register them after reserving legacy names.
        self.functions.insert("say".into(), (vec![Type::Any], Type::Void));

        self.functions.insert("read_lines".into(), (
            vec![Type::Str],
            Type::Result(Box::new(Type::List(Box::new(Type::Str))), Box::new(Type::Str)),
        ));
        self.functions.insert("append_file".into(), (
            vec![Type::Str, Type::Str],
            Type::Result(Box::new(Type::Void), Box::new(Type::Str)),
        ));

        self.exported_types = program.items.iter().filter_map(|item| match item {
            Item::Struct(s) if s.exported => Some(s.name.clone()),
            Item::Enum(e) if e.exported => Some(e.name.clone()),
            _ => None,
        }).collect();

        // Pass 1: register struct & enum names (rejecting duplicates, cross-kind collisions, and reserved built-in types)
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    if RESERVED_TYPES.contains(&s.name.as_str()) {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "cannot declare struct `{}`: reserved built-in type name",
                                s.name
                            ),
                            s.name_span,
                        ));
                    } else if let Some(&(prev_kind, prev_span)) = type_decls.get(&s.name) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!(
                                    "duplicate type declaration `{}` (conflicts with previous {prev_kind})",
                                    s.name
                                ),
                                s.name_span,
                            )
                            .with_related(
                                prev_span,
                                format!("first {prev_kind} `{}` declared here", s.name),
                            ),
                        );
                    } else {
                        type_decls.insert(s.name.clone(), ("struct", s.name_span));
                        self.structs.insert(
                            s.name.clone(),
                            StructInfo {
                                defaults: HashSet::new(),
                                fields: HashMap::new(),
                            },
                        );
                    }
                }
                Item::Enum(e) => {
                    if RESERVED_TYPES.contains(&e.name.as_str()) {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "cannot declare enum `{}`: reserved built-in type name",
                                e.name
                            ),
                            e.name_span,
                        ));
                    } else if let Some(&(prev_kind, prev_span)) = type_decls.get(&e.name) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!(
                                    "duplicate type declaration `{}` (conflicts with previous {prev_kind})",
                                    e.name
                                ),
                                e.name_span,
                            )
                            .with_related(
                                prev_span,
                                format!("first {prev_kind} `{}` declared here", e.name),
                            ),
                        );
                    } else {
                        type_decls.insert(e.name.clone(), ("enum", e.name_span));
                        self.enums.insert(
                            e.name.clone(),
                            EnumInfo {
                                variants: HashMap::new(),
                            },
                        );
                    }
                }
                _ => {}
            }
        }

        // Pass 2: resolve struct fields, enum variants, function signatures, and impl methods
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    let is_primary = type_decls
                        .get(&s.name)
                        .is_some_and(|&(k, sp)| k == "struct" && sp == s.name_span);
                    let mut fields = HashMap::new();
                    let mut defaults = HashSet::new();
                    let mut field_spans: HashMap<String, Span> = HashMap::new();
                    for f in &s.fields {
                        let ty = self.resolve_type(&f.ty);
                        if let Some(value) = &f.default {
                            let found = self.check_expr(value);
                            if self.unify(&ty, &found).is_err() {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("default for `{}.{}` expects `{ty}`, found `{found}`", display_nominal_name(&s.name), f.name),
                                    value.span,
                                ));
                            }
                            defaults.insert(f.name.clone());
                        }
                        if let Some(&prev_span) = field_spans.get(&f.name) {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!(
                                        "duplicate field `{}` in struct `{}`",
                                        f.name, display_nominal_name(&s.name)
                                    ),
                                    f.span,
                                )
                                .with_related(
                                    prev_span,
                                    format!("first field `{}` declared here", f.name),
                                ),
                            );
                        } else {
                            field_spans.insert(f.name.clone(), f.span);
                            fields.insert(f.name.clone(), ty);
                        }
                    }
                    if is_primary {
                        self.structs.insert(s.name.clone(), StructInfo { fields, defaults });
                    }
                }
                Item::Enum(e) => {
                    let is_primary = type_decls
                        .get(&e.name)
                        .is_some_and(|&(k, sp)| k == "enum" && sp == e.name_span);
                    let mut variants = HashMap::new();
                    let mut variant_spans: HashMap<String, Span> = HashMap::new();
                    for v in &e.variants {
                        let tys = v.fields.iter().map(|t| self.resolve_type(t)).collect();
                        if let Some(&prev_span) = variant_spans.get(&v.name) {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!(
                                        "duplicate variant `{}` in enum `{}`",
                                        v.name, display_nominal_name(&e.name)
                                    ),
                                    v.span,
                                )
                                .with_related(
                                    prev_span,
                                    format!("first variant `{}` declared here", v.name),
                                ),
                            );
                        } else {
                            variant_spans.insert(v.name.clone(), v.span);
                            variants.insert(v.name.clone(), tys);
                        }
                    }
                    if is_primary {
                        self.enums.insert(e.name.clone(), EnumInfo { variants });
                    }
                }
                Item::Fn(f) => {
                    let params: Vec<Type> =
                        f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                    let ret = f
                        .return_type
                        .as_ref()
                        .map(|t| self.resolve_type(t))
                        .unwrap_or(Type::Void);
                    if f.name == "main" {
                        if !f.params.is_empty() {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    "`main` function cannot take parameters",
                                    f.name_span,
                                )
                                .with_help("use `args()` to read command-line arguments"),
                            );
                        }
                        if !matches!(ret, Type::Void | Type::Result(_, _) | Type::Any) {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!(
                                        "`main` must return `Void` or a `Result` (`T!E`), found `{ret}`"
                                    ),
                                    f.return_type
                                        .as_ref()
                                        .map(|t| t.span)
                                        .unwrap_or(f.name_span),
                                )
                                .with_help(
                                    "omit the return type for `Void`, or return `Void!Str` / `T!E` for fallible entrypoints",
                                ),
                            );
                        }
                    }
                    if builtin_fn_names.contains(&f.name) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!(
                                    "cannot declare top-level function `{}`: conflicts with built-in function",
                                    f.name
                                ),
                                f.name_span,
                            )
                            .with_help("choose a different function name or define a method in an `impl` block"),
                        );
                    } else if let Some(&prev_span) = fn_decls.get(&f.name) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                match &f.test_label {
                                    Some(label) => format!("duplicate test `{label}`"),
                                    None => format!("duplicate function declaration `{}`", f.name),
                                },
                                f.name_span,
                            )
                            .with_related(
                                prev_span,
                                format!("first definition of `{}` is here", f.test_label.as_ref().unwrap_or(&f.name)),
                            ),
                        );
                    } else {
                        fn_decls.insert(f.name.clone(), f.name_span);
                        self.functions.insert(f.name.clone(), (params, ret));
                    }
                }
                Item::Impl(imp) => {
                    if !self.structs.contains_key(&imp.target) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot implement methods for unknown struct `{}`", display_nominal_name(&imp.target)),
                            imp.span,
                        ));
                    }
                    for m in &imp.methods {
                        let params = m.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                        let ret = m
                            .return_type
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Void);
                        let key = (imp.target.clone(), m.name.clone());
                        if let Some(&prev_span) = method_decls.get(&key) {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!(
                                        "duplicate method `{}` on struct `{}`",
                                        m.name, display_nominal_name(&imp.target)
                                    ),
                                    m.name_span,
                                )
                                .with_related(
                                    prev_span,
                                    format!("first definition of `{}.{}` is here", display_nominal_name(&imp.target), m.name),
                                ),
                            );
                        } else {
                            method_decls.insert(key, m.name_span);
                            self.methods
                                .insert((imp.target.clone(), m.name.clone()), (params, ret));
                        }
                    }
                }
                Item::Import { .. } | Item::Stmt(_) => {}
            }
        }

        // Infer expression signatures on demand so forward calls see the same type.
        for item in &program.items {
            match item {
                Item::Fn(f) if f.expression_body && f.return_type.is_none() => {
                    self.pending_returns.insert(f.name.clone(), f.clone());
                }
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        if m.expression_body && m.return_type.is_none() {
                            self.pending_returns.insert(format!("{}::{}", imp.target, m.name), m.clone());
                        }
                    }
                }
                _ => {}
            }
        }

        // Pass 3: type-check function bodies, impl methods, and top-level statements
        let mut top_level_vars: HashMap<String, Span> = HashMap::new();
        for item in &program.items {
            match item {
                Item::Fn(f) if f.expression_body && f.return_type.is_none() => {
                    self.infer_signature(&f.name, f.name_span);
                }
                Item::Fn(f) => self.check_fn(f, None),
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        if m.expression_body && m.return_type.is_none() {
                            self.infer_signature(&format!("{}::{}", imp.target, m.name), m.name_span);
                        } else {
                            self.check_fn(m, Some(&imp.target));
                        }
                    }
                }
                Item::Stmt(stmt) => {
                    if let StmtKind::Let { name, .. } = &stmt.kind {
                        if name != "_" {
                            if let Some(&fn_span) = fn_decls.get(name) {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        format!(
                                            "top-level variable `{name}` conflicts with function `{name}`"
                                        ),
                                        stmt.span,
                                    )
                                    .with_related(
                                        fn_span,
                                        format!("function `{name}` declared here"),
                                    ),
                                );
                            } else if let Some(&prev_span) = top_level_vars.get(name) {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        format!("duplicate top-level variable `{name}`"),
                                        stmt.span,
                                    )
                                    .with_related(
                                        prev_span,
                                        format!("first top-level `{name}` declared here"),
                                    ),
                                );
                            } else {
                                top_level_vars.insert(name.clone(), stmt.span);
                            }
                        }
                    }
                    self.check_stmt(stmt);
                }
                Item::Struct(_) | Item::Enum(_) | Item::Import { .. } => {}
            }
        }

        // Signature registration and body checking can visit the same annotation.
        // Preserve emission order and distinct labels, help and related locations.
        let diagnostics = std::mem::take(&mut self.diagnostics);
        let mut seen = HashSet::new();
        diagnostics.iter().filter(|d| seen.insert(*d)).cloned().collect()
    }

    fn infer_signature(&mut self, key: &str, span: Span) {
        if self.inferring.contains(key) {
            let key = match key.split_once("::") {
                Some((owner, method)) => format!("{}.{method}", display_nominal_name(owner)),
                None => display_nominal_name(key).to_owned(),
            };
            self.diagnostics.push(Diagnostic::error(
                format!("recursive function `{key}` needs an explicit return type"), span,
            ).with_help("add a return type before `=>`, for example `-> Int`"));
            return;
        }
        let Some(f) = self.pending_returns.remove(key) else { return };
        if self.inferring.len() >= 32 {
            self.diagnostics.push(Diagnostic::error(
                "return type inference is nested too deeply; add an explicit return type", span,
            ));
            return;
        }
        self.inferring.insert(key.to_owned());
        // A forward reference must never capture a caller's local variables.
        let locals = self.scopes.split_off(1);
        let params: Vec<_> = f.params.iter().map(|p| ClosureParam {
            name: p.name.clone(), ty: Some(p.ty.clone()), span: p.span,
        }).collect();
        let signature = self.check_closure_with_hints(
            &params, &None, f.body.tail.as_deref().expect("expression body"), &[],
        );
        self.scopes.extend(locals);
        self.inferring.remove(key);
        let Type::Fn { ret, .. } = signature else { unreachable!() };
        if key == "main" && !matches!(*ret, Type::Void | Type::Result(_, _) | Type::Error) {
            self.diagnostics.push(Diagnostic::error(
                format!("`main` must return `Void` or a `Result`, found `{ret}`"), f.name_span,
            ));
        }
        if let Some((target, name)) = key.split_once("::") {
            if let Some(sig) = self.methods.get_mut(&(target.to_owned(), name.to_owned())) {
                sig.1 = *ret;
            }
        } else if let Some(sig) = self.functions.get_mut(key) {
            sig.1 = *ret;
        }
    }

    fn check_fn(&mut self, f: &FnDef, _impl_target: Option<&str>) {
        // Resolve this function's own declared parameter and return types directly so
        // duplicate definitions do not produce cascaded mismatches against another signature.
        let param_tys: Vec<Type> = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
        let ret_ty = f
            .return_type
            .as_ref()
            .map(|t| self.resolve_type(t))
            .unwrap_or(Type::Void);

        self.push_scope();
        let mut seen_params: HashMap<String, Span> = HashMap::new();
        for (p, ty) in f.params.iter().zip(param_tys.into_iter()) {
            if p.name != "_" {
                if let Some(&prev_span) = seen_params.get(&p.name) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!("duplicate parameter `{}` in function `{}`", p.name, display_nominal_name(&f.name)),
                            p.span,
                        )
                        .with_related(
                            prev_span,
                            format!("first parameter `{}` declared here", p.name),
                        ),
                    );
                } else {
                    seen_params.insert(p.name.clone(), p.span);
                }
            }
            self.define_var(p.name.clone(), ty, false);
        }

        let prev_ctx = self.return_ctx.replace(ReturnContext::Expected {
            ty: ret_ty.clone(),
            label: format!("function `{}`", display_nominal_name(&f.name)),
        });
        let prev_loop = std::mem::replace(&mut self.loop_depth, 0);
        let prev_breaks = std::mem::take(&mut self.loop_breaks);
        let prev_reach = std::mem::replace(&mut self.reachable, true);
        let prev_boundary = self.loop_boundary.take();
        let (body_ty, body_flow) = self.check_block_flow(&f.body, ret_ty == Type::Void);
        self.loop_depth = prev_loop;
        self.loop_breaks = prev_breaks;
        self.reachable = prev_reach;
        self.loop_boundary = prev_boundary;
        self.return_ctx = prev_ctx;
        self.pop_scope();

        if ret_ty == Type::Void {
            if !body_flow.terminates_fn() {
                let resolved_body = self.resolve(&body_ty);
                if !matches!(resolved_body, Type::Void | Type::Never | Type::Error) {
                    let is_result = matches!(resolved_body, Type::Result(_, _));
                    let allowed_discard = !f.expression_body
                        && !is_result
                        && f.body
                            .tail
                            .as_deref()
                            .is_some_and(Self::is_discardable_void_tail);
                    if !allowed_discard {
                        let span = f.body.tail.as_ref().map(|t| t.span).unwrap_or(f.body.span);
                        let mut diag = Diagnostic::error(
                            format!(
                                "function `{}` expects return type `Void`, found `{resolved_body}`",
                                display_nominal_name(&f.name)
                            ),
                            span,
                        )
                        .with_label("expected `Void`");
                        if is_result && !f.expression_body {
                            diag = diag.with_help(
                                "handle the `Result` with `match`, return a `Result` type, or discard it explicitly with `let _ = ...`",
                            );
                        }
                        self.diagnostics.push(diag);
                    }
                }
            }
        } else if ret_ty != Type::Any {
            if body_flow.terminates_fn() {
                // Every reachable path terminated via `return`, `?`, or divergence.
            } else {
                let resolved_body = self.resolve(&body_ty);
                let is_missing_return = f.body.tail.is_none()
                    || (resolved_body == Type::Void
                        && f.body.tail.as_deref().is_some_and(|t| {
                            matches!(
                                t.kind,
                                ExprKind::If { .. } | ExprKind::Match { .. } | ExprKind::Block(_)
                            )
                        }));
                if is_missing_return {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!(
                                "missing return statement in function `{}`: expected `{ret_ty}`, not all paths return a value",
                                display_nominal_name(&f.name)
                            ),
                            f.body.span,
                        )
                        .with_label(format!("expected `{ret_ty}`")),
                    );
                } else if self.unify(&ret_ty, &body_ty).is_err() {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!(
                                "function `{}` expects return type `{ret_ty}`, found `{resolved_body}`",
                                display_nominal_name(&f.name)
                            ),
                            f.body.tail.as_ref().map(|t| t.span).unwrap_or(f.body.span),
                        )
                        .with_label(format!("expected `{ret_ty}`")),
                    );
                }
            }
        }
    }

    /// Returns true if a block's statements already unconditionally terminate
    /// control flow (making any trailing tail expression unreachable).
    fn block_stmts_terminate(b: &Block) -> bool {
        b.stmts.iter().any(|s| match &s.kind {
            StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue => true,
            StmtKind::Expr(e) => Self::expr_terminates_for_discard(e),
            _ => false,
        })
    }

    fn expr_terminates_for_discard(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Block(b) => {
                Self::block_stmts_terminate(b)
                    || b.tail
                        .as_deref()
                        .is_some_and(Self::expr_terminates_for_discard)
            }
            ExprKind::If {
                then_branch,
                else_branch: Some(eb),
                ..
            } => {
                (Self::block_stmts_terminate(then_branch)
                    || then_branch
                        .tail
                        .as_deref()
                        .is_some_and(Self::expr_terminates_for_discard))
                    && Self::expr_terminates_for_discard(eb)
            }
            ExprKind::Match { arms, .. } => {
                !arms.is_empty()
                    && arms
                        .iter()
                        .all(|a| Self::expr_terminates_for_discard(&a.body))
            }
            _ => false,
        }
    }

    /// Returns true if `expr` is a valid statement-position expression whose
    /// non-Void result may be intentionally discarded as the final statement of a
    /// block-bodied `Void` function or closure. Unreachable tails after
    /// terminating statements are ignored.
    fn is_discardable_void_tail(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Call { .. } => true,
            ExprKind::Block(b) => {
                Self::block_stmts_terminate(b)
                    || b.tail.as_deref().is_none_or(Self::is_discardable_void_tail)
            }
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                let then_ok = Self::block_stmts_terminate(then_branch)
                    || then_branch
                        .tail
                        .as_deref()
                        .is_none_or(Self::is_discardable_void_tail);
                let else_ok = else_branch
                    .as_deref()
                    .is_none_or(Self::is_discardable_void_tail);
                then_ok && else_ok
            }
            ExprKind::Match { arms, .. } => {
                arms.iter().all(|a| Self::is_discardable_void_tail(&a.body))
            }
            _ => false,
        }
    }

    fn check_block_flow(&mut self, block: &Block, tail_is_stmt: bool) -> (Type, ControlFlow) {
        self.push_scope();
        let saved_reach = self.reachable;
        let mut block_flow = ControlFlow::Fallthrough;
        for stmt in &block.stmts {
            let stmt_flow = self.check_stmt_flow(stmt);
            if block_flow == ControlFlow::Fallthrough && stmt_flow != ControlFlow::Fallthrough {
                block_flow = stmt_flow;
                self.reachable = false;
            }
        }
        let result = if let Some(tail) = &block.tail {
            let (tail_ty, tail_flow) = self.check_expr_flow(tail, tail_is_stmt);
            if block_flow != ControlFlow::Fallthrough {
                // Tail is unreachable; do not let it pollute inferred return types.
                (Type::Never, block_flow)
            } else if tail_flow != ControlFlow::Fallthrough {
                (Type::Never, tail_flow)
            } else {
                (tail_ty, ControlFlow::Fallthrough)
            }
        } else if block_flow != ControlFlow::Fallthrough {
            (Type::Never, block_flow)
        } else {
            (Type::Void, ControlFlow::Fallthrough)
        };
        self.reachable = saved_reach;
        self.pop_scope();
        result
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        let _ = self.check_stmt_flow(stmt);
    }

    fn check_stmt_flow(&mut self, stmt: &Stmt) -> ControlFlow {
        match &stmt.kind {
            StmtKind::Let {
                name,
                mutable,
                ty,
                value,
            } => {
                let (val_ty, val_flow) = self.check_expr_flow(value, false);
                let final_ty = if let Some(ann) = ty {
                    let ann_ty = self.resolve_type(ann);
                    if self.unify(&ann_ty, &val_ty).is_err() {
                        let shown = self.resolve(&val_ty);
                        let mut diag = Diagnostic::error(
                            format!("type mismatch: expected `{ann_ty}`, found `{shown}`"),
                            value.span,
                        )
                        .with_code("E0201")
                        .with_label(format!("expected `{ann_ty}`"));
                        if let Some(help) = Self::dynamic_conversion_help(&ann_ty, &shown) {
                            diag = diag.with_help(help);
                        } else if ann_ty == Type::Int && shown == Type::Str {
                            diag = diag.with_help(format!(
                                "use an integer such as `let {name}: Int = 20`, or use `Str` for text"
                            ));
                        }
                        self.diagnostics.push(diag);
                    }
                    ann_ty
                } else {
                    self.resolve(&val_ty)
                };
                self.define_var(name.clone(), final_ty, *mutable);
                val_flow
            }
            StmtKind::Assign { target, op, value } => {
                let (val_ty, val_flow) = self.check_expr_flow(value, false);
                match target {
                    AssignTarget::Ident(name, span) => {
                        if let Some(info) = self.lookup_var(name).cloned() {
                            if !info.mutable {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        format!("cannot assign to immutable variable `{name}`"),
                                        *span,
                                    )
                                    .with_label("immutable binding")
                                    .with_help(format!("declare `{name}` with `var` to make it mutable")),
                                );
                            }
                            if self.unify(&info.ty, &val_ty).is_err() {
                                let shown_t = self.resolve(&info.ty);
                                let shown_v = self.resolve(&val_ty);
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot assign `{shown_v}` to `{name}` of type `{shown_t}`"),
                                    value.span,
                                ));
                            }
                            let resolved_t = self.resolve(&info.ty);
                            if *op != AssignOp::Assign
                                && !matches!(resolved_t, Type::Int | Type::Float | Type::Any | Type::Var(_))
                            {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("compound assignment not supported for `{resolved_t}`"),
                                    *span,
                                ));
                            }
                        } else {
                            let mut error = Diagnostic::error(
                                format!("undefined variable `{name}`"), *span,
                            ).with_code("E0203").with_label("assignment needs an existing binding");
                            let visible = self.scopes.iter().flat_map(|scope| scope.keys());
                            error = match spelling_hint(name, visible) {
                                Some(candidate) => error.with_help(format!("did you mean `{candidate}`?")),
                                None => error.with_help(format!("declare it first with `var {name} = ...`")),
                            };
                            self.diagnostics.push(error);
                        }
                    }
                    AssignTarget::Field {
                        object,
                        field,
                        span,
                    } => {
                        self.check_lvalue_mutability(object, *span);
                        let obj_ty = self.check_expr(object);
                        if let Type::Struct(sname) = obj_ty {
                            if let Some(sinfo) = self.structs.get(&sname) {
                                if let Some(fty) = sinfo.fields.get(field).cloned() {
                                    if self.unify(&fty, &val_ty).is_err() {
                                        let shown_v = self.resolve(&val_ty);
                                        self.diagnostics.push(Diagnostic::error(
                                            format!(
                                                "field `{display_sname}.{field}` has type `{fty}`, found `{shown_v}`",
                                                display_sname = display_nominal_name(&sname),
                                            ),
                                            value.span,
                                        ));
                                    }
                                    if *op != AssignOp::Assign
                                        && !matches!(fty, Type::Int | Type::Float | Type::Any)
                                    {
                                        self.diagnostics.push(Diagnostic::error(
                                            format!("compound assignment not supported for `{fty}`"),
                                            *span,
                                        ));
                                    }
                                } else {
                                    self.diagnostics.push(name_error(
                                        format!("struct `{}` has no field `{field}`", display_nominal_name(&sname)),
                                        *span,
                                        "E0204", spelling_hint(field, sinfo.fields.keys()),
                                        "check the field names in the struct declaration",
                                    ));
                                }
                            }
                        } else if obj_ty != Type::Any {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot assign field `{field}` on type `{obj_ty}`"),
                                *span,
                            ));
                        }
                    }
                    AssignTarget::Index {
                        object,
                        index,
                        span,
                    } => {
                        self.check_lvalue_mutability(object, *span);
                        let obj_ty = self.check_expr(object);
                        let idx_ty = self.check_expr(index);
                        match obj_ty {
                            Type::List(elem) => {
                                if self.unify(&Type::Int, &idx_ty).is_err() {
                                    let shown = self.resolve(&idx_ty);
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("list index must be `Int`, found `{shown}`"),
                                        index.span,
                                    ));
                                }
                                if self.unify(&elem, &val_ty).is_err() {
                                    let shown_e = self.resolve(&elem);
                                    let shown_v = self.resolve(&val_ty);
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("list expects `{shown_e}`, found `{shown_v}`"),
                                        value.span,
                                    ));
                                }
                                let resolved_e = self.resolve(&elem);
                                if *op != AssignOp::Assign
                                    && !matches!(
                                        resolved_e,
                                        Type::Int | Type::Float | Type::Any | Type::Var(_)
                                    )
                                {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("compound assignment not supported for `{resolved_e}`"),
                                        *span,
                                    ));
                                }
                            }
                            Type::Map(k, v) => {
                                if self.unify(&k, &idx_ty).is_err() {
                                    let shown_k = self.resolve(&k);
                                    let shown_i = self.resolve(&idx_ty);
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("map key must be `{shown_k}`, found `{shown_i}`"),
                                        index.span,
                                    ));
                                }
                                if *op != AssignOp::Assign {
                                    self.diagnostics.push(
                                        Diagnostic::error(
                                            "compound assignment is not supported for `Map` indexing",
                                            *span,
                                        )
                                        .with_help(
                                            "map indexing returns an `Option`; update explicitly with `m[k] = (m[k] ?? default) + value`",
                                        ),
                                    );
                                }
                                if self.unify(&v, &val_ty).is_err() {
                                    let shown_v = self.resolve(&v);
                                    let shown_got = self.resolve(&val_ty);
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("map value must be `{shown_v}`, found `{shown_got}`"),
                                        value.span,
                                    ));
                                }
                            }
                            Type::Any => {}
                            other => {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot index-assign into `{other}`"),
                                    *span,
                                ));
                            }
                        }
                    }
                }
                val_flow
            }
            StmtKind::Return(expr) => {
                let got = expr
                    .as_ref()
                    .map(|e| self.check_expr(e))
                    .unwrap_or(Type::Void);
                match self.return_ctx.take() {
                    Some(ReturnContext::Inferred { mut outcomes, kind }) => {
                        outcomes.push((got, stmt.span));
                        self.return_ctx = Some(ReturnContext::Inferred { outcomes, kind });
                    }
                    Some(ReturnContext::Expected { ty: expected, label }) => {
                        let check_res = self.unify(&expected, &got);
                        self.return_ctx = Some(ReturnContext::Expected {
                            ty: expected.clone(),
                            label,
                        });
                        if check_res.is_err() {
                            let shown_exp = self.resolve(&expected);
                            let shown_got = self.resolve(&got);
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!("return type mismatch: expected `{shown_exp}`, found `{shown_got}`"),
                                    stmt.span,
                                )
                                .with_label(format!("expected `{shown_exp}`")),
                            );
                        }
                    }
                    None => {
                        self.diagnostics.push(Diagnostic::error(
                            "`return` used outside of a function",
                            stmt.span,
                        ));
                    }
                }
                ControlFlow::Returns
            }
            StmtKind::While { cond, body } => {
                let (cty, cond_flow) = self.check_expr_flow(cond, false);
                if self.unify(&Type::Bool, &cty).is_err() {
                    let shown = self.resolve(&cty);
                    self.diagnostics.push(Diagnostic::error(
                        format!("`while` condition must be `Bool`, found `{shown}`"),
                        cond.span,
                    ));
                }
                self.loop_depth += 1;
                self.loop_breaks.push(false);
                let (_, body_flow) = self.check_block_flow(body, true);
                let had_reachable_break = self.loop_breaks.pop().unwrap_or(false);
                self.loop_depth -= 1;

                if cond_flow != ControlFlow::Fallthrough {
                    return cond_flow;
                }
                if matches!(cond.kind, ExprKind::Bool(true)) && !had_reachable_break {
                    if body_flow == ControlFlow::Returns {
                        return ControlFlow::Returns;
                    }
                    return ControlFlow::Diverges;
                }
                ControlFlow::Fallthrough
            }
            StmtKind::For { index, var, iter, body } => {
                let (ity_raw, iter_flow) = self.check_expr_flow(iter, false);
                let ity = self.resolve(&ity_raw);
                let elem_ty = match ity {
                    Type::Range => Type::Int,
                    Type::List(t) => *t,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot iterate over `{other}`"),
                            iter.span,
                        ));
                        Type::Any
                    }
                };
                self.push_scope();
                if let Some(index) = index {
                    self.define_var(index.clone(), Type::Int, false);
                }
                self.define_var(var.clone(), elem_ty, false);
                self.loop_depth += 1;
                self.loop_breaks.push(false);
                let _ = self.check_block_flow(body, true);
                self.loop_breaks.pop();
                self.loop_depth -= 1;
                self.pop_scope();
                if iter_flow != ControlFlow::Fallthrough {
                    return iter_flow;
                }
                ControlFlow::Fallthrough
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    let kw = if matches!(stmt.kind, StmtKind::Break) {
                        "break"
                    } else {
                        "continue"
                    };
                    let msg = if let Some(boundary) = self.loop_boundary {
                        format!("`{kw}` cannot target a loop outside a `{boundary}` block")
                    } else {
                        "loop control statement used outside of a loop".to_string()
                    };
                    self.diagnostics.push(Diagnostic::error(msg, stmt.span));
                } else if matches!(stmt.kind, StmtKind::Break) && self.reachable {
                    if let Some(flag) = self.loop_breaks.last_mut() {
                        *flag = true;
                    }
                }
                ControlFlow::LoopExit
            }
            StmtKind::Expr(e) => {
                let (_ty, flow) = self.check_expr_flow(e, true);
                flow
            }
        }
    }

    fn check_expr(&mut self, expr: &Expr) -> Type {
        let ty = self.check_expr_flow(expr, false).0;
        self.resolve(&ty)
    }

    fn check_expr_flow(&mut self, expr: &Expr, stmt_position: bool) -> (Type, ControlFlow) {
        let ty = match &expr.kind {
            ExprKind::Int(_) => Type::Int,
            ExprKind::Float(_) => Type::Float,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Str(_) | ExprKind::RawStr(_) => Type::Str,
            ExprKind::InterpolatedStr(parts) => {
                for p in parts {
                    if let InterpPart::Expr(e) = p {
                        self.check_expr(e);
                    }
                }
                Type::Str
            }
            ExprKind::Ident(name) => {
                if let Some(info) = self.lookup_var(name).cloned() {
                    return (self.resolve(&info.ty), ControlFlow::Fallthrough);
                }
                if let Some(&kind) = self.builtins.get(name) {
                    return (Type::Builtin(kind), ControlFlow::Fallthrough);
                }
                self.infer_signature(name, expr.span);
                if let Some((params, ret)) = self.functions.get(name) {
                    return (
                        Type::Fn {
                            params: params.clone(),
                            ret: Box::new(ret.clone()),
                        },
                        ControlFlow::Fallthrough,
                    );
                }
                let mut diagnostic = Diagnostic::error(
                    format!("undefined identifier `{name}`"), expr.span,
                ).with_code("E0202").with_label("not found in this scope");
                let visible = self.scopes.iter().flat_map(|scope| scope.keys())
                    .chain(self.functions.keys());
                if let Some(candidate) = spelling_hint(name, visible) {
                    diagnostic = diagnostic.with_help(format!("did you mean `{candidate}`?"));
                }
                self.diagnostics.push(diagnostic);
                Type::Any
            }
            ExprKind::List(elems) => {
                let mut elem_ty = self.fresh_var();
                for e in elems {
                    let t = self.check_expr(e);
                    if self.unify(&elem_ty, &t).is_err() {
                        let shown_e = self.resolve(&elem_ty);
                        let shown_t = self.resolve(&t);
                        self.diagnostics.push(Diagnostic::error(
                            format!("list element type mismatch: expected `{shown_e}`, found `{shown_t}`"),
                            e.span,
                        ));
                    } else {
                        elem_ty = self.resolve(&elem_ty);
                    }
                }
                Type::List(Box::new(self.resolve(&elem_ty)))
            }
            ExprKind::Map(entries) => {
                let mut k_ty = self.fresh_var();
                let mut v_ty = self.fresh_var();
                for (k, v) in entries {
                    let kt = self.check_expr(k);
                    let vt = self.check_expr(v);
                    if self.unify(&k_ty, &kt).is_err() {
                        let shown_k = self.resolve(&k_ty);
                        let shown_got = self.resolve(&kt);
                        self.diagnostics.push(Diagnostic::error(
                            format!("map key mismatch: expected `{shown_k}`, found `{shown_got}`"),
                            k.span,
                        ));
                    } else {
                        k_ty = self.resolve(&k_ty);
                    }
                    if self.unify(&v_ty, &vt).is_err() {
                        let shown_v = self.resolve(&v_ty);
                        let shown_got = self.resolve(&vt);
                        self.diagnostics.push(Diagnostic::error(
                            format!("map value mismatch: expected `{shown_v}`, found `{shown_got}`"),
                            v.span,
                        ));
                    } else {
                        v_ty = self.resolve(&v_ty);
                    }
                }
                Type::Map(Box::new(self.resolve(&k_ty)), Box::new(self.resolve(&v_ty)))
            }
            ExprKind::Unary { op, expr: inner } => {
                let (t_raw, flow) = self.check_expr_flow(inner, false);
                let t = self.resolve(&t_raw);
                let res_ty = match op {
                    UnaryOp::Neg => {
                        if matches!(t, Type::Int | Type::Float | Type::Any | Type::Var(_) | Type::Never) {
                            t
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot negate `{t}`"),
                                expr.span,
                            ));
                            Type::Any
                        }
                    }
                    UnaryOp::Not => {
                        if self.unify(&Type::Bool, &t).is_err() {
                            self.diagnostics.push(Diagnostic::error(
                                format!("logical `!` expects `Bool`, found `{t}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                };
                if flow != ControlFlow::Fallthrough {
                    return (Type::Never, flow);
                }
                res_ty
            }
            ExprKind::Binary { op, left, right } => {
                let (lt_raw, l_flow) = self.check_expr_flow(left, false);
                let lt = self.resolve(&lt_raw);
                let saved_reach = self.reachable;
                if l_flow != ControlFlow::Fallthrough {
                    self.reachable = false;
                }
                let (rt_raw, r_flow) = self.check_expr_flow(right, false);
                self.reachable = saved_reach;
                let rt = self.resolve(&rt_raw);
                let is_short_circuit = matches!(op, BinaryOp::And | BinaryOp::Or);
                let res_ty = match op {
                    // Both operands were checked above. Avoid reporting an
                    // additional arithmetic mismatch for a failed lookup.
                    _ if !self.diagnostics.is_empty() && (lt == Type::Error || rt == Type::Error) => Type::Error,
                    BinaryOp::Add => {
                        if lt == Type::Str && rt == Type::Str {
                            Type::Str
                        } else if matches!(lt, Type::Int | Type::Float | Type::Any | Type::Var(_) | Type::Never) {
                            if let Ok(merged) = self.unify(&lt, &rt) {
                                merged
                            } else {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot apply `+` to `{lt}` and `{rt}`"),
                                    expr.span,
                                ));
                                Type::Any
                            }
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot apply `+` to `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                            Type::Any
                        }
                    }
                    BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                        if matches!(lt, Type::Int | Type::Float | Type::Any | Type::Var(_) | Type::Never) {
                            if let Ok(merged) = self.unify(&lt, &rt) {
                                merged
                            } else {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("arithmetic operator requires matching numeric types, found `{lt}` and `{rt}`"),
                                    expr.span,
                                ));
                                Type::Any
                            }
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                format!("arithmetic operator requires matching numeric types, found `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                            Type::Any
                        }
                    }
                    BinaryOp::Eq | BinaryOp::Neq => {
                        if self.unify(&lt, &rt).is_err() {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot compare `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                    BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                        if !matches!(lt, Type::Int | Type::Float | Type::Str | Type::Any | Type::Var(_) | Type::Never)
                            || self.unify(&lt, &rt).is_err()
                        {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot order-compare `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                    BinaryOp::And | BinaryOp::Or => {
                        if self.unify(&Type::Bool, &lt).is_err()
                            || self.unify(&Type::Bool, &rt).is_err()
                        {
                            self.diagnostics.push(Diagnostic::error(
                                format!("logical operator expects `Bool`, found `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                };
                if l_flow != ControlFlow::Fallthrough {
                    return (Type::Never, l_flow);
                }
                if !is_short_circuit && r_flow != ControlFlow::Fallthrough {
                    return (Type::Never, r_flow);
                }
                res_ty
            }
            ExprKind::Call { callee, args } => {
                // Method call: `obj.method(args...)`
                if let ExprKind::Field { object, field } = &callee.kind {
                    let obj_ty = self.check_expr(object);
                    if matches!(obj_ty, Type::Str | Type::List(_) | Type::Map(_, _)) {
                        let ty = self.check_value_method(&obj_ty, field, args, expr.span);
                        return (ty, ControlFlow::Fallthrough);
                    }
                    if obj_ty == Type::Error {
                        return (Type::Error, ControlFlow::Fallthrough);
                    }
                    if let Type::Struct(ref sname) = obj_ty {
                        self.infer_signature(&format!("{sname}::{field}"), callee.span);
                        if let Some((params, ret)) =
                            self.methods.get(&(sname.clone(), field.clone())).cloned()
                        {
                            let arg_tys: Vec<(Type, Span)> =
                                args.iter().map(|a| (self.check_expr(a), a.span)).collect();
                            let expected_non_self = params.len().saturating_sub(1);
                            if expected_non_self != arg_tys.len() {
                                self.diagnostics.push(Diagnostic::error(
                                    format!(
                                        "method `{display_sname}.{field}` expects {expected_non_self} argument(s), found {}",
                                        arg_tys.len(),
                                        display_sname = display_nominal_name(sname),
                                    ),
                                    expr.span,
                                ));
                            } else {
                                for (p, (a, aspan)) in params.iter().skip(1).zip(arg_tys.iter()) {
                                    if !p.is_compatible(a) {
                                        self.diagnostics.push(Self::argument_error(
                                            format!(
                                                "method argument mismatch: expected `{p}`, found `{a}`"
                                            ),
                                            *aspan, p, a,
                                        ));
                                    }
                                }
                            }
                            return (ret, ControlFlow::Fallthrough);
                        }
                        if self.structs.get(sname).is_some_and(|info| !info.fields.contains_key(field)) {
                            let methods = self.methods.keys().filter(|(owner, _)| owner == sname)
                                .map(|(_, method)| method);
                            self.diagnostics.push(name_error(
                                format!("struct `{}` has no method `{field}`", display_nominal_name(sname)),
                                callee.span, "E0205", spelling_hint(field, methods),
                                "check the methods declared for this struct",
                            ));
                            return (Type::Error, ControlFlow::Fallthrough);
                        }
                    }
                }
                let (callee_raw, callee_flow) = self.check_expr_flow(callee, false);
                let callee_ty = self.resolve(&callee_raw);
                if let Type::Builtin(kind) = callee_ty {
                    let b_ty = self.check_builtin_call(kind, args, expr.span);
                    if callee_flow != ControlFlow::Fallthrough {
                        return (Type::Never, callee_flow);
                    }
                    if kind == BuiltinKind::Exit {
                        return (Type::Never, ControlFlow::Diverges);
                    }
                    return (b_ty, ControlFlow::Fallthrough);
                }
                let mut call_flow = callee_flow;
                let mut arg_tys: Vec<(Type, Span)> = Vec::with_capacity(args.len());
                let saved_reach = self.reachable;
                if call_flow != ControlFlow::Fallthrough {
                    self.reachable = false;
                }
                for a in args {
                    let (aty, aflow) = self.check_expr_flow(a, false);
                    arg_tys.push((self.resolve(&aty), a.span));
                    if call_flow == ControlFlow::Fallthrough && aflow != ControlFlow::Fallthrough {
                        call_flow = aflow;
                        self.reachable = false;
                    }
                }
                self.reachable = saved_reach;
                let ret_ty = match callee_ty {
                    Type::Fn { params, ret } => {
                        if params.len() != arg_tys.len() {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "expected {} argument(s), found {}",
                                    params.len(),
                                    arg_tys.len()
                                ),
                                expr.span,
                            ));
                        } else {
                            for (p, (a, aspan)) in params.iter().zip(arg_tys.iter()) {
                                if self.unify(p, a).is_err() {
                                    let shown_p = self.resolve(p);
                                    let shown_a = self.resolve(a);
                                    self.diagnostics.push(Self::argument_error(
                                        format!("argument type mismatch: expected `{shown_p}`, found `{shown_a}`"),
                                        *aspan, &shown_p, &shown_a,
                                    ));
                                }
                            }
                        }
                        self.resolve(&ret)
                    }
                    Type::Dynamic => Type::Dynamic,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot call value of type `{other}`"),
                            callee.span,
                        ));
                        Type::Any
                    }
                };
                if call_flow != ControlFlow::Fallthrough {
                    return (Type::Never, call_flow);
                }
                ret_ty
            }
            ExprKind::Field { object, field } => {
                let obj_ty = self.check_expr(object);
                match obj_ty {
                    Type::Struct(sname) => {
                        if let Some(sinfo) = self.structs.get(&sname) {
                            if let Some(fty) = sinfo.fields.get(field) {
                                return (fty.clone(), ControlFlow::Fallthrough);
                            }
                            self.diagnostics.push(name_error(
                                format!("struct `{}` has no field `{field}`", display_nominal_name(&sname)),
                                expr.span,
                                "E0204", spelling_hint(field, sinfo.fields.keys()),
                                "check the field names in the struct declaration",
                            ));
                        }
                        Type::Any
                    }
                    Type::Dynamic => Type::Dynamic,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot access field `{field}` on type `{other}`"),
                            expr.span,
                        ));
                        Type::Any
                    }
                }
            }
            ExprKind::Index { object, index } => {
                let obj_ty = self.check_expr(object);
                let idx_ty = self.check_expr(index);
                match obj_ty {
                    Type::List(elem) => {
                        if self.unify(&Type::Int, &idx_ty).is_err() {
                            let shown = self.resolve(&idx_ty);
                            self.diagnostics.push(Diagnostic::error(
                                format!("list index must be `Int`, found `{shown}`"),
                                index.span,
                            ));
                        }
                        self.resolve(&elem)
                    }
                    Type::Map(k, v) => {
                        if self.unify(&k, &idx_ty).is_err() {
                            let shown_k = self.resolve(&k);
                            let shown_i = self.resolve(&idx_ty);
                            self.diagnostics.push(Diagnostic::error(
                                format!("map key must be `{shown_k}`, found `{shown_i}`"),
                                index.span,
                            ));
                        }
                        Type::Option(Box::new(self.resolve(&v)))
                    }
                    Type::Dynamic => Type::Dynamic,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot index into type `{other}`"),
                            expr.span,
                        ));
                        Type::Any
                    }
                }
            }
            ExprKind::StructLit { name, fields } => {
                let shown_name = display_nominal_name(name);
                let Some(sinfo) = self.structs.get(name).cloned() else {
                    self.diagnostics.push(Diagnostic::error(
                        format!("unknown struct `{shown_name}`"),
                        expr.span,
                    ));
                    return (Type::Any, ControlFlow::Fallthrough);
                };
                let mut seen: HashMap<String, Span> = HashMap::new();
                for field in fields {
                    let fname = &field.name;
                    let fexpr = &field.value;
                    let fty = self.check_expr(fexpr);
                    if let Some(&first_span) = seen.get(fname) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!("duplicate field `{fname}` in struct `{shown_name}` initializer"),
                                field.name_span,
                            )
                            .with_related(
                                first_span,
                                format!("field `{fname}` was first initialized here"),
                            ),
                        );
                    } else {
                        seen.insert(fname.clone(), field.name_span);
                    }
                    if let Some(expected) = sinfo.fields.get(fname) {
                        if self.unify(expected, &fty).is_err() {
                            let shown_e = self.resolve(expected);
                            let shown_f = self.resolve(&fty);
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "field `{shown_name}.{fname}` expects `{shown_e}`, found `{shown_f}`"
                                ),
                                fexpr.span,
                            ));
                        }
                    } else {
                        self.diagnostics.push(name_error(
                            format!("struct `{shown_name}` has no field `{fname}`"),
                            field.name_span,
                            "E0204", spelling_hint(fname, sinfo.fields.keys()),
                            "check the field names in the struct declaration",
                        ));
                    }
                }
                for req in sinfo.fields.keys() {
                    if !seen.contains_key(req) && !sinfo.defaults.contains(req) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("missing field `{req}` in struct `{shown_name}`"),
                            expr.span,
                        ));
                    }
                }
                Type::Struct(name.clone())
            }
            ExprKind::EnumLit {
                enum_name,
                variant,
                args,
            } => {
                let Some(einfo) = self.enums.get(enum_name).cloned() else {
                    self.diagnostics.push(Diagnostic::error(
                        format!("unknown enum `{}`", display_nominal_name(enum_name)),
                        expr.span,
                    ));
                    return (Type::Any, ControlFlow::Fallthrough);
                };
                let Some(expected_tys) = einfo.variants.get(variant) else {
                    self.diagnostics.push(Diagnostic::error(
                        format!("enum `{}` has no variant `{variant}`", display_nominal_name(enum_name)),
                        expr.span,
                    ));
                    return (Type::Enum(enum_name.clone()), ControlFlow::Fallthrough);
                };
                if expected_tys.len() != args.len() {
                    self.diagnostics.push(Diagnostic::error(
                        format!(
                            "variant `{display_enum_name}.{variant}` expects {} argument(s), found {}",
                            expected_tys.len(),
                            args.len(),
                            display_enum_name = display_nominal_name(enum_name),
                        ),
                        expr.span,
                    ));
                } else {
                    for (et, arg) in expected_tys.iter().zip(args.iter()) {
                        let at = self.check_expr(arg);
                        if !et.is_compatible(&at) {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "variant `{display_enum_name}.{variant}` expects `{et}`, found `{at}`",
                                    display_enum_name = display_nominal_name(enum_name),
                                ),
                                arg.span,
                            ));
                        }
                    }
                }
                Type::Enum(enum_name.clone())
            }
            ExprKind::Some(inner) => Type::Option(Box::new(self.check_expr(inner))),
            ExprKind::None => Type::Option(Box::new(self.fresh_var())),
            ExprKind::Ok(inner) => {
                Type::Result(Box::new(self.check_expr(inner)), Box::new(self.fresh_var()))
            }
            ExprKind::Err(inner) => {
                Type::Result(Box::new(self.fresh_var()), Box::new(self.check_expr(inner)))
            }
            ExprKind::Try(inner) => {
                let ty = self.check_expr(inner);
                match ty {
                    Type::Option(ok) => {
                        match self.return_ctx.take() {
                            Some(ReturnContext::Inferred { mut outcomes, kind }) => {
                                let opt_ty = Type::Option(Box::new(self.fresh_var()));
                                outcomes.push((opt_ty, expr.span));
                                self.return_ctx =
                                    Some(ReturnContext::Inferred { outcomes, kind });
                            }
                            Some(ReturnContext::Expected { ty: exp, label }) => {
                                let exp_resolved = self.resolve(&exp);
                                let ok_compat = matches!(
                                    exp_resolved,
                                    Type::Option(_) | Type::Any | Type::Var(_)
                                );
                                self.return_ctx =
                                    Some(ReturnContext::Expected { ty: exp, label });
                                if !ok_compat {
                                    self.diagnostics.push(
                                        Diagnostic::error(
                                            "`?` on `Option` requires enclosing function to return an `Option` (`T?`)",
                                            expr.span,
                                        )
                                        .with_help("use `??` to provide a fallback value instead"),
                                    );
                                }
                            }
                            None => {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        "`?` on `Option` requires enclosing function, closure, or `spawn` returning `T?`",
                                        expr.span,
                                    )
                                    .with_help("use `??` to provide a fallback value instead"),
                                );
                            }
                        }
                        *ok
                    }
                    Type::Result(ok, err) => {
                        match self.return_ctx.take() {
                            Some(ReturnContext::Inferred { mut outcomes, kind }) => {
                                let res_ty = Type::Result(Box::new(self.fresh_var()), err);
                                outcomes.push((res_ty, expr.span));
                                self.return_ctx =
                                    Some(ReturnContext::Inferred { outcomes, kind });
                            }
                            Some(ReturnContext::Expected { ty: exp, label }) => {
                                let exp_resolved = self.resolve(&exp);
                                let ok_compat = match &exp_resolved {
                                    Type::Result(_, ret_err) => self.unify(ret_err, &err).is_ok(),
                                    Type::Any | Type::Var(_) => true,
                                    _ => false,
                                };
                                self.return_ctx =
                                    Some(ReturnContext::Expected { ty: exp, label });
                                if !ok_compat {
                                    let shown_err = self.resolve(&err);
                                    self.diagnostics.push(
                                        Diagnostic::error(
                                            format!(
                                                "`?` cannot propagate error `{shown_err}` in this function"
                                            ),
                                            expr.span,
                                        )
                                        .with_help(
                                            "ensure the function returns a compatible `T!E` Result type",
                                        ),
                                    );
                                }
                            }
                            None => {
                                let shown_err = self.resolve(&err);
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        format!(
                                            "`?` cannot propagate error `{shown_err}` outside a function, closure, or `spawn` block"
                                        ),
                                        expr.span,
                                    ),
                                );
                            }
                        }
                        *ok
                    }
                    Type::Any | Type::Var(_) => Type::Any,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`?` can only be applied to `Option` or `Result`, found `{other}`"),
                            expr.span,
                        ));
                        Type::Any
                    }
                }
            }
            ExprKind::Coalesce { left, right } => {
                let lt = self.check_expr(left);
                let rt = self.check_expr(right);
                match lt {
                    Type::Option(inner) | Type::Result(inner, _) => {
                        let resolved_inner = self.resolve(&inner);
                        if resolved_inner == Type::Dynamic {
                            // Preserve dynamic typing through fallback rather than silently erasing it to concrete `rt`.
                            Type::Dynamic
                        } else if resolved_inner == Type::Error {
                            rt
                        } else {
                            match self.unify(&inner, &rt) {
                                Ok(merged) => merged,
                                Err(()) => {
                                    let shown_i = self.resolve(&inner);
                                    let shown_r = self.resolve(&rt);
                                    let mut diag = Diagnostic::error(
                                        format!("`??` fallback type mismatch: expected `{shown_i}`, found `{shown_r}`"),
                                        right.span,
                                    );
                                    if let Some(help) = Self::dynamic_conversion_help(&shown_i, &shown_r) {
                                        diag = diag.with_help(help);
                                    }
                                    self.diagnostics.push(diag);
                                    shown_i
                                }
                            }
                        }
                    }
                    Type::Dynamic => Type::Dynamic,
                    Type::Error | Type::Any | Type::Var(_) => rt,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`??` requires `Option` or `Result` on left, found `{other}`"),
                            left.span,
                        ));
                        Type::Error
                    }
                }
            }
            ExprKind::Range { start, end } => {
                let st = self.check_expr(start);
                let et = self.check_expr(end);
                if self.unify(&Type::Int, &st).is_err() || self.unify(&Type::Int, &et).is_err() {
                    let shown_s = self.resolve(&st);
                    let shown_e = self.resolve(&et);
                    self.diagnostics.push(Diagnostic::error(
                        format!("range bounds must be `Int`, found `{shown_s}` and `{shown_e}`"),
                        expr.span,
                    ));
                }
                Type::Range
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cty = self.check_expr(cond);
                if self.unify(&Type::Bool, &cty).is_err() {
                    let shown = self.resolve(&cty);
                    self.diagnostics.push(Diagnostic::error(
                        format!("`if` condition must be `Bool`, found `{shown}`"),
                        cond.span,
                    ));
                }
                let (then_ty, then_flow) = self.check_block_flow(then_branch, stmt_position);
                if let Some(eb) = else_branch {
                    let (else_ty, else_flow) = self.check_expr_flow(eb, stmt_position);
                    let combined_flow = ControlFlow::combine_branches(then_flow, else_flow);
                    if combined_flow != ControlFlow::Fallthrough {
                        return (Type::Never, combined_flow);
                    }
                    let merged = match self.unify(&then_ty, &else_ty) {
                        Ok(t) => t,
                        Err(()) => {
                            let shown_t = self.resolve(&then_ty);
                            let shown_e = self.resolve(&else_ty);
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "`if` branches have incompatible types: `{shown_t}` vs `{shown_e}`"
                                ),
                                expr.span,
                            ));
                            shown_t
                        }
                    };
                    return (merged, ControlFlow::Fallthrough);
                } else {
                    return (Type::Void, ControlFlow::Fallthrough);
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                let scr_ty = self.check_expr(scrutinee);
                let mut result_ty = Type::Never;
                let mut has_wildcard = false;
                let mut covered_variants: HashSet<String> = HashSet::new();
                let mut covered_true = false;
                let mut covered_false = false;
                let mut all_arms_return = !arms.is_empty();
                let mut all_arms_diverge = !arms.is_empty();

                for arm in arms {
                    self.push_scope();
                    match &arm.pattern.kind {
                        PatternKind::Wildcard => {
                            has_wildcard = true;
                        }
                        PatternKind::Ident(name) => {
                            has_wildcard = true;
                            self.define_var(name.clone(), scr_ty.clone(), false);
                        }
                        PatternKind::Int(_) => {
                            if self.unify(&Type::Int, &scr_ty).is_err() {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot match `Int` pattern against `{scr_ty}`"),
                                    arm.pattern.span,
                                ));
                            }
                        }
                        PatternKind::Bool(b) => {
                            if *b {
                                covered_true = true;
                            } else {
                                covered_false = true;
                            }
                            if self.unify(&Type::Bool, &scr_ty).is_err() {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot match `Bool` pattern against `{scr_ty}`"),
                                    arm.pattern.span,
                                ));
                            }
                        }
                        PatternKind::Str(_) => {
                            if self.unify(&Type::Str, &scr_ty).is_err() {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot match `Str` pattern against `{scr_ty}`"),
                                    arm.pattern.span,
                                ));
                            }
                        }
                        PatternKind::Some(binding) => {
                            covered_variants.insert("Some".into());
                            let inner = match &scr_ty {
                                Type::Option(t) => (**t).clone(),
                                _ => Type::Any,
                            };
                            self.define_var(binding.clone(), inner, false);
                        }
                        PatternKind::None => {
                            covered_variants.insert("None".into());
                        }
                        PatternKind::Ok(binding) => {
                            covered_variants.insert("Ok".into());
                            let inner = match &scr_ty {
                                Type::Result(ok, _) => (**ok).clone(),
                                _ => Type::Any,
                            };
                            self.define_var(binding.clone(), inner, false);
                        }
                        PatternKind::Err(binding) => {
                            covered_variants.insert("Err".into());
                            let inner = match &scr_ty {
                                Type::Result(_, err) => (**err).clone(),
                                _ => Type::Any,
                            };
                            self.define_var(binding.clone(), inner, false);
                        }
                        PatternKind::Enum {
                            enum_name,
                            variant,
                            bindings,
                        } => {
                            covered_variants.insert(variant.clone());
                            if let Some(einfo) = self.enums.get(enum_name).cloned() {
                                if let Some(vtys) = einfo.variants.get(variant) {
                                    if vtys.len() != bindings.len() {
                                        self.diagnostics.push(Diagnostic::error(
                                            format!(
                                                "variant `{display_enum_name}.{variant}` has {} field(s), pattern binds {}",
                                                vtys.len(),
                                                bindings.len(),
                                                display_enum_name = display_nominal_name(enum_name),
                                            ),
                                            arm.pattern.span,
                                        ));
                                    }
                                    for (b, ty) in bindings.iter().zip(vtys.iter()) {
                                        self.define_var(b.clone(), ty.clone(), false);
                                    }
                                } else {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("enum `{}` has no variant `{variant}`", display_nominal_name(enum_name)),
                                        arm.pattern.span,
                                    ));
                                }
                            }
                        }
                    }

                    let (arm_ty, arm_flow) = self.check_expr_flow(&arm.body, stmt_position);
                    self.pop_scope();

                    if arm_flow != ControlFlow::Returns {
                        all_arms_return = false;
                    }
                    if arm_flow == ControlFlow::Fallthrough {
                        all_arms_diverge = false;
                        if result_ty == Type::Never {
                            result_ty = arm_ty;
                        } else if self.unify(&result_ty, &arm_ty).is_err() {
                            let shown_r = self.resolve(&result_ty);
                            let shown_a = self.resolve(&arm_ty);
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "match arm type mismatch: expected `{shown_r}`, found `{shown_a}`"
                                ),
                                arm.body.span,
                            ));
                        } else {
                            result_ty = self.resolve(&result_ty);
                        }
                    }
                }

                // Determine exhaustiveness for all scrutinee types
                let is_exhaustive = if has_wildcard {
                    true
                } else {
                    match &scr_ty {
                        Type::Enum(ename) => {
                            if let Some(einfo) = self.enums.get(ename) {
                                einfo.variants.keys().all(|v| covered_variants.contains(v))
                            } else {
                                false
                            }
                        }
                        Type::Option(_) => {
                            covered_variants.contains("Some") && covered_variants.contains("None")
                        }
                        Type::Result(_, _) => {
                            covered_variants.contains("Ok") && covered_variants.contains("Err")
                        }
                        Type::Bool => covered_true && covered_false,
                        _ => false,
                    }
                };

                let resolved_result = self.resolve(&result_ty);
                let produces_value =
                    !stmt_position || !matches!(resolved_result, Type::Void | Type::Never);

                if !is_exhaustive {
                    match &scr_ty {
                        Type::Enum(ename) => {
                            if let Some(einfo) = self.enums.get(ename) {
                                let mut missing: Vec<&str> = einfo
                                    .variants
                                    .keys()
                                    .filter(|v| !covered_variants.contains(*v))
                                    .map(|s| s.as_str())
                                    .collect();
                                missing.sort();
                                if !missing.is_empty() {
                                    self.diagnostics.push(
                                        Diagnostic::error(
                                            format!(
                                                "non-exhaustive `match` on enum `{display_ename}`: missing {}",
                                                missing.join(", "),
                                                display_ename = display_nominal_name(ename),
                                            ),
                                            expr.span,
                                        )
                                        .with_help("handle all variants or add a `_ => ...` wildcard arm"),
                                    );
                                }
                            }
                        }
                        Type::Option(_) => {
                            self.diagnostics.push(Diagnostic::error(
                                "non-exhaustive `match` on `Option` (must cover `Some` and `None`)",
                                expr.span,
                            ));
                        }
                        Type::Result(_, _) => {
                            self.diagnostics.push(Diagnostic::error(
                                "non-exhaustive `match` on `Result` (must cover `Ok` and `Err`)",
                                expr.span,
                            ));
                        }
                        Type::Bool if produces_value => {
                            let missing = match (covered_true, covered_false) {
                                (false, false) => "`true` and `false`",
                                (false, true) => "`true`",
                                (true, false) => "`false`",
                                (true, true) => "",
                            };
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!("non-exhaustive `match` on `Bool`: missing {missing}"),
                                    expr.span,
                                )
                                .with_help("cover both `true` and `false`, or add a `_ => ...` wildcard arm"),
                            );
                        }
                        other if produces_value => {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    format!("non-exhaustive `match` on `{other}`"),
                                    expr.span,
                                )
                                .with_help("add a `_ => ...` wildcard arm to cover all remaining values"),
                            );
                        }
                        _ => {}
                    }
                }

                if is_exhaustive && all_arms_return {
                    return (Type::Never, ControlFlow::Returns);
                }
                if is_exhaustive && all_arms_diverge {
                    return (Type::Never, ControlFlow::LoopExit);
                }
                let final_ty = if resolved_result == Type::Never {
                    Type::Void
                } else {
                    resolved_result
                };
                return (final_ty, ControlFlow::Fallthrough);
            }
            ExprKind::Spawn(block) => {
                let prev_ctx = self.return_ctx.replace(ReturnContext::Inferred {
                    outcomes: Vec::new(),
                    kind: "spawn",
                });
                let prev_loop = std::mem::replace(&mut self.loop_depth, 0);
                let prev_breaks = std::mem::take(&mut self.loop_breaks);
                let prev_reach = std::mem::replace(&mut self.reachable, true);
                let prev_boundary = self.loop_boundary.replace("spawn");
                let (tail_ty, body_flow) = self.check_block_flow(block, false);
                self.loop_depth = prev_loop;
                self.loop_breaks = prev_breaks;
                self.reachable = prev_reach;
                self.loop_boundary = prev_boundary;
                let mut outcomes = match std::mem::replace(&mut self.return_ctx, prev_ctx) {
                    Some(ReturnContext::Inferred { outcomes, .. }) => outcomes,
                    _ => Vec::new(),
                };

                if body_flow == ControlFlow::Fallthrough {
                    if let Some(tail) = &block.tail {
                        outcomes.push((tail_ty, tail.span));
                    } else {
                        outcomes.push((Type::Void, block.span));
                    }
                }

                let inferred = self.unify_outcomes(outcomes, "spawn");
                Type::Task(Box::new(inferred))
            }
            ExprKind::Closure {
                params,
                return_type,
                body,
            } => self.check_closure_with_hints(params, return_type, body, &[]),
            ExprKind::Block(block) => return self.check_block_flow(block, stmt_position),
        };
        (ty, ControlFlow::Fallthrough)
    }

    fn check_lvalue_mutability(&mut self, object: &Expr, assign_span: Span) {
        fn root_ident(expr: &Expr) -> Option<(&str, Span)> {
            match &expr.kind {
                ExprKind::Ident(name) => Some((name.as_str(), expr.span)),
                ExprKind::Index { object, .. } | ExprKind::Field { object, .. } => {
                    root_ident(object)
                }
                _ => None,
            }
        }

        match root_ident(object) {
            Some((root_name, root_span)) => {
                if let Some(info) = self.lookup_var(root_name).cloned() {
                    if !info.mutable {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!("cannot mutate immutable variable `{root_name}`"),
                                root_span,
                            )
                            .with_label("immutable binding")
                            .with_help(format!(
                                "declare `{root_name}` with `var` to allow mutation"
                            )),
                        );
                    }
                }
            }
            None => {
                self.diagnostics.push(
                    Diagnostic::error(
                        "cannot assign to temporary or non-variable expression",
                        assign_span,
                    )
                    .with_help("bind the collection or struct to a `var` first"),
                );
            }
        }
    }

    fn check_closure_with_hints(
        &mut self,
        params: &[ClosureParam],
        return_type: &Option<TypeExpr>,
        body: &Expr,
        param_hints: &[Type],
    ) -> Type {
        let mut param_tys = Vec::with_capacity(params.len());
        let mut seen_params: HashMap<String, Span> = HashMap::new();
        self.push_scope();
        for (i, p) in params.iter().enumerate() {
            let hint = param_hints.get(i).cloned().unwrap_or_else(|| self.fresh_var());
            let ty = p
                .ty
                .as_ref()
                .map(|t| self.resolve_type(t))
                .unwrap_or(hint);
            if p.name != "_" {
                if let Some(&prev_span) = seen_params.get(&p.name) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!("duplicate parameter `{}` in closure", p.name),
                            p.span,
                        )
                        .with_related(
                            prev_span,
                            format!("first parameter `{}` declared here", p.name),
                        ),
                    );
                } else {
                    seen_params.insert(p.name.clone(), p.span);
                }
            }
            param_tys.push(ty.clone());
            self.define_var(p.name.clone(), ty, false);
        }
        let expected_ret = return_type.as_ref().map(|t| self.resolve_type(t));
        let prev_loop = std::mem::replace(&mut self.loop_depth, 0);
        let prev_breaks = std::mem::take(&mut self.loop_breaks);
        let prev_reach = std::mem::replace(&mut self.reachable, true);
        let prev_boundary = self.loop_boundary.replace("closure");

        let final_ret = if let Some(exp) = expected_ret {
            let prev_ctx = self.return_ctx.replace(ReturnContext::Expected {
                ty: exp.clone(),
                label: "closure".to_string(),
            });
            let (body_ty, body_flow) = self.check_expr_flow(
                body,
                exp == Type::Void && matches!(body.kind, ExprKind::Block(_)),
            );
            self.return_ctx = prev_ctx;

            if exp == Type::Void {
                if !body_flow.terminates_fn() {
                    let resolved_body = self.resolve(&body_ty);
                    if !matches!(resolved_body, Type::Void | Type::Never | Type::Error) {
                    let is_result = matches!(resolved_body, Type::Result(_, _));
                    let allowed_discard = matches!(body.kind, ExprKind::Block(_))
                        && !is_result
                        && Self::is_discardable_void_tail(body);
                        if !allowed_discard {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "closure return type mismatch: expected `Void`, found `{resolved_body}`"
                                ),
                                body.span,
                            ));
                        }
                    }
                }
            } else if exp != Type::Any {
                if body_flow.terminates_fn() {
                    // All paths returned via explicit `return` or diverged.
                } else if matches!(&body.kind, ExprKind::Block(b) if b.tail.is_none()) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!(
                                "missing return statement in closure: expected `{exp}`, not all paths return a value"
                            ),
                            body.span,
                        )
                        .with_label(format!("expected `{exp}`")),
                    );
                } else if self.unify(&exp, &body_ty).is_err() {
                    let shown = self.resolve(&body_ty);
                    self.diagnostics.push(Diagnostic::error(
                        format!("closure return type mismatch: expected `{exp}`, found `{shown}`"),
                        body.span,
                    ));
                }
            }
            exp
        } else {
            let prev_ctx = self.return_ctx.replace(ReturnContext::Inferred {
                outcomes: Vec::new(),
                kind: "closure",
            });
            let (body_ty, body_flow) = self.check_expr_flow(body, false);
            let mut outcomes = match std::mem::replace(&mut self.return_ctx, prev_ctx) {
                Some(ReturnContext::Inferred { outcomes, .. }) => outcomes,
                _ => Vec::new(),
            };
            if body_flow == ControlFlow::Fallthrough {
                outcomes.push((body_ty, body.span));
            }
            self.unify_outcomes(outcomes, "closure")
        };

        self.loop_depth = prev_loop;
        self.loop_breaks = prev_breaks;
        self.reachable = prev_reach;
        self.loop_boundary = prev_boundary;
        self.pop_scope();

        Type::Fn {
            params: param_tys,
            ret: Box::new(self.resolve(&final_ret)),
        }
    }

    fn check_callable_arg(
        &mut self,
        arg: &Expr,
        expected_params: &[Type],
        context: &str,
    ) -> Option<Type> {
        let fn_ty = match &arg.kind {
            ExprKind::Closure {
                params,
                return_type,
                body,
            } => self.check_closure_with_hints(params, return_type, body, expected_params),
            _ => self.check_expr(arg),
        };
        match fn_ty {
            Type::Fn { params, ret } => {
                if params.len() != expected_params.len() {
                    self.diagnostics.push(Diagnostic::error(
                        format!(
                            "`{context}` callback expects {} parameter(s), found {}",
                            expected_params.len(),
                            params.len()
                        ),
                        arg.span,
                    ));
                } else {
                    for (i, (p, exp)) in params.iter().zip(expected_params.iter()).enumerate() {
                        if !p.is_compatible(exp) {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "`{context}` callback parameter {} mismatch: expected `{exp}`, found `{p}`",
                                    i + 1
                                ),
                                arg.span,
                            ));
                        }
                    }
                }
                Some(*ret)
            }
            Type::Any => Some(Type::Any),
            other => {
                self.diagnostics.push(Diagnostic::error(
                    format!("`{context}` expects a function, found `{other}`"),
                    arg.span,
                ));
                None
            }
        }
    }

    fn check_builtin_call(&mut self, kind: BuiltinKind, args: &[Expr], call_span: Span) -> Type {
        let check_arity = |diags: &mut Vec<Diagnostic>, name: &str, expected: usize| -> bool {
            if args.len() != expected {
                diags.push(Diagnostic::error(
                    format!(
                        "`{name}` expects {expected} argument(s), found {}",
                        args.len()
                    ),
                    call_span,
                ));
                false
            } else {
                true
            }
        };

        match kind {
            BuiltinKind::Push => {
                if !check_arity(&mut self.diagnostics, "push", 2) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::List(Box::new(Type::Any));
                }
                let list_ty = self.check_expr(&args[0]);
                let val_ty = self.check_expr(&args[1]);
                match list_ty {
                    Type::List(elem) => match self.unify(&elem, &val_ty) {
                        Ok(merged) => Type::List(Box::new(merged)),
                        Err(()) => {
                            let shown_e = self.resolve(&elem);
                            let shown_v = self.resolve(&val_ty);
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot push `{shown_v}` into `List<{shown_e}>`"),
                                args[1].span,
                            ));
                            Type::List(Box::new(shown_e))
                        }
                    },
                    Type::Any | Type::Var(_) => Type::List(Box::new(self.resolve(&val_ty))),
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`push` expects a `List`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::List(Box::new(Type::Any))
                    }
                }
            }
            BuiltinKind::Len => {
                if !check_arity(&mut self.diagnostics, "len", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Int;
                }
                let arg_ty = self.check_expr(&args[0]);
                if !matches!(
                    arg_ty,
                    Type::Str | Type::List(_) | Type::Map(_, _) | Type::Any
                ) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`len` expects `Str`, `List`, or `Map`, found `{arg_ty}`"),
                        args[0].span,
                    ));
                }
                Type::Int
            }
            BuiltinKind::Contains => {
                if !check_arity(&mut self.diagnostics, "contains", 2) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Bool;
                }
                let col_ty = self.check_expr(&args[0]);
                let item_ty = self.check_expr(&args[1]);
                match col_ty {
                    Type::Str => {
                        if !Type::Str.is_compatible(&item_ty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("`contains` on `Str` expects `Str`, found `{item_ty}`"),
                                args[1].span,
                            ));
                        }
                    }
                    Type::List(elem) => {
                        if !elem.is_compatible(&item_ty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "`contains` on `List<{elem}>` expects `{elem}`, found `{item_ty}`"
                                ),
                                args[1].span,
                            ));
                        }
                    }
                    Type::Map(k, _) => {
                        if !k.is_compatible(&item_ty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("`contains` on `Map` expects key `{k}`, found `{item_ty}`"),
                                args[1].span,
                            ));
                        }
                    }
                    Type::Any => {}
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "`contains` expects `Str`, `List`, or `Map`, found `{other}`"
                            ),
                            args[0].span,
                        ));
                    }
                }
                Type::Bool
            }
            BuiltinKind::Keys => {
                if !check_arity(&mut self.diagnostics, "keys", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::List(Box::new(Type::Str));
                }
                let map_ty = self.check_expr(&args[0]);
                match map_ty {
                    Type::Map(_, _) | Type::Any | Type::Var(_) => Type::List(Box::new(Type::Str)),
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`keys` expects a `Map`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::List(Box::new(Type::Str))
                    }
                }
            }
            BuiltinKind::Channel => {
                if !check_arity(&mut self.diagnostics, "channel", 0) {
                    for a in args {
                        self.check_expr(a);
                    }
                }
                Type::Channel(Box::new(self.fresh_var()))
            }
            BuiltinKind::Map => {
                if !check_arity(&mut self.diagnostics, "map", 2) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::List(Box::new(Type::Any));
                }
                let list_ty = self.check_expr(&args[0]);
                let elem_ty = match list_ty {
                    Type::List(elem) => *elem,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`map` expects a `List`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::Any
                    }
                };
                let ret_ty = self
                    .check_callable_arg(&args[1], &[elem_ty], "map")
                    .unwrap_or(Type::Any);
                Type::List(Box::new(ret_ty))
            }
            BuiltinKind::Filter => {
                if !check_arity(&mut self.diagnostics, "filter", 2) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::List(Box::new(Type::Any));
                }
                let list_ty = self.check_expr(&args[0]);
                let elem_ty = match list_ty {
                    Type::List(elem) => *elem,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`filter` expects a `List`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::Any
                    }
                };
                if let Some(ret_ty) = self.check_callable_arg(&args[1], &[elem_ty.clone()], "filter") {
                    if !Type::Bool.is_compatible(&ret_ty) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`filter` predicate must return `Bool`, found `{ret_ty}`"),
                            args[1].span,
                        ));
                    }
                }
                Type::List(Box::new(elem_ty))
            }
            BuiltinKind::Reduce => {
                if !check_arity(&mut self.diagnostics, "reduce", 3) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Any;
                }
                let list_ty = self.check_expr(&args[0]);
                let elem_ty = match list_ty {
                    Type::List(elem) => *elem,
                    Type::Error | Type::Any => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`reduce` expects a `List`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::Any
                    }
                };
                let init_ty = self.check_expr(&args[1]);
                let ret_ty = self
                    .check_callable_arg(&args[2], &[init_ty.clone(), elem_ty], "reduce")
                    .unwrap_or(init_ty.clone());
                if !init_ty.is_compatible(&ret_ty) {
                    self.diagnostics.push(Diagnostic::error(
                        format!(
                            "`reduce` callback return type `{ret_ty}` is incompatible with accumulator `{init_ty}`"
                        ),
                        args[2].span,
                    ));
                }
                if init_ty == Type::Any {
                    ret_ty
                } else {
                    init_ty
                }
            }
            BuiltinKind::Send => {
                if !check_arity(&mut self.diagnostics, "send", 2) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Void;
                }
                let ch_ty = self.check_expr(&args[0]);
                let val_ty = self.check_expr(&args[1]);
                match ch_ty {
                    Type::Channel(inner) => {
                        if self.unify(&inner, &val_ty).is_err() {
                            let shown_i = self.resolve(&inner);
                            let shown_v = self.resolve(&val_ty);
                            let mut diag = Diagnostic::error(
                                format!("cannot send `{shown_v}` on `Channel<{shown_i}>`"),
                                args[1].span,
                            );
                            if let Some(help) = Self::dynamic_conversion_help(&shown_i, &shown_v) {
                                diag = diag.with_help(help);
                            }
                            self.diagnostics.push(diag);
                        }
                    }
                    Type::Any | Type::Var(_) => {}
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`send` expects a `Channel`, found `{other}`"),
                            args[0].span,
                        ));
                    }
                }
                Type::Void
            }
            BuiltinKind::Recv => {
                if !check_arity(&mut self.diagnostics, "recv", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Option(Box::new(self.fresh_var()));
                }
                let ch_ty = self.check_expr(&args[0]);
                match ch_ty {
                    Type::Channel(inner) => Type::Option(Box::new(self.resolve(&inner))),
                    Type::Any | Type::Var(_) => Type::Option(Box::new(self.fresh_var())),
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`recv` expects a `Channel`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::Option(Box::new(Type::Any))
                    }
                }
            }
            BuiltinKind::Close => {
                if !check_arity(&mut self.diagnostics, "close", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Void;
                }
                let ch_ty = self.check_expr(&args[0]);
                if !matches!(ch_ty, Type::Channel(_) | Type::Any | Type::Var(_)) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`close` expects a `Channel`, found `{ch_ty}`"),
                        args[0].span,
                    ));
                }
                Type::Void
            }
            BuiltinKind::Join => {
                if args.len() == 2 {
                    self.diagnostics.push(Diagnostic::error(
                        "`join` expects one task", call_span,
                    ).with_help("to join strings use `parts.join(separator)` or `join_strings(parts, separator)`"));
                    return Type::Error;
                }
                if !check_arity(&mut self.diagnostics, "join", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Any;
                }
                let task_ty = self.check_expr(&args[0]);
                match task_ty {
                    Type::Task(inner) => self.resolve(&inner),
                    Type::Any | Type::Var(_) => Type::Any,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`join` expects a `Task`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::Any
                    }
                }
            }
            BuiltinKind::HttpServe => {
                if !check_arity(&mut self.diagnostics, "http_serve", 2) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Result(Box::new(Type::Void), Box::new(Type::Str));
                }
                let port_ty = self.check_expr(&args[0]);
                if !Type::Int.is_compatible(&port_ty) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`http_serve` port must be `Int`, found `{port_ty}`"),
                        args[0].span,
                    ));
                }
                let req_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                if let Some(ret_ty) = self.check_callable_arg(&args[1], &[req_ty], "http_serve") {
                    let resolved_ret = self.resolve(&ret_ty);
                    match resolved_ret {
                        Type::Map(k, _) => {
                            if self.unify(&Type::Str, &k).is_err() {
                                let shown_k = self.resolve(&k);
                                self.diagnostics.push(Diagnostic::error(
                                    format!(
                                        "`http_serve` handler response `Map` must have `Str` keys, found `{shown_k}`"
                                    ),
                                    args[1].span,
                                ));
                            }
                        }
                        Type::Any | Type::Var(_) => {}
                        other => {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "`http_serve` handler must return a response `Map`, found `{other}`"
                                ),
                                args[1].span,
                            ));
                        }
                    }
                }
                Type::Result(Box::new(Type::Void), Box::new(Type::Str))
            }
            BuiltinKind::IntCast => {
                if !check_arity(&mut self.diagnostics, "int", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Int;
                }
                let ty = self.check_expr(&args[0]);
                if !matches!(ty, Type::Int | Type::Float | Type::Str | Type::Bool | Type::Any) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("cannot convert `{ty}` to `Int`"),
                        args[0].span,
                    ));
                }
                Type::Int
            }
            BuiltinKind::FloatCast => {
                if !check_arity(&mut self.diagnostics, "float", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Float;
                }
                let ty = self.check_expr(&args[0]);
                if !matches!(ty, Type::Int | Type::Float | Type::Str | Type::Any) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("cannot convert `{ty}` to `Float`"),
                        args[0].span,
                    ));
                }
                Type::Float
            }
            BuiltinKind::Exit => {
                if !check_arity(&mut self.diagnostics, "exit", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Never;
                }
                let ty = self.check_expr(&args[0]);
                if self.unify(&Type::Int, &ty).is_err() {
                    let shown = self.resolve(&ty);
                    self.diagnostics.push(Diagnostic::error(
                        format!("`exit` expects an `Int` exit code (0..=255), found `{shown}`"),
                        args[0].span,
                    ));
                }
                Type::Never
            }
            BuiltinKind::Eprintln => {
                if args.len() > 1 {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`eprintln` expects 0 or 1 argument(s), found {}", args.len()),
                        call_span,
                    ));
                }
                for a in args {
                    self.check_expr(a);
                }
                Type::Void
            }
        }
    }

    fn resolve_type(&mut self, te: &TypeExpr) -> Type {
        match &te.kind {
            TypeExprKind::Named(name) => match name.as_str() {
                "Int" => Type::Int,
                "Float" => Type::Float,
                "Bool" => Type::Bool,
                "Str" => Type::Str,
                // String was a legal user type in alpha.7. Explicit declarations win.
                "String" if !self.structs.contains_key(name) && !self.enums.contains_key(name) => Type::Str,
                "Void" => Type::Void,
                other => {
                    if self.structs.contains_key(other) {
                        Type::Struct(other.to_string())
                    } else if self.enums.contains_key(other) {
                        Type::Enum(other.to_string())
                    } else {
                        let local_suffix = format!("#{}", te.span.file_id);
                        let candidates = self.structs.keys().chain(self.enums.keys())
                            .filter(|n| !n.contains('#') || self.exported_types.contains(*n)
                                || n.ends_with(&local_suffix))
                            .map(|n| display_nominal_name(n).rsplit('.').next().unwrap_or(n));
                        let hint = spelling_hint(other, ["Int", "Float", "Bool", "Str", "String", "Void"]
                            .into_iter().chain(candidates));
                        self.diagnostics.push(name_error(
                            format!("unknown type `{}`", display_nominal_name(other)),
                            te.span,
                            "E0206",
                            hint,
                            "check the type declaration or run `ochre guide types`",
                        ));
                        Type::Any
                    }
                }
            },
            TypeExprKind::Qualified { module, name } => {
                self.diagnostics.push(Diagnostic::error(
                    format!("unknown module `{module}` in type `{module}.{name}`"),
                    te.span,
                ));
                Type::Any
            }
            TypeExprKind::List(inner) => Type::List(Box::new(self.resolve_type(inner))),
            TypeExprKind::Map(k, v) => Type::Map(
                Box::new(self.resolve_type(k)),
                Box::new(self.resolve_type(v)),
            ),
            TypeExprKind::Option(inner) => Type::Option(Box::new(self.resolve_type(inner))),
            TypeExprKind::Result(ok, err) => Type::Result(
                Box::new(self.resolve_type(ok)),
                Box::new(self.resolve_type(err)),
            ),
            TypeExprKind::Task(inner) => Type::Task(Box::new(self.resolve_type(inner))),
            TypeExprKind::Channel(inner) => Type::Channel(Box::new(self.resolve_type(inner))),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define_var(&mut self, name: String, ty: Type, mutable: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, VarInfo { ty, mutable });
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&VarInfo> {
        for scope in self.scopes.iter().rev() {
            if let Some(info) = scope.get(name) {
                return Some(info);
            }
        }
        None
    }
}

impl Default for TypeChecker {
    fn default() -> Self {
        Self::new()
    }
}

pub fn check(program: &Program) -> Vec<Diagnostic> {
    TypeChecker::new().check_program(program)
}

pub fn analyze(program: &Program) -> (SymbolTable, Vec<Diagnostic>) {
    let mut checker = TypeChecker::new();
    let diags = checker.check_program(program);
    (checker.symbol_table(), diags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochre_syntax::parse;

    #[test]
    fn catches_immutable_reassignment() {
        let src = r#"
            fn main() {
                let x = 10
                x = 20
            }
        "#;
        let (prog, pdiags) = parse(src);
        assert!(pdiags.is_empty());
        let tdiags = check(&prog);
        assert_eq!(tdiags.len(), 1);
        assert!(tdiags[0].message.contains("immutable"));
    }

    #[test]
    fn catches_non_exhaustive_match() {
        let src = r#"
            enum Color { Red, Green, Blue }
            fn name(c: Color) -> Str {
                return match c {
                    Color.Red => "red",
                }
            }
        "#;
        let (prog, pdiags) = parse(src);
        assert!(pdiags.is_empty());
        let tdiags = check(&prog);
        assert_eq!(tdiags.len(), 1);
        assert!(tdiags[0].message.contains("non-exhaustive"));
    }

    fn check_src(src: &str) -> Vec<Diagnostic> {
        let (prog, pdiags) = parse(src);
        assert!(pdiags.is_empty(), "parse failed: {pdiags:?}");
        check(&prog)
    }

    #[test]
    fn catches_push_type_mismatch_direct_empty_and_aliased() {
        let d1 = check_src("fn main() { let xs = [1, 2]\n let ys = push(xs, \"x\") }");
        assert!(!d1.is_empty(), "expected error for push([1,2], \"x\")");

        let d2 = check_src("fn main() { let xs: List<Int> = []\n let ys = push(xs, \"x\") }");
        assert!(!d2.is_empty(), "expected error for push on annotated empty List<Int>");

        let d3 = check_src("fn main() { let f = push\n let ys = f([1, 2], \"x\") }");
        assert!(!d3.is_empty(), "expected error for aliased push([1,2], \"x\")");

        let ok = check_src("fn main() { let xs: List<Int> = []\n let ys: List<Int> = push(xs, 1) }");
        assert!(ok.is_empty(), "unexpected diagnostics: {ok:?}");
    }

    #[test]
    fn catches_len_and_higher_order_builtin_mismatches() {
        let d_len = check_src("fn main() { let n = len(123) }");
        assert!(!d_len.is_empty(), "expected error for len(123)");

        let d_map_non_fn = check_src("fn main() { let ys = map([1, 2], 42) }");
        assert!(!d_map_non_fn.is_empty(), "expected error for map([1,2], 42)");

        let d_map_body = check_src("fn main() { let ys = map([1, 2], (x) => x + \"bad\") }");
        assert!(!d_map_body.is_empty(), "expected error for inferred closure param mismatch");

        let d_map_ret = check_src("fn main() { let ys: List<Str> = map([1, 2], (x) => x + 1) }");
        assert!(!d_map_ret.is_empty(), "expected error for List<Int> assigned to List<Str>");

        let d_filter = check_src("fn main() { let ys = filter([1, 2], (x: Int) => x + 1) }");
        assert!(!d_filter.is_empty(), "expected error for non-Bool filter predicate");

        let d_reduce = check_src("fn main() { let r = reduce([1, 2], 0, (a: Int, b: Int) => \"str\") }");
        assert!(!d_reduce.is_empty(), "expected error for incompatible reduce callback");

        let ok = check_src(r#"
            fn main() {
                let n = len("hi") + len([1, 2]) + len(#{"a": 1})
                let ys: List<Int> = map([1, 2, 3], (x) => x * 2)
                let evens: List<Int> = filter(ys, (x) => x > 2)
                let sum: Int = reduce(evens, 0, (a, b) => a + b)
                println(n + sum)
            }
        "#);
        assert!(ok.is_empty(), "unexpected diagnostics: {ok:?}");
    }

    #[test]
    fn catches_channel_type_mismatches() {
        let d_send = check_src(r#"
            fn main() {
                let ch: Channel<Int> = channel()
                send(ch, "bad")
            }
        "#);
        assert!(!d_send.is_empty(), "expected error sending Str on Channel<Int>");

        let d_recv = check_src(r#"
            fn main() {
                let ch: Channel<Int> = channel()
                let v: Str? = recv(ch)
            }
        "#);
        assert!(!d_recv.is_empty(), "expected error assigning Int? to Str?");

        let ok = check_src(r#"
            fn main() {
                let ch: Channel<Int> = channel()
                send(ch, 42)
                let v: Int? = recv(ch)
                close(ch)
            }
        "#);
        assert!(ok.is_empty(), "unexpected diagnostics: {ok:?}");
    }

    #[test]
    fn task_inference_explicit_implicit_conflicting_nested_and_fallthrough() {
        // Explicit return
        let d_exp_bad = check_src(r#"
            fn main() {
                let t = spawn { return 1 }
                let s: Str = join(t)
            }
        "#);
        assert!(!d_exp_bad.is_empty(), "expected error assigning Int to Str from explicit spawn return");

        let d_exp_ok = check_src(r#"
            fn main() {
                let t = spawn { return 1 }
                let n: Int = join(t)
            }
        "#);
        assert!(d_exp_ok.is_empty(), "unexpected diagnostics: {d_exp_ok:?}");

        // Implicit tail return
        let d_imp_bad = check_src(r#"
            fn main() {
                let t = spawn { 42 }
                let s: Str = join(t)
            }
        "#);
        assert!(!d_imp_bad.is_empty(), "expected error assigning Int to Str from implicit spawn return");

        // Conflicting returns
        let d_conflict = check_src(r#"
            fn main() {
                let t = spawn {
                    if true { return 1 } else { return "two" }
                }
            }
        "#);
        assert!(!d_conflict.is_empty(), "expected error for conflicting return types in spawn");

        // Nested spawn blocks
        let d_nested_bad = check_src(r#"
            fn main() {
                let t = spawn {
                    let inner = spawn { return "ok" }
                    return join(inner)
                }
                let n: Int = join(t)
            }
        "#);
        assert!(!d_nested_bad.is_empty(), "expected error for nested spawn returning Str assigned to Int");

        let d_nested_ok = check_src(r#"
            fn main() {
                let t = spawn {
                    let inner = spawn { return "ok" }
                    return join(inner)
                }
                let s: Str = join(t)
            }
        "#);
        assert!(d_nested_ok.is_empty(), "unexpected diagnostics: {d_nested_ok:?}");

        // Fallthrough path without returning a value
        let d_fallthrough = check_src(r#"
            fn main() {
                let t = spawn {
                    if true { return 1 }
                }
            }
        "#);
        assert!(!d_fallthrough.is_empty(), "expected error for spawn with partial return fallthrough");
    }

    #[test]
    fn enforces_deep_immutability_on_let_bindings() {
        let d_list = check_src("fn main() { let xs = [1, 2]\n xs[0] = 9 }");
        assert!(!d_list.is_empty(), "expected error mutating let list");

        let d_nested = check_src("fn main() { let rows = [[1, 2]]\n rows[0][1] = 7 }");
        assert!(!d_nested.is_empty(), "expected error mutating nested let list");

        let d_struct = check_src("struct P { x: Int }\n fn main() { let p = P { x: 1 }\n p.x = 2 }");
        assert!(!d_struct.is_empty(), "expected error mutating let struct field");

        let ok = check_src("struct P { x: Int }\n fn main() { var rows = [[1, 2]]\n rows[0][1] = 7\n var p = P { x: 1 }\n p.x = 2 }");
        assert!(ok.is_empty(), "unexpected diagnostics: {ok:?}");
    }

    #[test]
    fn validates_http_serve_handler_signature() {
        let d_arity = check_src("fn main() { let _ = http_serve(8080, () => #{ \"status\": 200 }) }");
        assert!(!d_arity.is_empty(), "expected error for 0-arg http_serve handler");

        let d_non_fn = check_src("fn main() { let _ = http_serve(8080, 42) }");
        assert!(!d_non_fn.is_empty(), "expected error for non-function http_serve handler");

        let d_ret = check_src("fn main() { let _ = http_serve(8080, (req) => \"oops\") }");
        assert!(!d_ret.is_empty(), "expected error for non-Map http_serve handler return");

        let ok_str = check_src("fn main() { let _ = http_serve(8080, (req) => #{ \"status\": \"200\", \"body\": \"ok\" }) }");
        assert!(ok_str.is_empty(), "unexpected diagnostics: {ok_str:?}");

        let ok_int = check_src("fn main() { let _ = http_serve(8080, (req) => #{ \"status\": 204 }) }");
        assert!(ok_int.is_empty(), "unexpected diagnostics: {ok_int:?}");

        let d_int_keys = check_src(r#"
            fn handle(req: Map<Str, Str>) -> Map<Int, Str> {
                return #{1: "not a response field"}
            }
            fn main() {
                let _ = http_serve(8080, handle)
            }
        "#);
        assert!(
            !d_int_keys.is_empty(),
            "expected error for Map<Int, Str> http_serve response map"
        );
    }

    #[test]
    fn d2_rejects_non_exhaustive_literal_matches_and_accepts_exhaustive() {
        let d_bool = check_src(r#"
            fn state(paid: Bool) -> Str {
                return match paid { true => "paid", }
            }
        "#);
        assert!(!d_bool.is_empty(), "expected non-exhaustive Bool match error");
        assert!(d_bool.iter().any(|d| d.message.contains("non-exhaustive")));

        let d_int = check_src(r#"
            fn label(code: Int) -> Str {
                return match code { 1 => "one", }
            }
        "#);
        assert!(!d_int.is_empty(), "expected non-exhaustive Int match error");

        let ok_bool = check_src(r#"
            fn state(paid: Bool) -> Str {
                return match paid { true => "paid", false => "unpaid", }
            }
        "#);
        assert!(ok_bool.is_empty(), "unexpected diagnostics: {ok_bool:?}");

        let ok_int = check_src(r#"
            fn label(code: Int) -> Str {
                return match code { 1 => "one", _ => "other", }
            }
        "#);
        assert!(ok_int.is_empty(), "unexpected diagnostics: {ok_int:?}");

        // Statement-only Void match on Int may omit wildcard, but must NOT prove function return
        let ok_stmt = check_src(r#"
            fn log(code: Int) {
                match code { 404 => println("missing"), }
            }
        "#);
        assert!(ok_stmt.is_empty(), "unexpected diagnostics for statement-only Void match: {ok_stmt:?}");

        let d_stmt_return = check_src(r#"
            fn bad(paid: Bool) -> Int {
                match paid { true => { return 1 }, }
            }
        "#);
        assert!(!d_stmt_return.is_empty(), "non-exhaustive match must not satisfy return path");
    }

    #[test]
    fn d3_rejects_incompatible_try_propagation_in_spawn() {
        // Result ? in plain Task<Int> (explicit return)
        let d1 = check_src(r#"
            fn read_stock() -> Int!Str { return Err("missing") }
            fn main() {
                let worker: Task<Int> = spawn {
                    let stock = read_stock()?
                    return stock + 1
                }
                let report: Int = join(worker)
            }
        "#);
        assert!(!d1.is_empty(), "expected error for Result ? in Task<Int>");

        // Result ? in plain Task<Int> (tail expression)
        let d2 = check_src(r#"
            fn read_stock() -> Int!Str { return Err("missing") }
            fn main() {
                let worker: Task<Int> = spawn {
                    let stock = read_stock()?
                    stock + 1
                }
            }
        "#);
        assert!(!d2.is_empty(), "expected error for Result ? with tail expr in Task<Int>");

        // Option ? in Result task
        let d3 = check_src(r#"
            fn find() -> Int? { return None }
            fn main() {
                let worker: Task<Int!Str> = spawn {
                    let x = find()?
                    return Ok(x)
                }
            }
        "#);
        assert!(!d3.is_empty(), "expected error for Option ? in Result task");

        // Incompatible error payload
        let d4 = check_src(r#"
            fn fail_int() -> Int!Int { return Err(7) }
            fn main() {
                let worker: Task<Int!Str> = spawn {
                    let x = fail_int()?
                    return Ok(x)
                }
            }
        "#);
        assert!(!d4.is_empty(), "expected error for Int error in Str Result task");

        // Valid Result propagation in spawn (explicit return and tail)
        let ok = check_src(r#"
            fn read_stock() -> Int!Str { return Ok(5) }
            fn main() {
                let w1: Task<Int!Str> = spawn {
                    let s = read_stock()?
                    return Ok(s + 1)
                }
                let w2: Task<Int!Str> = spawn {
                    let s = read_stock()?
                    Ok(s + 1)
                }
                let r1: Int!Str = join(w1)
                let r2: Int!Str = join(w2)
            }
        "#);
        assert!(ok.is_empty(), "unexpected diagnostics for valid spawn ?: {ok:?}");
    }

    #[test]
    fn d4_isolates_loop_control_in_spawn_and_closures() {
        let d_spawn_break = check_src(r#"
            fn main() {
                for i in [1, 2] {
                    let w = spawn { break }
                    join(w)
                }
            }
        "#);
        assert!(!d_spawn_break.is_empty(), "expected error for break in spawn");

        let d_spawn_cont = check_src(r#"
            fn main() {
                for i in [1, 2] {
                    let w = spawn { continue }
                    join(w)
                }
            }
        "#);
        assert!(!d_spawn_cont.is_empty(), "expected error for continue in spawn");

        let d_closure_break = check_src(r#"
            fn main() {
                for i in [1, 2] {
                    let f = () => { break }
                    f()
                }
            }
        "#);
        assert!(!d_closure_break.is_empty(), "expected error for break in closure");

        let ok_local_loop = check_src(r#"
            fn main() {
                let w = spawn {
                    var n = 0
                    for i in 0..5 {
                        if i == 3 { break }
                        n += i
                    }
                    return n
                }
                let res: Int = join(w)
            }
        "#);
        assert!(ok_local_loop.is_empty(), "unexpected diagnostics: {ok_local_loop:?}");
    }

    #[test]
    fn d6_and_d7_unified_control_flow_and_closure_returns() {
        // D6: exhaustive if/else and enum match explicit returns
        let ok_if = check_src(r#"
            fn quote(large: Bool) -> Int {
                if large {
                    return 1200
                } else {
                    return 800
                }
            }
        "#);
        assert!(ok_if.is_empty(), "unexpected diagnostics for exhaustive if/else: {ok_if:?}");

        let ok_enum = check_src(r#"
            enum Mode { Pickup, Delivery }
            fn fee(m: Mode) -> Int {
                match m {
                    Mode.Pickup => { return 0 },
                    Mode.Delivery => { return 500 },
                }
            }
        "#);
        assert!(ok_enum.is_empty(), "unexpected diagnostics for exhaustive match returns: {ok_enum:?}");

        // Genuine missing return must still be rejected
        let d_missing = check_src(r#"
            fn bad(flag: Bool) -> Int {
                if flag { return 1 }
            }
        "#);
        assert!(!d_missing.is_empty(), "expected missing return diagnostic");
        assert!(d_missing.iter().any(|d| d.message.contains("missing return")));

        // Loop break/continue must NOT prove enclosing function cannot fall through
        let d_loop_break = check_src(r#"
            fn bad_loop() -> Int {
                for i in 0..5 {
                    if i == 2 { break } else { return 1 }
                }
            }
        "#);
        assert!(!d_loop_break.is_empty(), "loop break must not prove function returns");

        // D7: annotated and unannotated closures with explicit return
        let ok_closures = check_src(r#"
            fn main() {
                let f = (n: Int) -> Int => {
                    return n + 1
                }
                let g = (n: Int) => {
                    if n > 0 { return n } else { return 0 }
                }
                let a: Int = f(5)
                let b: Int = g(3)
            }
        "#);
        assert!(ok_closures.is_empty(), "unexpected diagnostics for closure returns: {ok_closures:?}");

        let d_closure_bad = check_src(r#"
            fn main() {
                let f = (n: Int) -> Int => {
                    return "wrong"
                }
            }
        "#);
        assert!(!d_closure_bad.is_empty(), "expected error for wrong closure return type");
    }

    #[test]
    fn phase15_keys_channel_invariance_map_compound_and_main_signature() {
        // 1.5a: keys() returns List<Str>
        let d_keys = check_src(r#"
            fn main() {
                let m: Map<Int, Str> = #{1: "a"}
                let ks: List<Int> = keys(m)
            }
        "#);
        assert!(!d_keys.is_empty(), "keys() on Map<Int, Str> returns List<Str>, not List<Int>");

        let ok_keys = check_src(r#"
            fn main() {
                let m: Map<Int, Str> = #{1: "a"}
                let ks: List<Str> = keys(m)
            }
        "#);
        assert!(ok_keys.is_empty(), "unexpected diagnostics: {ok_keys:?}");

        // 1.5b: Channel aliasing & invariant unification
        let d_alias = check_src(r#"
            fn main() {
                let ch = channel()
                let ci: Channel<Int> = ch
                let cs: Channel<Str> = ch
            }
        "#);
        assert!(!d_alias.is_empty(), "expected channel aliasing error");

        let d_send_recv = check_src(r#"
            fn main() {
                let ch = channel()
                send(ch, 42)
                let s: Str? = recv(ch)
            }
        "#);
        assert!(!d_send_recv.is_empty(), "expected mismatch between send(Int) and recv(Str?)");

        // 1.5c: Map compound assignment rejected
        let d_map_comp = check_src(r#"
            fn main() {
                var m = #{"a": 1}
                m["a"] += 2
            }
        "#);
        assert!(!d_map_comp.is_empty(), "expected error for Map compound assignment");

        // D9 & Fallible main signature checks
        let d_main_param = check_src("fn main(x: Int) { println(x) }");
        assert!(!d_main_param.is_empty(), "expected error for parameterized main");

        let d_main_int = check_src("fn main() -> Int { return 0 }");
        assert!(!d_main_int.is_empty(), "expected error for Int-returning main");

        let ok_main_res = check_src("fn main() -> Void!Str { return Ok(println(\"hi\")) }");
        assert!(ok_main_res.is_empty(), "Result-returning main should be valid: {ok_main_res:?}");
    }

    #[test]
    fn p2_literal_while_true_and_diverging_subexpressions() {
        // P2: spawn { while true { return 7 } }
        let ok_spawn = check_src(r#"
            fn main() {
                let task = spawn {
                    while true {
                        return 7
                    }
                }
                let n: Int = join(task)
            }
        "#);
        assert!(ok_spawn.is_empty(), "unexpected diagnostics for while true spawn: {ok_spawn:?}");

        // Named function with while true { return 7 }
        let ok_fn = check_src(r#"
            fn seven() -> Int {
                while true {
                    return 7
                }
            }
        "#);
        assert!(ok_fn.is_empty(), "unexpected diagnostics for while true fn: {ok_fn:?}");

        // Reachable break inside while true MUST still be rejected as possible fallthrough
        let d_break = check_src(r#"
            fn maybe(flag: Bool) -> Int {
                while true {
                    if flag { break }
                    return 7
                }
            }
        "#);
        assert!(!d_break.is_empty(), "while true with reachable break must not satisfy Int return");

        // Unreachable break after return does NOT make while true fall through
        let ok_unreachable_break = check_src(r#"
            fn always() -> Int {
                while true {
                    return 7
                    break
                }
            }
        "#);
        assert!(ok_unreachable_break.is_empty(), "unreachable break should not cause fallthrough: {ok_unreachable_break:?}");

        // Exhaustive returning branches inside call arguments
        let ok_call_arg = check_src(r#"
            fn sink(x: Int) {}
            fn decide(flag: Bool) -> Int {
                sink(if flag { return 1 } else { return 2 })
            }
        "#);
        assert!(ok_call_arg.is_empty(), "diverging call argument should satisfy return: {ok_call_arg:?}");

        // Short-circuit RHS returning does NOT prove enclosing function cannot fall through
        let d_short_circuit = check_src(r#"
            fn bad_sc(flag: Bool) -> Int {
                let _ = flag && (if flag { return 1 } else { return 2 })
            }
        "#);
        assert!(!d_short_circuit.is_empty(), "short-circuit RHS must not prove function returns");
    }

    #[test]
    fn duplicate_declarations_and_namespace_policy_issue_8() {
        // 1. Duplicate top-level functions (same signature) with related span
        let d_fn = check_src("fn fee() -> Int { return 10 }\nfn fee() -> Int { return 20 }\nfn main() { println(fee()) }\n");
        assert_eq!(d_fn.len(), 1, "{d_fn:?}");
        assert!(d_fn[0].message.contains("duplicate function declaration `fee`"), "{d_fn:?}");
        assert_eq!(d_fn[0].related.len(), 1, "expected secondary span for first def: {d_fn:?}");

        // 2. Duplicate top-level functions (different signature)
        let d_fn_diff = check_src("fn f(x: Int) -> Int { return x }\nfn f(x: Str) -> Str { return x }\n");
        assert!(d_fn_diff.iter().any(|d| d.message.contains("duplicate function declaration `f`")), "{d_fn_diff:?}");

        // 3. Duplicate struct, duplicate enum, cross-kind struct/enum collision
        let d_struct = check_src("struct S { a: Int }\nstruct S { b: Str }\n");
        assert!(d_struct.iter().any(|d| d.message.contains("duplicate type declaration `S`")), "{d_struct:?}");
        let d_enum = check_src("enum E { A }\nenum E { B }\n");
        assert!(d_enum.iter().any(|d| d.message.contains("duplicate type declaration `E`")), "{d_enum:?}");
        let d_cross = check_src("struct Thing { x: Int }\nenum Thing { A }\n");
        assert!(d_cross.iter().any(|d| d.message.contains("duplicate type declaration `Thing`")), "{d_cross:?}");

        // 4. Duplicate struct field, enum variant, impl method, fn param, closure param
        let d_field = check_src("struct S { x: Int, x: Str }\n");
        assert!(d_field.iter().any(|d| d.message.contains("duplicate field `x`")), "{d_field:?}");
        let d_var = check_src("enum E { A, A(Int) }\n");
        assert!(d_var.iter().any(|d| d.message.contains("duplicate variant `A`")), "{d_var:?}");
        let d_meth = check_src("struct S { x: Int }\nimpl S { fn m(self: S) {} fn m(self: S) {} }\n");
        assert!(d_meth.iter().any(|d| d.message.contains("duplicate method `m`")), "{d_meth:?}");
        let d_param = check_src("fn f(a: Int, a: Int) -> Int { return a }\n");
        assert!(d_param.iter().any(|d| d.message.contains("duplicate parameter `a`")), "{d_param:?}");
        let d_cparam = check_src("fn main() { let c = (x: Int, x: Int) => x }\n");
        assert!(d_cparam.iter().any(|d| d.message.contains("duplicate parameter `x`")), "{d_cparam:?}");

        // 5. Reserved built-in type names and built-in function names
        let d_res_type = check_src("struct Int { v: Int }\n");
        assert!(d_res_type.iter().any(|d| d.message.contains("reserved built-in type name")), "{d_res_type:?}");
        let d_builtin_fn = check_src("fn println(x: Int) {}\n");
        assert!(d_builtin_fn.iter().any(|d| d.message.contains("conflicts with built-in function")), "{d_builtin_fn:?}");

        // 6. Top-level variable collisions (with fn and duplicate top-level let)
        let d_var_fn = check_src("fn foo() -> Int { return 1 }\nlet foo = 2\n");
        assert!(d_var_fn.iter().any(|d| d.message.contains("conflicts with function `foo`")), "{d_var_fn:?}");
        let d_dup_top = check_src("let x = 1\nlet x = 2\n");
        assert!(d_dup_top.iter().any(|d| d.message.contains("duplicate top-level variable `x`")), "{d_dup_top:?}");

        // 7. Positive controls: impl method named like builtin, local lexical shadowing, local var named like builtin
        let ok = check_src(r#"
            struct Bag { n: Int }
            impl Bag {
                fn len(self: Bag) -> Int { return self.n }
            }
            fn main() {
                let x = 1
                if true {
                    let x = "shadowed"
                    let len = 42
                    println(x)
                    println(len)
                }
                let b = Bag { n: x }
                println(b.len())
            }
        "#);
        assert!(ok.is_empty(), "valid shadowing & method named len must pass: {ok:?}");
    }

    #[test]
    fn issue_12_explicit_dynamic_to_concrete_boundaries() {
        // 1. Chet's exact Channel<Int> dynamic-send repro MUST be rejected with actionable `as_int` help
        let d_chan = check_src(r#"
            fn main() {
                let ch: Channel<Int> = channel()
                let object = json_parse('{"quantity":"twenty"}') ?? #{}
                let quantity = object["quantity"] ?? 1
                send(ch, quantity)
                let value: Int = recv(ch) ?? 0
                println(value)
            }
        "#);
        assert!(!d_chan.is_empty(), "dynamic value must not enter Channel<Int> implicitly");
        assert!(
            d_chan.iter().any(|d| d.help.as_deref().is_some_and(|h| h.contains("as_int"))),
            "expected actionable as_int help: {d_chan:?}"
        );

        // 2. Checked extraction via as_int() passes cleanly
        let ok_chan = check_src(r#"
            fn main() {
                let ch: Channel<Int> = channel()
                let raw = json_parse('{"quantity":20}') ?? #{}
                let obj = as_map(raw) ?? #{}
                let qty = as_int(obj["quantity"] ?? None) ?? 1
                send(ch, qty)
                let value: Int = recv(ch) ?? 0
                println(value)
            }
        "#);
        assert!(ok_chan.is_empty(), "checked extraction into Channel<Int> must pass: {ok_chan:?}");

        // 3. Direct let annotation, reassignment, fn arg, fn return, struct field, enum payload, branch merge
        let rejected_cases = [
            "fn main() { let d = json_parse('1') ?? 0\n let x: Int = d }",
            "fn main() { var x = 1\n let d = json_parse('1') ?? 0\n x = d }",
            "fn takes_int(x: Int) {}\nfn main() { let d = json_parse('1') ?? 0\n takes_int(d) }",
            "fn ret_int() -> Int { let d = json_parse('1') ?? 0\n return d }",
            "struct Boxed { v: Int }\nfn main() { let d = json_parse('1') ?? 0\n let _ = Boxed { v: d } }",
            "enum E { Num(Int) }\nfn main() { let d = json_parse('1') ?? 0\n let _ = E.Num(d) }",
            "fn main() { let d = json_parse('1') ?? 0\n let _ = if true { 1 } else { d } }",
            // Nested type laundering: List<Dynamic> -> List<Int>, Map<Str, Dynamic> -> Map<Str, Int>
            "fn main() { let xs = as_list(json_parse('[1]') ?? []) ?? []\n let ys: List<Int> = xs }",
            "fn main() { let m = as_map(json_parse('{}') ?? #{}) ?? #{}\n let m2: Map<Str, Int> = m }",
            // Dynamic channel inference laundering: unannotated channel() + dynamic send -> Channel<Int>
            "fn main() { let ch = channel()\n let d = json_parse('1') ?? 0\n send(ch, d)\n let ci: Channel<Int> = ch }",
            // Dynamic list inference laundering: [] + push(xs, dyn) -> List<Int>
            "fn main() { let xs = []\n let d = json_parse('1') ?? 0\n let ys = push(xs, d)\n let zs: List<Int> = ys }",
        ];
        for (idx, src) in rejected_cases.iter().enumerate() {
            let diags = check_src(src);
            assert!(
                !diags.is_empty(),
                "case {idx} should reject implicit dynamic-to-concrete conversion:\n{src}"
            );
        }

        // 4. Positive controls: polymorphic builtins, examples/json_and_tests.och pattern, empty inference, http_serve
        let ok_poly = check_src(r#"
            fn extract_name(raw: Str) -> Str!Str {
                let data = json_parse(raw)?
                let name = data["name"] ?? "anonymous"
                return Ok(str(name))
            }
            fn handle(req: Map<Str, Str>) -> Map<Str, Str> {
                return #{"body": req["path"] ?? "/"}
            }
            fn main() {
                let xs: List<Int> = []
                let ys = push(xs, 1)
                let doubled = map(ys, (n: Int) => n * 2)
                println(doubled)
                let _ = http_serve(8080, handle)
                println(extract_name('{"name":"ochre"}'))
            }
        "#);
        assert!(ok_poly.is_empty(), "valid polymorphic/checked patterns must pass: {ok_poly:?}");
    }

    #[test]
    fn expression_signatures_are_checked() {
        assert!(check_src("fn twice(n: Int) => n * 2\nlet x: Str = twice(1)").len() > 0);
        assert!(check_src("fn looped(n: Int) => looped(n)").iter()
            .any(|d| d.message.contains("explicit return type")));
        assert!(!check_src("fn main() => 4").is_empty());
        assert!(!check_src("fn f(x: Int) => g()\nfn g() => x").is_empty());
        assert!(check_src("struct P { x: Int }\nimpl P { fn get(self) => self.x }\nlet x: Int = P { x: 1 }.get()").is_empty());
    }

    #[test]
    fn suggests_only_unambiguous_visible_names() {
        let errors = check_src("var count = 1\nconut = 2");
        assert_eq!(errors[0].help.as_deref(), Some("did you mean `count`?"));
        let errors = check_src("members = 2");
        assert!(errors[0].help.as_ref().unwrap().contains("var members"));
        let errors = check_src("pritnln(42)");
        assert_eq!(errors[0].help.as_deref(), Some("did you mean `println`?"));
        let errors = check_src("let price = 1\nprintln(prcie)");
        assert_eq!(errors[0].help.as_deref(), Some("did you mean `price`?"));
        let errors = check_src("let cat = 1\nlet car = 2\nprintln(cap)");
        assert!(errors[0].help.is_none());
    }

    #[test]
    fn shorthand_uses_lexical_types_and_reports_field_names() {
        let src = "struct Box { item: Int }
let item = 2
Box { item: 1, item }";
        let errors = check_src(src);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].span.start, src.rfind("item").unwrap());
        assert_eq!(errors[0].related[0].0.start, src.find("item: 1").unwrap());
        assert!(!check_src("struct Box { item: Int }
Box { item }").is_empty());
        assert!(!check_src("struct Box { item: Int }
let item = false
Box { item }").is_empty());
    }

    #[test]
    fn rejects_duplicate_struct_initializer_fields_with_secondary_span() {
        let dup = check_src(r#"
            struct Point { x: Int, y: Int }
            fn main() {
                let p = Point { x: 1, y: 2, x: 3 }
                println(p.x)
            }
        "#);
        assert_eq!(dup.len(), 1, "expected 1 duplicate field diagnostic: {dup:?}");
        assert!(
            dup[0].message.contains("duplicate field `x` in struct `Point` initializer"),
            "unexpected message: {}",
            dup[0].message
        );
        assert_eq!(
            dup[0].related.len(),
            1,
            "expected secondary span pointing to first initializer: {:?}",
            dup[0]
        );
        assert!(dup[0].span.start > dup[0].related[0].0.start);

        // Valid initializer with lexical shadowing of local variable matching field name must pass
        let ok = check_src(r#"
            struct Point { x: Int, y: Int }
            fn main() {
                let x = 10
                {
                    let x = 20
                    let p = Point { x: x, y: 30 }
                    println(p.x + p.y)
                }
            }
        "#);
        assert!(ok.is_empty(), "valid initializer with shadowing must pass: {ok:?}");
    }

    #[test]
    fn issue_18_void_return_semantics() {
        // 1. Explicit Void expression bodies rejecting non-Void expressions (including calls)
        for bad in [
            "fn f() -> Void => 4\nsay(f())",
            "fn calculate() => 42\nfn f() -> Void => calculate()",
            "fn f() -> Void { 4 }",
            "fn f() { 4 }",
            "fn f() -> Void { let x = 1\n x + 2 }",
            "fn f() -> Void { return 4 }",
            "fn f(flag: Bool) -> Void { if flag { 1 } else { 2 } }",
            "fn f(opt: Int?) -> Void { match opt { Some(v) => v, None => 0 } }",
            "struct S { x: Int }\nimpl S { fn bad(self) -> Void => self.x }",
            "struct S { x: Int }\nimpl S { fn bad(self) -> Void { self.x } }",
            "let c = (x: Int) -> Void => x + 1",
            "let c = (x: Int) -> Void => { x + 1 }",
            "fn fail() -> Int!Str => Err(\"boom\")\nfn main() { fail() }",
            "fn fail() -> Int!Str => Err(\"boom\")\ntest \"swallowed\" { fail() }",
            "fn fail() -> Int!Str => Err(\"boom\")\nfn test_swallowed() { fail() }",
        ] {
            let errs = check_src(bad);
            assert!(!errs.is_empty(), "expected Void return error for:\n{bad}");
        }

        // Terminating branch with unreachable value tail + explicit `let _ = fail()` must pass
        let ok_flow = check_src(r#"
            fn calc() => 42
            fn fail() -> Int!Str => Err("boom")
            fn f(flag: Bool) -> Void {
                if flag { return; 1 } else { calc() }
            }
            fn main() {
                f(true)
                let _ = fail()
            }
        "#);
        assert!(ok_flow.is_empty(), "terminating branch & explicit discard must pass: {ok_flow:?}");

        // 2. Valid Void functions, discarded calls, diverging expressions, inferred returns, closures
        let ok = check_src(r#"
            fn calculate() => 42
            fn log_msg(s: Str) -> Void => say(s)
            fn bail() -> Void => exit(1)
            fn process() -> Void {
                calculate()
            }
            fn implicit_void() {
                calculate()
            }
            fn early_ret(flag: Bool) -> Void {
                if flag {
                    return
                }
                calculate()
            }
            fn branch_calls(flag: Bool) -> Void {
                if flag {
                    calculate()
                } else {
                    calculate()
                }
            }
            fn match_calls(opt: Int?) -> Void {
                match opt {
                    Some(_) => calculate(),
                    None => calculate(),
                }
            }
            struct Counter { n: Int }
            impl Counter {
                fn bump(self) => self.n + 1
                fn touch(self) -> Void {
                    self.bump()
                }
                fn announce(self) -> Void => say(self.n)
            }
            fn main() {
                let c_void_expr = (x: Int) -> Void => say(x)
                let c_void_block = (x: Int) -> Void => {
                    calculate()
                }
                let c_inferred_block = (x: Int) => {
                    x + 1
                }
                let n: Int = c_inferred_block(5)
                c_void_expr(n)
                c_void_block(n)
                process()
                implicit_void()
                early_ret(false)
                branch_calls(true)
                match_calls(Some(1))
                let ctr = Counter { n: 3 }
                ctr.touch()
                ctr.announce()
            }
        "#);
        assert!(ok.is_empty(), "valid Void patterns must pass: {ok:?}");
    }
}
