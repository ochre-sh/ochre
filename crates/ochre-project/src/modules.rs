// Link edition modules before type checking. Internal names cannot occur in source.
use ochre_diagnostics::{Diagnostic, SourceMap, Span};
use ochre_syntax::{ast::*, parse_with_file};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
type Names = HashMap<String, String>;
type Result<T> = std::result::Result<T, Diagnostic>;

fn module_label(file: &Path) -> String {
    if let Some(parent) = file.parent() {
        if let Ok(proj) = super::Project::find(parent) {
            if let Some(pkg_name) = proj
                .manifest
                .get("package")
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
            {
                let in_store = file
                    .ancestors()
                    .any(|p| p.file_name().and_then(|s| s.to_str()) == Some("store"));
                let is_pkg_entry = proj
                    .entry()
                    .ok()
                    .and_then(|e| e.canonicalize().ok())
                    .is_some_and(|e| e == file);
                if in_store || is_pkg_entry {
                    return pkg_name.to_string();
                }
            }
        }
    }
    file.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("module")
        .to_string()
}

pub fn edition(file: &Path) -> bool {
    super::Project::find(file.parent().unwrap_or(Path::new("."))).is_ok_and(|p| {
        p.manifest
            .get("package")
            .and_then(|p| p.get("edition"))
            .and_then(|v| v.as_str())
            == Some("2026")
    })
}
#[derive(Default)]
pub struct Modules {
    /// Only analysis tools opt into parser recovery. Never compile recovered items.
    pub parse_errors: Option<Vec<Diagnostic>>,
    pub files: Vec<PathBuf>,
    /// Source declaration and resolved destination, including repeated imports.
    pub imports: Vec<(Span, PathBuf)>,
    pub watched: HashSet<PathBuf>,
    pub items: Vec<Item>,
    pub root_namespaces: HashMap<String, Names>,
    pub root_imports: Names,
    pub definitions: HashMap<String, Span>,
    loaded: HashMap<PathBuf, Names>,
    active: HashSet<PathBuf>,
}
impl Modules {
    fn resolve_import(
        &mut self,
        file: &Path,
        path: &str,
        span: Span,
        online: bool,
        overlay: &impl Fn(&Path) -> Option<String>,
    ) -> Result<PathBuf> {
        let base = file.parent().unwrap();
        let child = super::resolve_with(base, path, online, |p| {
            self.watched.insert(p.to_owned());
            p.is_file() || overlay(p).is_some()
        })
        .map_err(|e| Diagnostic::error(e, span))?;
        let child = child.canonicalize().unwrap_or(child);
        if let Some(root) = file
            .ancestors()
            .find(|p| p.parent().is_some_and(|d| d.ends_with(".ochre/store")))
        {
            if !path.starts_with('@') && !child.starts_with(root) {
                return Err(Diagnostic::error(
                    "relative import leaves the published package",
                    span,
                ));
            }
            if path.starts_with('@')
                && (!child.starts_with(root.parent().unwrap()) || path.contains(['/', '\\']))
            {
                return Err(Diagnostic::error(
                    "expected a declared registry alias",
                    span,
                ));
            }
        }
        Ok(child)
    }

    /// Collect source declarations without linking or inferring types. Use the same
    /// offline resolution and package boundaries as normal project loading.
    pub fn outline(&mut self, entry: &Path, sources: &mut SourceMap) -> Vec<Diagnostic> {
        let mut errors = Vec::new();
        let mut pending = vec![entry.canonicalize().unwrap_or_else(|_| entry.to_owned())];
        let mut seen = HashSet::new();
        while let Some(file) = pending.pop() {
            if !seen.insert(file.clone()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let id = sources.add_file(file.display().to_string(), text.clone());
            self.files.push(file.clone());
            let (program, diagnostics) = parse_with_file(&text, id);
            errors.extend(diagnostics);
            for item in program.items {
                if let Item::Import { path, span, .. } = item {
                    match self.resolve_import(&file, &path, span, false, &|_| None) {
                        Ok(child) => {
                            self.imports.push((span, child.clone()));
                            pending.push(child);
                        }
                        Err(error) => errors.push(error),
                    }
                } else {
                    self.items.push(item);
                }
            }
        }
        errors
    }

    pub fn load(
        &mut self,
        file: &Path,
        src: String,
        sources: &mut SourceMap,
        online: bool,
        overlay: &impl Fn(&Path) -> Option<String>,
    ) -> Result<Names> {
        let file = file.canonicalize().unwrap_or(file.to_owned());
        self.active.insert(file.clone());
        let id = sources.add_file(file.display().to_string(), src.clone());
        self.files.push(file.clone());
        let (prog, errors) = parse_with_file(&src, id);
        if let Some(out) = &mut self.parse_errors {
            out.extend(errors);
        } else if let Some(err) = errors.into_iter().next() {
            return Err(err);
        }
        let mut scope = Scope::default();
        let mut exports = Names::new();
        let mut local = vec![];
        let modern = edition(&file);
        let label = if id == 0 {
            String::new()
        } else {
            module_label(&file)
        };
        for item in prog.items {
            if let Item::Import {
                path,
                names,
                alias,
                span,
            } = item
            {
                let child = self.resolve_import(&file, &path, span, online, overlay)?;
                self.imports.push((span, child.clone()));
                self.watched.insert(child.clone());
                if self.active.contains(&child) {
                    return Err(Diagnostic::error(
                        format!("cyclic import of `{path}`"),
                        span,
                    ));
                }
                let api = if let Some(api) = self.loaded.get(&child) {
                    api.clone()
                } else {
                    let text = overlay(&child)
                        .or_else(|| std::fs::read_to_string(&child).ok())
                        .ok_or_else(|| {
                            Diagnostic::error(
                                format!("could not read imported file `{path}`"),
                                span,
                            )
                        })?;
                    self.load(&child, text, sources, online, overlay)?
                };
                if !modern && names.is_empty() && alias.is_none() {
                    for (key, value) in api {
                        scope.bind(&key, value.clone(), span)?;
                        exports.insert(key, value);
                    }
                } else if names.is_empty() {
                    let key = alias.unwrap_or_else(|| {
                        Path::new(&path)
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .trim_start_matches('@')
                            .replace('-', "_")
                    });
                    if scope.names.contains_key(&key)
                        || scope.modules.insert(key.clone(), api).is_some()
                    {
                        return Err(Diagnostic::error(
                            format!("duplicate namespace `{key}`"),
                            span,
                        ));
                    }
                } else {
                    for n in names {
                        let target = api.get(&n).ok_or_else(|| {
                            Diagnostic::error(format!("`{path}` does not export `{n}`"), span)
                        })?;
                        scope.bind(&n, target.clone(), span)?;
                    }
                }
                continue;
            }
            let decl = match &item {
                Item::Fn(f) if f.test_label.is_none() => Some((&f.name, f.exported, f.name_span)),
                Item::Enum(f) => Some((&f.name, f.exported, f.name_span)),
                Item::Struct(f) => Some((&f.name, f.exported, f.name_span)),
                Item::Stmt(Stmt {
                    kind: StmtKind::Let { name, .. },
                    span,
                }) => Some((name, false, *span)),
                _ => None,
            };
            if let Some((n, public, span)) = decl {
                let actual = if id == 0 {
                    n.clone()
                } else {
                    format!("{label}.{n}#{id}")
                };
                self.definitions.insert(actual.clone(), span);
                scope.bind(n, actual.clone(), span)?;
                if public || !modern {
                    exports.insert(n.clone(), actual);
                }
            }
            local.push(item);
        }
        if id == 0 {
            self.root_namespaces = scope.modules.clone();
            self.root_imports = scope.names.clone();
        }
        for mut item in local {
            match &mut item {
                Item::Fn(f) => {
                    scope.rename(&mut f.name);
                    scope.function(f)?;
                }
                Item::Struct(s) => {
                    scope.rename(&mut s.name);
                    for field in &mut s.fields {
                        scope.ty(&mut field.ty)?;
                        if let Some(default) = &mut field.default {
                            scope.expr(default)?;
                        }
                    }
                }
                Item::Enum(e) => {
                    scope.rename(&mut e.name);
                    for v in &mut e.variants {
                        for t in &mut v.fields {
                            scope.ty(t)?;
                        }
                    }
                }
                Item::Impl(i) => {
                    scope.rename(&mut i.target);
                    for f in &mut i.methods {
                        scope.function(f)?;
                    }
                }
                Item::Stmt(s) => {
                    scope.clone().stmt(s)?;
                    if let StmtKind::Let { name, .. } = &mut s.kind {
                        scope.rename(name)
                    }
                }
                _ => (),
            }
            self.items.push(item);
        }
        self.active.remove(&file);
        self.loaded.insert(file, exports.clone());
        Ok(exports)
    }
}

#[derive(Clone, Default)]
struct Scope {
    names: Names,
    modules: HashMap<String, Names>,
}
impl Scope {
    fn bind(&mut self, n: &str, v: String, s: Span) -> Result<()> {
        if self.modules.contains_key(n) || self.names.insert(n.into(), v).is_some() {
            return Err(Diagnostic::error(format!("duplicate binding `{n}`"), s));
        }
        Ok(())
    }
    fn shadow(&mut self, n: &str) {
        self.names.remove(n);
        self.modules.remove(n);
    }
    fn rename(&self, n: &mut String) {
        if let Some(v) = self.names.get(n) {
            *n = v.clone()
        }
    }
    fn resolve_qualified(&self, module: &str, member: &str, span: Span) -> Result<String> {
        let api = self.modules.get(module).ok_or_else(|| {
            Diagnostic::error(
                format!("unknown module `{module}` in `{module}.{member}`"),
                span,
            )
        })?;
        api.get(member).cloned().ok_or_else(|| {
            Diagnostic::error(format!("`{module}` does not export `{member}`"), span)
        })
    }
    fn resolve_type_name(&self, n: &mut String, span: Span) -> Result<()> {
        if let Some((module, member)) = n.split_once('.') {
            *n = self.resolve_qualified(module, member, span)?;
        } else {
            self.rename(n);
        }
        Ok(())
    }
    fn ty(&self, t: &mut TypeExpr) -> Result<()> {
        use TypeExprKind::*;
        match &mut t.kind {
            Named(n) => self.rename(n),
            Qualified { module, name } => {
                let target = self.resolve_qualified(module, name, t.span)?;
                t.kind = Named(target);
            }
            List(x) | Option(x) | Task(x) | Channel(x) => self.ty(x)?,
            Map(a, b) | Result(a, b) => {
                self.ty(a)?;
                self.ty(b)?;
            }
        }
        Ok(())
    }
    fn function(&self, f: &mut FnDef) -> Result<()> {
        let mut inner = self.clone();
        for p in &mut f.params {
            self.ty(&mut p.ty)?;
            inner.shadow(&p.name)
        }
        if let Some(t) = &mut f.return_type {
            self.ty(t)?;
        }
        inner.block(&mut f.body)
    }
    fn block(&self, b: &mut Block) -> Result<()> {
        let mut inner = self.clone();
        for s in &mut b.stmts {
            inner.stmt(s)?;
        }
        if let Some(e) = &mut b.tail {
            inner.expr(e)?;
        }
        Ok(())
    }
    fn stmt(&mut self, s: &mut Stmt) -> Result<()> {
        use StmtKind::*;
        match &mut s.kind {
            Let {
                name, ty, value, ..
            } => {
                if let Some(t) = ty {
                    self.ty(t)?;
                }
                self.expr(value)?;
                self.shadow(name)
            }
            Assign { target, value, .. } => {
                match target {
                    AssignTarget::Ident(n, _) => self.rename(n),
                    AssignTarget::Field { object, .. } => self.expr(object)?,
                    AssignTarget::Index { object, index, .. } => {
                        self.expr(object)?;
                        self.expr(index)?
                    }
                }
                self.expr(value)?
            }
            Expr(e) | Return(Some(e)) => self.expr(e)?,
            While { cond, body } => {
                self.expr(cond)?;
                self.block(body)?
            }
            For {
                index,
                var,
                iter,
                body,
            } => {
                self.expr(iter)?;
                let mut inner = self.clone();
                inner.shadow(var);
                if let Some(i) = index {
                    inner.shadow(i)
                }
                inner.block(body)?
            }
            _ => (),
        }
        Ok(())
    }
    fn expr(&self, e: &mut Expr) -> Result<()> {
        use ExprKind::*;
        match &mut e.kind {
            Field { object, field } => {
                if let Ident(n) = &object.kind {
                    if let std::option::Option::Some(api) = self.modules.get(n) {
                        let target = api.get(field).ok_or_else(|| {
                            Diagnostic::error(format!("`{n}` does not export `{field}`"), e.span)
                        })?;
                        e.kind = Ident(target.clone());
                        return std::result::Result::Ok(());
                    }
                }
                self.expr(object)?
            }
            Ident(n) => self.rename(n),
            Call { callee, args } => {
                self.expr(callee)?;
                for x in args {
                    self.expr(x)?
                }
            }
            List(xs) => {
                for x in xs {
                    self.expr(x)?
                }
            }
            Map(xs) => {
                for (a, b) in xs {
                    self.expr(a)?;
                    self.expr(b)?
                }
            }
            StructLit { name, fields } => {
                self.resolve_type_name(name, e.span)?;
                for f in fields {
                    self.expr(&mut f.value)?
                }
            }
            EnumLit {
                enum_name, args, ..
            } => {
                self.resolve_type_name(enum_name, e.span)?;
                for x in args {
                    self.expr(x)?
                }
            }
            InterpolatedStr(parts) => {
                for p in parts {
                    if let InterpPart::Expr(x) = p {
                        self.expr(x)?
                    }
                }
            }
            Unary { expr: x, .. } | Some(x) | Ok(x) | Err(x) | Try(x) => self.expr(x)?,
            Binary {
                left: a, right: b, ..
            }
            | Index {
                object: a,
                index: b,
            }
            | Coalesce { left: a, right: b }
            | Range { start: a, end: b } => {
                self.expr(a)?;
                self.expr(b)?
            }
            If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond)?;
                self.block(then_branch)?;
                if let std::option::Option::Some(x) = else_branch {
                    self.expr(x)?
                }
            }
            Spawn(b) | Block(b) => self.block(b)?,
            Closure {
                params,
                return_type,
                body,
            } => {
                let mut inner = self.clone();
                for p in params {
                    if let std::option::Option::Some(t) = &mut p.ty {
                        self.ty(t)?;
                    }
                    inner.shadow(&p.name)
                }
                if let std::option::Option::Some(t) = return_type {
                    self.ty(t)?;
                }
                inner.expr(body)?
            }
            Match { scrutinee, arms } => {
                self.expr(scrutinee)?;
                for arm in arms {
                    let mut inner = self.clone();
                    match &mut arm.pattern.kind {
                        PatternKind::Ident(n)
                        | PatternKind::Some(n)
                        | PatternKind::Ok(n)
                        | PatternKind::Err(n) => inner.shadow(n),
                        PatternKind::Enum {
                            enum_name,
                            bindings,
                            ..
                        } => {
                            self.resolve_type_name(enum_name, arm.pattern.span)?;
                            for n in bindings {
                                inner.shadow(n)
                            }
                        }
                        _ => (),
                    }
                    inner.expr(&mut arm.body)?
                }
            }
            _ => (),
        }
        std::result::Result::Ok(())
    }
}
