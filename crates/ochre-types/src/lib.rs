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
    Send,
    Recv,
    Close,
    Join,
    HttpServe,
    IntCast,
    FloatCast,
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
            BuiltinKind::Send => "send",
            BuiltinKind::Recv => "recv",
            BuiltinKind::Close => "close",
            BuiltinKind::Join => "join",
            BuiltinKind::HttpServe => "http_serve",
            BuiltinKind::IntCast => "int",
            BuiltinKind::FloatCast => "float",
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
    /// Polymorphic / unresolved hole (e.g., `None`, empty `[]`, `json_parse`, or error recovery).
    Any,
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
            Type::Struct(n) | Type::Enum(n) => write!(f, "{n}"),
            Type::Fn { params, ret } => {
                let ps: Vec<String> = params.iter().map(|p| p.to_string()).collect();
                write!(f, "fn({}) -> {ret}", ps.join(", "))
            }
            Type::Builtin(b) => write!(f, "{b}"),
            Type::Any => write!(f, "_"),
        }
    }
}

impl Type {
    pub fn is_compatible(&self, other: &Type) -> bool {
        if matches!(self, Type::Any) || matches!(other, Type::Any) {
            return true;
        }
        match (self, other) {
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

#[derive(Debug, Clone)]
struct VarInfo {
    ty: Type,
    mutable: bool,
}

#[derive(Debug, Clone)]
struct StructInfo {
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
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    functions: HashMap<String, (Vec<Type>, Type)>,
    builtins: HashMap<String, BuiltinKind>,
    methods: HashMap<(String, String), (Vec<Type>, Type)>,
    scopes: Vec<HashMap<String, VarInfo>>,
    current_return: Option<Type>,
    spawn_returns: Option<Vec<(Type, Span)>>,
    loop_depth: usize,
    diagnostics: Vec<Diagnostic>,
}

impl TypeChecker {
    pub fn new() -> Self {
        let mut checker = Self {
            structs: HashMap::new(),
            enums: HashMap::new(),
            functions: HashMap::new(),
            builtins: HashMap::new(),
            methods: HashMap::new(),
            scopes: vec![HashMap::new()],
            current_return: None,
            spawn_returns: None,
            loop_depth: 0,
            diagnostics: Vec::new(),
        };
        checker.register_builtins();
        checker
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
                Type::Result(Box::new(Type::Any), Box::new(Type::Str)),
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
            ("send", BuiltinKind::Send),
            ("recv", BuiltinKind::Recv),
            ("close", BuiltinKind::Close),
            ("join", BuiltinKind::Join),
            ("http_serve", BuiltinKind::HttpServe),
            ("int", BuiltinKind::IntCast),
            ("float", BuiltinKind::FloatCast),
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
        // Pass 1: register struct & enum names
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    self.structs.insert(
                        s.name.clone(),
                        StructInfo {
                            fields: HashMap::new(),
                        },
                    );
                }
                Item::Enum(e) => {
                    self.enums.insert(
                        e.name.clone(),
                        EnumInfo {
                            variants: HashMap::new(),
                        },
                    );
                }
                _ => {}
            }
        }

        // Pass 2: resolve struct fields, enum variants, and function signatures
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    let mut fields = HashMap::new();
                    for f in &s.fields {
                        let ty = self.resolve_type(&f.ty);
                        fields.insert(f.name.clone(), ty);
                    }
                    self.structs.insert(s.name.clone(), StructInfo { fields });
                }
                Item::Enum(e) => {
                    let mut variants = HashMap::new();
                    for v in &e.variants {
                        let tys = v.fields.iter().map(|t| self.resolve_type(t)).collect();
                        variants.insert(v.name.clone(), tys);
                    }
                    self.enums.insert(e.name.clone(), EnumInfo { variants });
                }
                Item::Fn(f) => {
                    let params = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                    let ret = f
                        .return_type
                        .as_ref()
                        .map(|t| self.resolve_type(t))
                        .unwrap_or(Type::Void);
                    self.builtins.remove(&f.name);
                    self.functions.insert(f.name.clone(), (params, ret));
                }
                Item::Impl(imp) => {
                    if !self.structs.contains_key(&imp.target) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot implement methods for unknown struct `{}`", imp.target),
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
                        self.methods
                            .insert((imp.target.clone(), m.name.clone()), (params, ret));
                    }
                }
                Item::Import { .. } | Item::Stmt(_) => {}
            }
        }

        // Pass 3: type-check function bodies, impl methods, and top-level statements
        for item in &program.items {
            match item {
                Item::Fn(f) => self.check_fn(f, None),
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        self.check_fn(m, Some(&imp.target));
                    }
                }
                Item::Stmt(stmt) => self.check_stmt(stmt),
                Item::Struct(_) | Item::Enum(_) | Item::Import { .. } => {}
            }
        }

        std::mem::take(&mut self.diagnostics)
    }

    fn check_fn(&mut self, f: &FnDef, impl_target: Option<&str>) {
        let (param_tys, ret_ty) = if let Some(target) = impl_target {
            self.methods
                .get(&(target.to_string(), f.name.clone()))
                .cloned()
                .unwrap_or_else(|| (vec![], Type::Void))
        } else {
            self.functions
                .get(&f.name)
                .cloned()
                .unwrap_or_else(|| (vec![], Type::Void))
        };

        self.push_scope();
        for (p, ty) in f.params.iter().zip(param_tys.into_iter()) {
            self.define_var(p.name.clone(), ty, false);
        }

        let prev_ret = self.current_return.replace(ret_ty.clone());
        let prev_spawn = self.spawn_returns.take();
        let body_ty = self.check_block(&f.body);
        self.spawn_returns = prev_spawn;
        self.current_return = prev_ret;
        self.pop_scope();

        if ret_ty != Type::Void && f.body.tail.is_some() && !ret_ty.is_compatible(&body_ty) {
            self.diagnostics.push(
                Diagnostic::error(
                    format!(
                        "function `{}` expects return type `{ret_ty}`, found `{body_ty}`",
                        f.name
                    ),
                    f.body.span,
                )
                .with_label(format!("expected `{ret_ty}`")),
            );
        }
    }

    fn check_block(&mut self, block: &Block) -> Type {
        self.push_scope();
        for stmt in &block.stmts {
            self.check_stmt(stmt);
        }
        let ty = if let Some(tail) = &block.tail {
            self.check_expr(tail)
        } else {
            Type::Void
        };
        self.pop_scope();
        ty
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Let {
                name,
                mutable,
                ty,
                value,
            } => {
                let val_ty = self.check_expr(value);
                let final_ty = if let Some(ann) = ty {
                    let ann_ty = self.resolve_type(ann);
                    if !ann_ty.is_compatible(&val_ty) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!("type mismatch: expected `{ann_ty}`, found `{val_ty}`"),
                                value.span,
                            )
                            .with_label(format!("expected `{ann_ty}`")),
                        );
                    }
                    ann_ty
                } else {
                    val_ty
                };
                self.define_var(name.clone(), final_ty, *mutable);
            }
            StmtKind::Assign { target, op, value } => {
                let val_ty = self.check_expr(value);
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
                            if !info.ty.is_compatible(&val_ty) {
                                self.diagnostics.push(Diagnostic::error(
                                    format!(
                                        "cannot assign `{val_ty}` to `{name}` of type `{}`",
                                        info.ty
                                    ),
                                    value.span,
                                ));
                            }
                            if *op != AssignOp::Assign
                                && !matches!(info.ty, Type::Int | Type::Float | Type::Any)
                            {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("compound assignment not supported for `{}`", info.ty),
                                    *span,
                                ));
                            }
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                format!("undefined variable `{name}`"),
                                *span,
                            ));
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
                                    if !fty.is_compatible(&val_ty) {
                                        self.diagnostics.push(Diagnostic::error(
                                            format!(
                                                "field `{sname}.{field}` has type `{fty}`, found `{val_ty}`"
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
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("struct `{sname}` has no field `{field}`"),
                                        *span,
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
                                if !Type::Int.is_compatible(&idx_ty) {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("list index must be `Int`, found `{idx_ty}`"),
                                        index.span,
                                    ));
                                }
                                if !elem.is_compatible(&val_ty) {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("list expects `{elem}`, found `{val_ty}`"),
                                        value.span,
                                    ));
                                }
                                if *op != AssignOp::Assign
                                    && !matches!(*elem, Type::Int | Type::Float | Type::Any)
                                {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("compound assignment not supported for `{elem}`"),
                                        *span,
                                    ));
                                }
                            }
                            Type::Map(k, v) => {
                                if !k.is_compatible(&idx_ty) {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("map key must be `{k}`, found `{idx_ty}`"),
                                        index.span,
                                    ));
                                }
                                if !v.is_compatible(&val_ty) {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("map value must be `{v}`, found `{val_ty}`"),
                                        value.span,
                                    ));
                                }
                                if *op != AssignOp::Assign
                                    && !matches!(*v, Type::Int | Type::Float | Type::Any)
                                {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("compound assignment not supported for `{v}`"),
                                        *span,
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
            }
            StmtKind::Return(expr) => {
                let got = expr
                    .as_ref()
                    .map(|e| self.check_expr(e))
                    .unwrap_or(Type::Void);
                if let Some(ref mut spawn_rets) = self.spawn_returns {
                    spawn_rets.push((got, stmt.span));
                } else if let Some(expected) = self.current_return.clone() {
                    if !expected.is_compatible(&got) {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!("return type mismatch: expected `{expected}`, found `{got}`"),
                                stmt.span,
                            )
                            .with_label(format!("expected `{expected}`")),
                        );
                    }
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "`return` used outside of a function",
                        stmt.span,
                    ));
                }
            }
            StmtKind::While { cond, body } => {
                let cty = self.check_expr(cond);
                if !Type::Bool.is_compatible(&cty) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`while` condition must be `Bool`, found `{cty}`"),
                        cond.span,
                    ));
                }
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
            }
            StmtKind::For { var, iter, body } => {
                let ity = self.check_expr(iter);
                let elem_ty = match ity {
                    Type::Range => Type::Int,
                    Type::List(t) => *t,
                    Type::Any => Type::Any,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot iterate over `{other}`"),
                            iter.span,
                        ));
                        Type::Any
                    }
                };
                self.push_scope();
                self.define_var(var.clone(), elem_ty, false);
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
                self.pop_scope();
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.diagnostics.push(Diagnostic::error(
                        "loop control statement used outside of a loop",
                        stmt.span,
                    ));
                }
            }
            StmtKind::Expr(e) => {
                self.check_expr(e);
            }
        }
    }

    fn check_expr(&mut self, expr: &Expr) -> Type {
        match &expr.kind {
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
                if let Some(info) = self.lookup_var(name) {
                    return info.ty.clone();
                }
                if let Some(&kind) = self.builtins.get(name) {
                    return Type::Builtin(kind);
                }
                if let Some((params, ret)) = self.functions.get(name) {
                    return Type::Fn {
                        params: params.clone(),
                        ret: Box::new(ret.clone()),
                    };
                }
                self.diagnostics.push(
                    Diagnostic::error(format!("undefined identifier `{name}`"), expr.span)
                        .with_label("not found in this scope"),
                );
                Type::Any
            }
            ExprKind::List(elems) => {
                let mut elem_ty = Type::Any;
                for e in elems {
                    let t = self.check_expr(e);
                    if elem_ty == Type::Any {
                        elem_ty = t;
                    } else if !elem_ty.is_compatible(&t) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("list element type mismatch: expected `{elem_ty}`, found `{t}`"),
                            e.span,
                        ));
                    }
                }
                Type::List(Box::new(elem_ty))
            }
            ExprKind::Map(entries) => {
                let mut k_ty = Type::Any;
                let mut v_ty = Type::Any;
                for (k, v) in entries {
                    let kt = self.check_expr(k);
                    let vt = self.check_expr(v);
                    if k_ty == Type::Any {
                        k_ty = kt;
                    } else if !k_ty.is_compatible(&kt) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("map key mismatch: expected `{k_ty}`, found `{kt}`"),
                            k.span,
                        ));
                    }
                    if v_ty == Type::Any {
                        v_ty = vt;
                    } else if !v_ty.is_compatible(&vt) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("map value mismatch: expected `{v_ty}`, found `{vt}`"),
                            v.span,
                        ));
                    }
                }
                Type::Map(Box::new(k_ty), Box::new(v_ty))
            }
            ExprKind::Unary { op, expr: inner } => {
                let t = self.check_expr(inner);
                match op {
                    UnaryOp::Neg => {
                        if matches!(t, Type::Int | Type::Float | Type::Any) {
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
                        if !Type::Bool.is_compatible(&t) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("logical `!` expects `Bool`, found `{t}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                let lt = self.check_expr(left);
                let rt = self.check_expr(right);
                match op {
                    BinaryOp::Add => {
                        if lt == Type::Str && rt == Type::Str {
                            return Type::Str;
                        }
                        if matches!(lt, Type::Int | Type::Float | Type::Any) && lt.is_compatible(&rt) {
                            if lt == Type::Any { rt } else { lt }
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot apply `+` to `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                            Type::Any
                        }
                    }
                    BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                        if matches!(lt, Type::Int | Type::Float | Type::Any) && lt.is_compatible(&rt) {
                            if lt == Type::Any { rt } else { lt }
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                format!("arithmetic operator requires matching numeric types, found `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                            Type::Any
                        }
                    }
                    BinaryOp::Eq | BinaryOp::Neq => {
                        if !lt.is_compatible(&rt) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot compare `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                    BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                        if !matches!(lt, Type::Int | Type::Float | Type::Str | Type::Any)
                            || !lt.is_compatible(&rt)
                        {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot order-compare `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                    BinaryOp::And | BinaryOp::Or => {
                        if !Type::Bool.is_compatible(&lt) || !Type::Bool.is_compatible(&rt) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("logical operator expects `Bool`, found `{lt}` and `{rt}`"),
                                expr.span,
                            ));
                        }
                        Type::Bool
                    }
                }
            }
            ExprKind::Call { callee, args } => {
                // Method call: `obj.method(args...)`
                if let ExprKind::Field { object, field } = &callee.kind {
                    let obj_ty = self.check_expr(object);
                    if let Type::Struct(ref sname) = obj_ty {
                        if let Some((params, ret)) =
                            self.methods.get(&(sname.clone(), field.clone())).cloned()
                        {
                            let arg_tys: Vec<(Type, Span)> =
                                args.iter().map(|a| (self.check_expr(a), a.span)).collect();
                            let expected_non_self = params.len().saturating_sub(1);
                            if expected_non_self != arg_tys.len() {
                                self.diagnostics.push(Diagnostic::error(
                                    format!(
                                        "method `{sname}.{field}` expects {expected_non_self} argument(s), found {}",
                                        arg_tys.len()
                                    ),
                                    expr.span,
                                ));
                            } else {
                                for (p, (a, aspan)) in params.iter().skip(1).zip(arg_tys.iter()) {
                                    if !p.is_compatible(a) {
                                        self.diagnostics.push(Diagnostic::error(
                                            format!(
                                                "method argument mismatch: expected `{p}`, found `{a}`"
                                            ),
                                            *aspan,
                                        ));
                                    }
                                }
                            }
                            return ret;
                        }
                    }
                }
                let callee_ty = self.check_expr(callee);
                if let Type::Builtin(kind) = callee_ty {
                    return self.check_builtin_call(kind, args, expr.span);
                }
                let arg_tys: Vec<(Type, Span)> =
                    args.iter().map(|a| (self.check_expr(a), a.span)).collect();
                match callee_ty {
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
                                if !p.is_compatible(a) {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("argument type mismatch: expected `{p}`, found `{a}`"),
                                        *aspan,
                                    ));
                                }
                            }
                        }
                        *ret
                    }
                    Type::Any => Type::Any,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("cannot call value of type `{other}`"),
                            callee.span,
                        ));
                        Type::Any
                    }
                }
            }
            ExprKind::Field { object, field } => {
                let obj_ty = self.check_expr(object);
                match obj_ty {
                    Type::Struct(sname) => {
                        if let Some(sinfo) = self.structs.get(&sname) {
                            if let Some(fty) = sinfo.fields.get(field) {
                                return fty.clone();
                            }
                            self.diagnostics.push(Diagnostic::error(
                                format!("struct `{sname}` has no field `{field}`"),
                                expr.span,
                            ));
                        }
                        Type::Any
                    }
                    Type::Any => Type::Any,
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
                        if !Type::Int.is_compatible(&idx_ty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("list index must be `Int`, found `{idx_ty}`"),
                                index.span,
                            ));
                        }
                        *elem
                    }
                    Type::Map(k, v) => {
                        if !k.is_compatible(&idx_ty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("map key must be `{k}`, found `{idx_ty}`"),
                                index.span,
                            ));
                        }
                        Type::Option(v)
                    }
                    Type::Any => Type::Any,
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
                let Some(sinfo) = self.structs.get(name).cloned() else {
                    self.diagnostics.push(Diagnostic::error(
                        format!("unknown struct `{name}`"),
                        expr.span,
                    ));
                    return Type::Any;
                };
                let mut seen = HashSet::new();
                for (fname, fexpr) in fields {
                    let fty = self.check_expr(fexpr);
                    seen.insert(fname.clone());
                    if let Some(expected) = sinfo.fields.get(fname) {
                        if !expected.is_compatible(&fty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "field `{name}.{fname}` expects `{expected}`, found `{fty}`"
                                ),
                                fexpr.span,
                            ));
                        }
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            format!("struct `{name}` has no field `{fname}`"),
                            fexpr.span,
                        ));
                    }
                }
                for req in sinfo.fields.keys() {
                    if !seen.contains(req) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("missing field `{req}` in struct `{name}`"),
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
                        format!("unknown enum `{enum_name}`"),
                        expr.span,
                    ));
                    return Type::Any;
                };
                let Some(expected_tys) = einfo.variants.get(variant) else {
                    self.diagnostics.push(Diagnostic::error(
                        format!("enum `{enum_name}` has no variant `{variant}`"),
                        expr.span,
                    ));
                    return Type::Enum(enum_name.clone());
                };
                if expected_tys.len() != args.len() {
                    self.diagnostics.push(Diagnostic::error(
                        format!(
                            "variant `{enum_name}.{variant}` expects {} argument(s), found {}",
                            expected_tys.len(),
                            args.len()
                        ),
                        expr.span,
                    ));
                } else {
                    for (et, arg) in expected_tys.iter().zip(args.iter()) {
                        let at = self.check_expr(arg);
                        if !et.is_compatible(&at) {
                            self.diagnostics.push(Diagnostic::error(
                                format!(
                                    "variant `{enum_name}.{variant}` expects `{et}`, found `{at}`"
                                ),
                                arg.span,
                            ));
                        }
                    }
                }
                Type::Enum(enum_name.clone())
            }
            ExprKind::Some(inner) => Type::Option(Box::new(self.check_expr(inner))),
            ExprKind::None => Type::Option(Box::new(Type::Any)),
            ExprKind::Ok(inner) => {
                Type::Result(Box::new(self.check_expr(inner)), Box::new(Type::Any))
            }
            ExprKind::Err(inner) => {
                Type::Result(Box::new(Type::Any), Box::new(self.check_expr(inner)))
            }
            ExprKind::Try(inner) => {
                let ty = self.check_expr(inner);
                match ty {
                    Type::Option(ok) => {
                        if !matches!(self.current_return, Some(Type::Option(_)) | Some(Type::Any)) {
                            self.diagnostics.push(
                                Diagnostic::error(
                                    "`?` on `Option` requires enclosing function to return an `Option` (`T?`)",
                                    expr.span,
                                )
                                .with_help("use `??` to provide a fallback value instead"),
                            );
                        }
                        *ok
                    }
                    Type::Result(ok, err) => {
                        match &self.current_return {
                            Some(Type::Result(_, ret_err)) if ret_err.is_compatible(&err) => {}
                            Some(Type::Any) => {}
                            _ => {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        format!("`?` cannot propagate error `{err}` in this function"),
                                        expr.span,
                                    )
                                    .with_help("ensure the function returns a compatible `T!E` Result type"),
                                );
                            }
                        }
                        *ok
                    }
                    Type::Any => Type::Any,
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
                        if !inner.is_compatible(&rt) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("`??` fallback type mismatch: expected `{inner}`, found `{rt}`"),
                                right.span,
                            ));
                        }
                        if *inner == Type::Any { rt } else { *inner }
                    }
                    Type::Any => rt,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`??` requires `Option` or `Result` on left, found `{other}`"),
                            left.span,
                        ));
                        rt
                    }
                }
            }
            ExprKind::Range { start, end } => {
                let st = self.check_expr(start);
                let et = self.check_expr(end);
                if !Type::Int.is_compatible(&st) || !Type::Int.is_compatible(&et) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("range bounds must be `Int`, found `{st}` and `{et}`"),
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
                if !Type::Bool.is_compatible(&cty) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`if` condition must be `Bool`, found `{cty}`"),
                        cond.span,
                    ));
                }
                let then_ty = self.check_block(then_branch);
                if let Some(eb) = else_branch {
                    let else_ty = self.check_expr(eb);
                    if !then_ty.is_compatible(&else_ty) {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`if` branches have incompatible types: `{then_ty}` vs `{else_ty}`"),
                            expr.span,
                        ));
                    }
                    if then_ty == Type::Any { else_ty } else { then_ty }
                } else {
                    Type::Void
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                let scr_ty = self.check_expr(scrutinee);
                let mut result_ty = Type::Any;
                let mut has_wildcard = false;
                let mut covered_variants: HashSet<String> = HashSet::new();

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
                            if !Type::Int.is_compatible(&scr_ty) {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot match `Int` pattern against `{scr_ty}`"),
                                    arm.pattern.span,
                                ));
                            }
                        }
                        PatternKind::Bool(_) => {
                            if !Type::Bool.is_compatible(&scr_ty) {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot match `Bool` pattern against `{scr_ty}`"),
                                    arm.pattern.span,
                                ));
                            }
                        }
                        PatternKind::Str(_) => {
                            if !Type::Str.is_compatible(&scr_ty) {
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
                                                "variant `{enum_name}.{variant}` has {} field(s), pattern binds {}",
                                                vtys.len(),
                                                bindings.len()
                                            ),
                                            arm.pattern.span,
                                        ));
                                    }
                                    for (b, ty) in bindings.iter().zip(vtys.iter()) {
                                        self.define_var(b.clone(), ty.clone(), false);
                                    }
                                } else {
                                    self.diagnostics.push(Diagnostic::error(
                                        format!("enum `{enum_name}` has no variant `{variant}`"),
                                        arm.pattern.span,
                                    ));
                                }
                            }
                        }
                    }

                    let arm_ty = self.check_expr(&arm.body);
                    self.pop_scope();

                    if result_ty == Type::Any {
                        result_ty = arm_ty;
                    } else if !result_ty.is_compatible(&arm_ty) {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "match arm type mismatch: expected `{result_ty}`, found `{arm_ty}`"
                            ),
                            arm.body.span,
                        ));
                    }
                }

                // Exhaustiveness checks
                if !has_wildcard {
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
                                                "non-exhaustive `match` on enum `{ename}`: missing {}",
                                                missing.join(", ")
                                            ),
                                            expr.span,
                                        )
                                        .with_help("handle all variants or add a `_ => ...` wildcard arm"),
                                    );
                                }
                            }
                        }
                        Type::Option(_) => {
                            if !covered_variants.contains("Some")
                                || !covered_variants.contains("None")
                            {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        "non-exhaustive `match` on `Option` (must cover `Some` and `None`)",
                                        expr.span,
                                    ),
                                );
                            }
                        }
                        Type::Result(_, _) => {
                            if !covered_variants.contains("Ok")
                                || !covered_variants.contains("Err")
                            {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        "non-exhaustive `match` on `Result` (must cover `Ok` and `Err`)",
                                        expr.span,
                                    ),
                                );
                            }
                        }
                        _ => {}
                    }
                }

                result_ty
            }
            ExprKind::Spawn(block) => {
                let prev_ret = self.current_return.replace(Type::Any);
                let prev_spawn = std::mem::replace(&mut self.spawn_returns, Some(Vec::new()));
                let tail_ty = self.check_block(block);
                self.current_return = prev_ret;
                let mut outcomes = std::mem::replace(&mut self.spawn_returns, prev_spawn)
                    .unwrap_or_default();

                if let Some(tail) = &block.tail {
                    outcomes.push((tail_ty, tail.span));
                } else if !block_definitely_returns(block) {
                    outcomes.push((Type::Void, block.span));
                }

                let mut inferred = Type::Any;
                for (ty, span) in outcomes {
                    if inferred == Type::Any {
                        inferred = ty;
                    } else if !inferred.is_compatible(&ty) {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "conflicting return types in `spawn` block: expected `{inferred}`, found `{ty}`"
                            ),
                            span,
                        ));
                    }
                }
                if inferred == Type::Any && block.tail.is_none() && !block_definitely_returns(block) {
                    inferred = Type::Void;
                }
                Type::Task(Box::new(inferred))
            }
            ExprKind::Closure {
                params,
                return_type,
                body,
            } => self.check_closure_with_hints(params, return_type, body, &[]),
            ExprKind::Block(block) => self.check_block(block),
        }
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
        self.push_scope();
        for (i, p) in params.iter().enumerate() {
            let hint = param_hints.get(i).cloned().unwrap_or(Type::Any);
            let ty = p
                .ty
                .as_ref()
                .map(|t| self.resolve_type(t))
                .unwrap_or(hint);
            param_tys.push(ty.clone());
            self.define_var(p.name.clone(), ty, false);
        }
        let expected_ret = return_type.as_ref().map(|t| self.resolve_type(t));
        let prev_ret = self
            .current_return
            .replace(expected_ret.clone().unwrap_or(Type::Any));
        let prev_spawn = self.spawn_returns.take();
        let body_ty = self.check_expr(body);
        self.spawn_returns = prev_spawn;
        self.current_return = prev_ret;
        self.pop_scope();

        if let Some(exp) = &expected_ret {
            if !exp.is_compatible(&body_ty) {
                self.diagnostics.push(Diagnostic::error(
                    format!("closure return type mismatch: expected `{exp}`, found `{body_ty}`"),
                    body.span,
                ));
            }
        }
        Type::Fn {
            params: param_tys,
            ret: Box::new(expected_ret.unwrap_or(body_ty)),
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
                    Type::List(elem) => {
                        if *elem == Type::Any {
                            Type::List(Box::new(val_ty))
                        } else {
                            if !elem.is_compatible(&val_ty) {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("cannot push `{val_ty}` into `List<{elem}>`"),
                                    args[1].span,
                                ));
                            }
                            Type::List(elem)
                        }
                    }
                    Type::Any => Type::List(Box::new(val_ty)),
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
                    Type::Map(k, _) => Type::List(k),
                    Type::Any => Type::List(Box::new(Type::Any)),
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`keys` expects a `Map`, found `{other}`"),
                            args[0].span,
                        ));
                        Type::List(Box::new(Type::Any))
                    }
                }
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
                    Type::Any => Type::Any,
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
                    Type::Any => Type::Any,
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
                    Type::Any => Type::Any,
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
                        if !inner.is_compatible(&val_ty) {
                            self.diagnostics.push(Diagnostic::error(
                                format!("cannot send `{val_ty}` on `Channel<{inner}>`"),
                                args[1].span,
                            ));
                        }
                    }
                    Type::Any => {}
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
                    return Type::Option(Box::new(Type::Any));
                }
                let ch_ty = self.check_expr(&args[0]);
                match ch_ty {
                    Type::Channel(inner) => Type::Option(inner),
                    Type::Any => Type::Option(Box::new(Type::Any)),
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
                if !matches!(ch_ty, Type::Channel(_) | Type::Any) {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`close` expects a `Channel`, found `{ch_ty}`"),
                        args[0].span,
                    ));
                }
                Type::Void
            }
            BuiltinKind::Join => {
                if !check_arity(&mut self.diagnostics, "join", 1) {
                    for a in args {
                        self.check_expr(a);
                    }
                    return Type::Any;
                }
                let task_ty = self.check_expr(&args[0]);
                match task_ty {
                    Type::Task(inner) => *inner,
                    Type::Any => Type::Any,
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
                let req_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Any));
                if let Some(ret_ty) = self.check_callable_arg(&args[1], &[req_ty], "http_serve") {
                    if !matches!(ret_ty, Type::Map(_, _) | Type::Any) {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "`http_serve` handler must return a response `Map`, found `{ret_ty}`"
                            ),
                            args[1].span,
                        ));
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
        }
    }

    fn resolve_type(&mut self, te: &TypeExpr) -> Type {
        match &te.kind {
            TypeExprKind::Named(name) => match name.as_str() {
                "Int" => Type::Int,
                "Float" => Type::Float,
                "Bool" => Type::Bool,
                "Str" => Type::Str,
                "Void" => Type::Void,
                other => {
                    if self.structs.contains_key(other) {
                        Type::Struct(other.to_string())
                    } else if self.enums.contains_key(other) {
                        Type::Enum(other.to_string())
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            format!("unknown type `{other}`"),
                            te.span,
                        ));
                        Type::Any
                    }
                }
            },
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

fn block_definitely_returns(block: &Block) -> bool {
    if block.stmts.iter().any(stmt_definitely_returns) {
        return true;
    }
    block
        .tail
        .as_deref()
        .is_some_and(expr_definitely_returns)
}

fn stmt_definitely_returns(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Return(_) => true,
        StmtKind::Expr(e) => expr_definitely_returns(e),
        _ => false,
    }
}

fn expr_definitely_returns(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Block(b) => block_definitely_returns(b),
        ExprKind::If {
            then_branch,
            else_branch: Some(eb),
            ..
        } => block_definitely_returns(then_branch) && expr_definitely_returns(eb),
        ExprKind::Match { arms, .. } => {
            !arms.is_empty() && arms.iter().all(|a| expr_definitely_returns(&a.body))
        }
        _ => false,
    }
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
    }
}
