use crate::ast::*;

/// Format a parsed Ochre `Program` into canonical 4-space indented source code.
pub fn format_program(program: &Program) -> String {
    let mut out = String::new();
    for (i, item) in program.items.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        fmt_item(item, &mut out);
        out.push('\n');
    }
    out
}

fn indent(level: usize, out: &mut String) {
    for _ in 0..level {
        out.push_str("    ");
    }
}

fn fmt_item(item: &Item, out: &mut String) {
    match item {
        Item::Import { path, .. } => {
            out.push_str(&format!("import {path:?}"));
        }
        Item::Impl(imp) => {
            out.push_str(&format!("impl {} {{\n", imp.target));
            for (i, m) in imp.methods.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                indent(1, out);
                fmt_fn(m, 1, out);
                out.push('\n');
            }
            out.push('}');
        }
        Item::Struct(s) => {
            out.push_str(&format!("struct {} {{\n", s.name));
            for f in &s.fields {
                indent(1, out);
                out.push_str(&format!("{}: {},\n", f.name, fmt_type(&f.ty)));
            }
            out.push('}');
        }
        Item::Enum(e) => {
            out.push_str(&format!("enum {} {{\n", e.name));
            for v in &e.variants {
                indent(1, out);
                out.push_str(&v.name);
                if !v.fields.is_empty() {
                    let tys: Vec<String> = v.fields.iter().map(fmt_type).collect();
                    out.push_str(&format!("({})", tys.join(", ")));
                }
                out.push_str(",\n");
            }
            out.push('}');
        }
        Item::Fn(f) => fmt_fn(f, 0, out),
        Item::Stmt(s) => fmt_stmt(s, 0, out),
    }
}

fn fmt_fn(f: &FnDef, level: usize, out: &mut String) {
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| {
            if p.name == "self" {
                "self".to_string()
            } else {
                format!("{}: {}", p.name, fmt_type(&p.ty))
            }
        })
        .collect();
    out.push_str(&format!("fn {}({})", f.name, params.join(", ")));
    if let Some(rt) = &f.return_type {
        out.push_str(&format!(" -> {}", fmt_type(rt)));
    }
    out.push(' ');
    fmt_block(&f.body, level, out);
}

fn fmt_type(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeExprKind::Named(n) => n.clone(),
        TypeExprKind::List(t) => format!("List<{}>", fmt_type(t)),
        TypeExprKind::Map(k, v) => format!("Map<{}, {}>", fmt_type(k), fmt_type(v)),
        TypeExprKind::Option(t) => format!("{}?", fmt_type(t)),
        TypeExprKind::Result(ok, err) => format!("{}!{}", fmt_type(ok), fmt_type(err)),
        TypeExprKind::Task(t) => format!("Task<{}>", fmt_type(t)),
        TypeExprKind::Channel(t) => format!("Channel<{}>", fmt_type(t)),
    }
}

fn fmt_block(block: &Block, level: usize, out: &mut String) {
    out.push_str("{\n");
    for s in &block.stmts {
        indent(level + 1, out);
        fmt_stmt(s, level + 1, out);
        out.push('\n');
    }
    if let Some(tail) = &block.tail {
        indent(level + 1, out);
        fmt_expr(tail, level + 1, out);
        out.push('\n');
    }
    indent(level, out);
    out.push('}');
}

fn fmt_stmt(stmt: &Stmt, level: usize, out: &mut String) {
    match &stmt.kind {
        StmtKind::Let {
            name,
            mutable,
            ty,
            value,
        } => {
            out.push_str(if *mutable { "var " } else { "let " });
            out.push_str(name);
            if let Some(t) = ty {
                out.push_str(&format!(": {}", fmt_type(t)));
            }
            out.push_str(" = ");
            fmt_expr(value, level, out);
        }
        StmtKind::Assign { target, op, value } => {
            match target {
                AssignTarget::Ident(n, _) => out.push_str(n),
                AssignTarget::Field { object, field, .. } => {
                    fmt_expr(object, level, out);
                    out.push('.');
                    out.push_str(field);
                }
                AssignTarget::Index { object, index, .. } => {
                    fmt_expr(object, level, out);
                    out.push('[');
                    fmt_expr(index, level, out);
                    out.push(']');
                }
            }
            let op_str = match op {
                AssignOp::Assign => " = ",
                AssignOp::AddAssign => " += ",
                AssignOp::SubAssign => " -= ",
                AssignOp::MulAssign => " *= ",
                AssignOp::DivAssign => " /= ",
            };
            out.push_str(op_str);
            fmt_expr(value, level, out);
        }
        StmtKind::Return(None) => out.push_str("return"),
        StmtKind::Return(Some(e)) => {
            out.push_str("return ");
            fmt_expr(e, level, out);
        }
        StmtKind::While { cond, body } => {
            out.push_str("while ");
            fmt_expr(cond, level, out);
            out.push(' ');
            fmt_block(body, level, out);
        }
        StmtKind::For { var, iter, body } => {
            out.push_str(&format!("for {var} in "));
            fmt_expr(iter, level, out);
            out.push(' ');
            fmt_block(body, level, out);
        }
        StmtKind::Break => out.push_str("break"),
        StmtKind::Continue => out.push_str("continue"),
        StmtKind::Expr(e) => fmt_expr(e, level, out),
    }
}

fn fmt_expr(expr: &Expr, level: usize, out: &mut String) {
    match &expr.kind {
        ExprKind::Int(v) => out.push_str(&v.to_string()),
        ExprKind::Float(v) => {
            if v.fract() == 0.0 {
                out.push_str(&format!("{v:.1}"));
            } else {
                out.push_str(&v.to_string());
            }
        }
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Str(s) => out.push_str(&format!("{s:?}")),
        ExprKind::InterpolatedStr(parts) => {
            out.push('"');
            for p in parts {
                match p {
                    InterpPart::Literal(s) => {
                        let esc = s
                            .replace('\\', "\\\\")
                            .replace('"', "\\\"")
                            .replace('\n', "\\n")
                            .replace('\t', "\\t");
                        out.push_str(&esc);
                    }
                    InterpPart::Expr(e) => {
                        out.push('{');
                        fmt_expr(e, level, out);
                        out.push('}');
                    }
                }
            }
            out.push('"');
        }
        ExprKind::Ident(n) => out.push_str(n),
        ExprKind::List(elems) => {
            out.push('[');
            for (i, e) in elems.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_expr(e, level, out);
            }
            out.push(']');
        }
        ExprKind::Map(entries) => {
            out.push_str("#{");
            for (i, (k, v)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_expr(k, level, out);
                out.push_str(": ");
                fmt_expr(v, level, out);
            }
            out.push('}');
        }
        ExprKind::Unary { op, expr: e } => {
            out.push(match op {
                UnaryOp::Neg => '-',
                UnaryOp::Not => '!',
            });
            fmt_expr(e, level, out);
        }
        ExprKind::Binary { op, left, right } => {
            fmt_expr(left, level, out);
            let sym = match op {
                BinaryOp::Add => " + ",
                BinaryOp::Sub => " - ",
                BinaryOp::Mul => " * ",
                BinaryOp::Div => " / ",
                BinaryOp::Mod => " % ",
                BinaryOp::Eq => " == ",
                BinaryOp::Neq => " != ",
                BinaryOp::Lt => " < ",
                BinaryOp::LtEq => " <= ",
                BinaryOp::Gt => " > ",
                BinaryOp::GtEq => " >= ",
                BinaryOp::And => " && ",
                BinaryOp::Or => " || ",
            };
            out.push_str(sym);
            fmt_expr(right, level, out);
        }
        ExprKind::Call { callee, args } => {
            fmt_expr(callee, level, out);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_expr(a, level, out);
            }
            out.push(')');
        }
        ExprKind::Field { object, field } => {
            fmt_expr(object, level, out);
            out.push('.');
            out.push_str(field);
        }
        ExprKind::Index { object, index } => {
            fmt_expr(object, level, out);
            out.push('[');
            fmt_expr(index, level, out);
            out.push(']');
        }
        ExprKind::StructLit { name, fields } => {
            out.push_str(&format!("{name} {{ "));
            for (i, (k, v)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!("{k}: "));
                fmt_expr(v, level, out);
            }
            out.push_str(" }");
        }
        ExprKind::EnumLit {
            enum_name,
            variant,
            args,
        } => {
            out.push_str(&format!("{enum_name}.{variant}"));
            if !args.is_empty() {
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    fmt_expr(a, level, out);
                }
                out.push(')');
            }
        }
        ExprKind::Some(e) => {
            out.push_str("Some(");
            fmt_expr(e, level, out);
            out.push(')');
        }
        ExprKind::None => out.push_str("None"),
        ExprKind::Ok(e) => {
            out.push_str("Ok(");
            fmt_expr(e, level, out);
            out.push(')');
        }
        ExprKind::Err(e) => {
            out.push_str("Err(");
            fmt_expr(e, level, out);
            out.push(')');
        }
        ExprKind::Try(e) => {
            fmt_expr(e, level, out);
            out.push('?');
        }
        ExprKind::Coalesce { left, right } => {
            fmt_expr(left, level, out);
            out.push_str(" ?? ");
            fmt_expr(right, level, out);
        }
        ExprKind::Range { start, end } => {
            fmt_expr(start, level, out);
            out.push_str("..");
            fmt_expr(end, level, out);
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            out.push_str("if ");
            fmt_expr(cond, level, out);
            out.push(' ');
            fmt_block(then_branch, level, out);
            if let Some(eb) = else_branch {
                out.push_str(" else ");
                fmt_expr(eb, level, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            out.push_str("match ");
            fmt_expr(scrutinee, level, out);
            out.push_str(" {\n");
            for arm in arms {
                indent(level + 1, out);
                fmt_pattern(&arm.pattern, out);
                out.push_str(" => ");
                fmt_expr(&arm.body, level + 1, out);
                out.push_str(",\n");
            }
            indent(level, out);
            out.push('}');
        }
        ExprKind::Spawn(block) => {
            out.push_str("spawn ");
            fmt_block(block, level, out);
        }
        ExprKind::Closure {
            params,
            return_type,
            body,
        } => {
            let ps: Vec<String> = params
                .iter()
                .map(|p| match &p.ty {
                    Some(t) => format!("{}: {}", p.name, fmt_type(t)),
                    None => p.name.clone(),
                })
                .collect();
            out.push_str(&format!("({})", ps.join(", ")));
            if let Some(rt) = return_type {
                out.push_str(&format!(" -> {}", fmt_type(rt)));
            }
            out.push_str(" => ");
            fmt_expr(body, level, out);
        }
        ExprKind::Block(block) => fmt_block(block, level, out),
    }
}

fn fmt_pattern(pat: &Pattern, out: &mut String) {
    match &pat.kind {
        PatternKind::Wildcard => out.push('_'),
        PatternKind::Int(v) => out.push_str(&v.to_string()),
        PatternKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        PatternKind::Str(s) => out.push_str(&format!("{s:?}")),
        PatternKind::Ident(n) => out.push_str(n),
        PatternKind::Some(n) => out.push_str(&format!("Some({n})")),
        PatternKind::None => out.push_str("None"),
        PatternKind::Ok(n) => out.push_str(&format!("Ok({n})")),
        PatternKind::Err(n) => out.push_str(&format!("Err({n})")),
        PatternKind::Enum {
            enum_name,
            variant,
            bindings,
        } => {
            out.push_str(&format!("{enum_name}.{variant}"));
            if !bindings.is_empty() {
                out.push_str(&format!("({})", bindings.join(", ")));
            }
        }
    }
}
