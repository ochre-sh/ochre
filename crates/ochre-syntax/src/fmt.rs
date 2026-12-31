use crate::ast::*;
use crate::token::Comment;
use ochre_diagnostics::Span;

/// Format a parsed Ochre `Program` into canonical 4-space indented source code.
pub fn format_program(program: &Program) -> String {
    format_program_with_comments("", program, &[])
}

/// Format a parsed Ochre `Program` while preserving comments from `source`.
pub fn format_program_with_comments(
    source: &str,
    program: &Program,
    comments: &[Comment],
) -> String {
    let mut f = Formatter {
        source,
        comments,
        comment_idx: 0,
        out: String::new(),
    };
    f.fmt_program(program);
    f.out
}

fn escape_double_quoted_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            other => out.push(other),
        }
    }
    out
}

fn item_span(item: &Item) -> Span {
    match item {
        Item::Import { span, .. } => *span,
        Item::Fn(f) => f.span,
        Item::Struct(s) => s.span,
        Item::Enum(e) => e.span,
        Item::Impl(i) => i.span,
        Item::Stmt(s) => s.span,
    }
}

fn expr_prec(expr: &Expr) -> u8 {
    match &expr.kind {
        ExprKind::Closure { .. } => prec::CLOSURE,
        ExprKind::Coalesce { .. } => prec::COALESCE,
        ExprKind::Range { .. } => prec::RANGE,
        ExprKind::Binary { op, .. } => op.precedence(),
        ExprKind::Unary { .. } => prec::UNARY,
        ExprKind::Call { .. }
        | ExprKind::Field { .. }
        | ExprKind::Index { .. }
        | ExprKind::Try(_) => prec::POSTFIX,
        _ => prec::PRIMARY,
    }
}

fn needs_parens_as_unary_operand(expr: &Expr) -> bool {
    expr_prec(expr) < prec::UNARY
}

fn needs_parens_as_postfix_target(expr: &Expr) -> bool {
    expr_prec(expr) < prec::POSTFIX
        || matches!(
            expr.kind,
            ExprKind::If { .. }
                | ExprKind::Match { .. }
                | ExprKind::Spawn(_)
                | ExprKind::StructLit { .. }
        )
}

// The parser reserves an ungrouped '{' for the body of a control-flow
// expression. Operators share that restriction; calls, collections and
// parenthesized postfix targets already delimit their own operands.
fn needs_parens_in_header(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StructLit { .. } => true,
        ExprKind::Unary { expr, .. } | ExprKind::Closure { body: expr, .. } => {
            needs_parens_in_header(expr)
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Coalesce { left, right } => {
            needs_parens_in_header(left) || needs_parens_in_header(right)
        }
        ExprKind::Range { start, end } => {
            needs_parens_in_header(start) || needs_parens_in_header(end)
        }
        _ => false,
    }
}

struct Formatter<'a> {
    source: &'a str,
    comments: &'a [Comment],
    comment_idx: usize,
    out: String,
}

impl<'a> Formatter<'a> {
    fn indent(&mut self, level: usize) {
        for _ in 0..level {
            self.out.push_str("    ");
        }
    }

    /// Emit all unconsumed comments that begin before `pos`.
    /// Returns true if at least one comment was emitted.
    fn emit_comments_before(&mut self, pos: usize, level: usize) -> bool {
        let mut emitted = false;
        while let Some(c) = self.comments.get(self.comment_idx) {
            if c.span.start >= pos {
                break;
            }
            self.indent(level);
            self.out.push_str(&c.text);
            self.out.push('\n');
            self.comment_idx += 1;
            emitted = true;
        }
        emitted
    }

    /// Emit any unconsumed inline block comments (`/* ... */`) that appear before `pos`.
    fn emit_inline_block_comments_before(&mut self, pos: usize) {
        while let Some(c) = self.comments.get(self.comment_idx) {
            if c.span.start >= pos || c.is_line {
                break;
            }
            self.out.push(' ');
            self.out.push_str(&c.text);
            self.comment_idx += 1;
        }
    }

    /// Emit a trailing inline comment if the next comment appears on the same line as `node_end`.
    fn emit_trailing_comment(&mut self, node_end: usize) {
        if self.source.is_empty() {
            return;
        }
        while let Some(c) = self.comments.get(self.comment_idx) {
            if c.span.start < node_end {
                break;
            }
            let between = self.source.get(node_end..c.span.start).unwrap_or("\n");
            if between.contains('\n') {
                break;
            }
            self.out.push(' ');
            self.out.push_str(&c.text);
            self.comment_idx += 1;
            if c.is_line {
                break;
            }
        }
    }

    fn fmt_program(&mut self, program: &Program) {
        for (i, item) in program.items.iter().enumerate() {
            if i > 0 {
                self.out.push('\n');
            }
            let span = item_span(item);
            self.emit_comments_before(span.start, 0);
            self.fmt_item(item);
            self.emit_trailing_comment(span.end);
            self.out.push('\n');
        }
        // Emit any remaining trailing comments at end of file.
        if self.comment_idx < self.comments.len() {
            if !self.out.is_empty() && !self.out.ends_with("\n\n") {
                self.out.push('\n');
            }
            self.emit_comments_before(usize::MAX, 0);
        }
    }

    fn fmt_item(&mut self, item: &Item) {
        if match item {Item::Fn(f)=>f.exported, Item::Struct(f)=>f.exported, Item::Enum(f)=>f.exported,_=>false} {
            self.out.push_str("export ");
        }
        match item {
            Item::Import { path, alias, names, .. } => {
                self.out.push_str(if names.is_empty() {"import \""} else {"from \""});
                self.out.push_str(&escape_double_quoted_str(path));
                self.out.push('"');
                if let Some(alias)=alias { self.out.push_str(&format!(" as {alias}")); }
                if !names.is_empty(){self.out.push_str(&format!(" import {}",names.join(", ")));}
            }
            Item::Impl(imp) => {
                self.out.push_str(&format!("impl {} {{\n", imp.target));
                for (i, m) in imp.methods.iter().enumerate() {
                    if i > 0 {
                        self.out.push('\n');
                    }
                    self.emit_comments_before(m.span.start, 1);
                    self.indent(1);
                    self.fmt_fn(m, 1);
                    self.emit_trailing_comment(m.span.end);
                    self.out.push('\n');
                }
                self.emit_comments_before(imp.span.end, 1);
                self.out.push('}');
            }
            Item::Struct(s) => {
                self.out.push_str(&format!("struct {} {{\n", s.name));
                for f in &s.fields {
                    self.emit_comments_before(f.span.start, 1);
                    self.indent(1);
                    self.out.push_str(&format!("{}: {}", f.name, fmt_type(&f.ty)));
                    if let Some(default) = &f.default {
                        self.out.push_str(" = ");
                        self.fmt_expr(default, 1);
                    }
                    self.out.push(',');
                    self.emit_trailing_comment(f.span.end);
                    self.out.push('\n');
                }
                self.emit_comments_before(s.span.end, 1);
                self.out.push('}');
            }
            Item::Enum(e) => {
                self.out.push_str(&format!("enum {} {{\n", e.name));
                for v in &e.variants {
                    self.emit_comments_before(v.span.start, 1);
                    self.indent(1);
                    self.out.push_str(&v.name);
                    if !v.fields.is_empty() {
                        let tys: Vec<String> = v.fields.iter().map(fmt_type).collect();
                        self.out.push_str(&format!("({})", tys.join(", ")));
                    }
                    self.out.push(',');
                    self.emit_trailing_comment(v.span.end);
                    self.out.push('\n');
                }
                self.emit_comments_before(e.span.end, 1);
                self.out.push('}');
            }
            Item::Fn(f) => self.fmt_fn(f, 0),
            Item::Stmt(s) => self.fmt_stmt(s, 0),
        }
    }

    fn fmt_fn(&mut self, f: &FnDef, level: usize) {
        if let Some(label) = &f.test_label {
            self.out.push_str(&format!("test \"{}\" ", escape_double_quoted_str(label)));
            self.fmt_block(&f.body, level);
            return;
        }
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
        self.out
            .push_str(&format!("fn {}({})", f.name, params.join(", ")));
        if let Some(rt) = &f.return_type {
            self.out.push_str(&format!(" -> {}", fmt_type(rt)));
        }
        if f.expression_body {
            self.out.push_str(" => ");
            self.fmt_expr(f.body.tail.as_deref().expect("expression body"), level);
        } else {
            self.out.push(' ');
            self.fmt_block(&f.body, level);
        }
    }

    fn fmt_block(&mut self, block: &Block, level: usize) {
        self.out.push_str("{\n");
        for s in &block.stmts {
            self.emit_comments_before(s.span.start, level + 1);
            self.indent(level + 1);
            self.fmt_stmt(s, level + 1);
            self.emit_trailing_comment(s.span.end);
            self.out.push('\n');
        }
        if let Some(tail) = &block.tail {
            self.emit_comments_before(tail.span.start, level + 1);
            self.indent(level + 1);
            self.fmt_expr(tail, level + 1);
            self.emit_trailing_comment(tail.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(block.span.end, level + 1);
        self.indent(level);
        self.out.push('}');
    }

    fn fmt_stmt(&mut self, stmt: &Stmt, level: usize) {
        match &stmt.kind {
            StmtKind::Let {
                name,
                mutable,
                ty,
                value,
            } => {
                self.out.push_str(if *mutable { "var " } else { "let " });
                self.out.push_str(name);
                if let Some(t) = ty {
                    self.out.push_str(&format!(": {}", fmt_type(t)));
                }
                self.out.push_str(" = ");
                self.fmt_expr(value, level);
            }
            StmtKind::Assign { target, op, value } => {
                match target {
                    AssignTarget::Ident(n, _) => self.out.push_str(n),
                    AssignTarget::Field { object, field, .. } => {
                        self.fmt_postfix_target(object, level);
                        self.out.push('.');
                        self.out.push_str(field);
                    }
                    AssignTarget::Index { object, index, .. } => {
                        self.fmt_postfix_target(object, level);
                        self.out.push('[');
                        self.fmt_expr(index, level);
                        self.out.push(']');
                    }
                }
                let op_str = match op {
                    AssignOp::Assign => " = ",
                    AssignOp::AddAssign => " += ",
                    AssignOp::SubAssign => " -= ",
                    AssignOp::MulAssign => " *= ",
                    AssignOp::DivAssign => " /= ",
                };
                self.out.push_str(op_str);
                self.fmt_expr(value, level);
            }
            StmtKind::Return(None) => self.out.push_str("return"),
            StmtKind::Return(Some(e)) => {
                self.out.push_str("return ");
                self.fmt_expr(e, level);
            }
            StmtKind::While { cond, body } => {
                self.out.push_str("while ");
                self.fmt_header_expr(cond, level);
                self.out.push(' ');
                self.fmt_block(body, level);
            }
            StmtKind::For { index, var, iter, body } => {
                self.out.push_str("for ");
                if let Some(index) = index {
                    self.out.push_str(&format!("{index}, "));
                }
                self.out.push_str(&format!("{var} in "));
                self.fmt_header_expr(iter, level);
                self.out.push(' ');
                self.fmt_block(body, level);
            }
            StmtKind::Break => self.out.push_str("break"),
            StmtKind::Continue => self.out.push_str("continue"),
            StmtKind::Expr(e) => self.fmt_expr(e, level),
        }
    }

    fn fmt_header_expr(&mut self, expr: &Expr, level: usize) {
        if needs_parens_in_header(expr) {
            self.out.push('(');
            self.fmt_expr(expr, level);
            self.out.push(')');
        } else {
            self.fmt_expr(expr, level);
        }
    }

    fn fmt_postfix_target(&mut self, expr: &Expr, level: usize) {
        if needs_parens_as_postfix_target(expr) {
            self.out.push('(');
            self.fmt_expr(expr, level);
            self.out.push(')');
        } else {
            self.fmt_expr(expr, level);
        }
    }

    fn fmt_expr(&mut self, expr: &Expr, level: usize) {
        match &expr.kind {
            ExprKind::Int(v) => self.out.push_str(&v.to_string()),
            ExprKind::Float(v) => {
                if v.fract() == 0.0 {
                    self.out.push_str(&format!("{v:.1}"));
                } else {
                    self.out.push_str(&v.to_string());
                }
            }
            ExprKind::Bool(b) => self.out.push_str(if *b { "true" } else { "false" }),
            ExprKind::Str(s) => {
                self.out.push('"');
                self.out.push_str(&escape_double_quoted_str(s));
                self.out.push('"');
            }
            ExprKind::RawStr(s) => {
                self.out.push('\'');
                self.out.push_str(s);
                self.out.push('\'');
            }
            ExprKind::InterpolatedStr(parts) => {
                self.out.push('"');
                for p in parts {
                    match p {
                        InterpPart::Literal(s) => {
                            self.out.push_str(&escape_double_quoted_str(s));
                        }
                        InterpPart::Expr(e) => {
                            self.out.push('{');
                            self.fmt_expr(e, level);
                            self.out.push('}');
                        }
                    }
                }
                self.out.push('"');
            }
            ExprKind::Ident(n) => self.out.push_str(n),
            ExprKind::List(elems) => {
                self.out.push('[');
                for (i, e) in elems.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    self.fmt_expr(e, level);
                }
                self.out.push(']');
            }
            ExprKind::Map(entries) => {
                self.out.push_str("#{");
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    self.fmt_expr(k, level);
                    self.out.push_str(": ");
                    self.fmt_expr(v, level);
                }
                self.out.push('}');
            }
            ExprKind::Unary { op, expr: e } => {
                self.out.push(match op {
                    UnaryOp::Neg => '-',
                    UnaryOp::Not => '!',
                });
                if needs_parens_as_unary_operand(e) {
                    self.out.push('(');
                    self.fmt_expr(e, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(e, level);
                }
            }
            ExprKind::Binary { op, left, right } => {
                let parent_prec = op.precedence();
                let wrap_left = expr_prec(left) < parent_prec;
                if wrap_left {
                    self.out.push('(');
                    self.fmt_expr(left, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(left, level);
                }

                self.emit_inline_block_comments_before(right.span.start);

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
                self.out.push_str(sym);

                // All binary operators are left-associative; preserve right-side grouping
                // even for `+`/`*` so floating-point associativity and AST structure are exact.
                let wrap_right = expr_prec(right) <= parent_prec;
                if wrap_right {
                    self.out.push('(');
                    self.fmt_expr(right, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(right, level);
                }
            }
            ExprKind::Call { callee, args } => {
                self.fmt_postfix_target(callee, level);
                self.out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    self.fmt_expr(a, level);
                }
                self.out.push(')');
            }
            ExprKind::Field { object, field } => {
                self.fmt_postfix_target(object, level);
                if self.source.get(object.span.end..expr.span.end)
                    .is_some_and(|gap| gap.contains('\n'))
                {
                    self.emit_trailing_comment(object.span.end);
                    self.out.push('\n');
                    self.emit_comments_before(expr.span.end, level + 1);
                    self.indent(level + 1);
                }
                self.out.push('.');
                self.out.push_str(field);
            }
            ExprKind::Index { object, index } => {
                self.fmt_postfix_target(object, level);
                self.out.push('[');
                self.fmt_expr(index, level);
                self.out.push(']');
            }
            ExprKind::StructLit { name, fields } => {
                self.out.push_str(&format!("{name} {{ "));
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    self.out.push_str(&field.name);
                    if !field.shorthand {
                        self.out.push_str(": ");
                        self.fmt_expr(&field.value, level);
                    }
                }
                self.out.push_str(" }");
            }
            ExprKind::EnumLit {
                enum_name,
                variant,
                args,
            } => {
                self.out.push_str(&format!("{enum_name}.{variant}"));
                if !args.is_empty() {
                    self.out.push('(');
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            self.out.push_str(", ");
                        }
                        self.fmt_expr(a, level);
                    }
                    self.out.push(')');
                }
            }
            ExprKind::Some(e) => {
                self.out.push_str("Some(");
                self.fmt_expr(e, level);
                self.out.push(')');
            }
            ExprKind::None => self.out.push_str("None"),
            ExprKind::Ok(e) => {
                self.out.push_str("Ok(");
                self.fmt_expr(e, level);
                self.out.push(')');
            }
            ExprKind::Err(e) => {
                self.out.push_str("Err(");
                self.fmt_expr(e, level);
                self.out.push(')');
            }
            ExprKind::Try(e) => {
                self.fmt_postfix_target(e, level);
                if self.out.ends_with('?') {
                    self.out.push(' ');
                }
                self.out.push('?');
            }
            ExprKind::Coalesce { left, right } => {
                if expr_prec(left) < prec::COALESCE {
                    self.out.push('(');
                    self.fmt_expr(left, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(left, level);
                }
                self.out.push_str(" ?? ");
                if expr_prec(right) <= prec::COALESCE {
                    self.out.push('(');
                    self.fmt_expr(right, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(right, level);
                }
            }
            ExprKind::Range { start, end } => {
                if expr_prec(start) < prec::RANGE {
                    self.out.push('(');
                    self.fmt_expr(start, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(start, level);
                }
                self.out.push_str("..");
                if expr_prec(end) <= prec::RANGE {
                    self.out.push('(');
                    self.fmt_expr(end, level);
                    self.out.push(')');
                } else {
                    self.fmt_expr(end, level);
                }
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.out.push_str("if ");
                self.fmt_header_expr(cond, level);
                self.out.push(' ');
                self.fmt_block(then_branch, level);
                if let Some(eb) = else_branch {
                    self.emit_inline_block_comments_before(eb.span.start);
                    self.out.push_str(" else ");
                    self.fmt_expr(eb, level);
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.out.push_str("match ");
                self.fmt_header_expr(scrutinee, level);
                self.out.push_str(" {\n");
                for arm in arms {
                    self.emit_comments_before(arm.span.start, level + 1);
                    self.indent(level + 1);
                    fmt_pattern(&arm.pattern, &mut self.out);
                    self.out.push_str(" => ");
                    self.fmt_expr(&arm.body, level + 1);
                    self.out.push(',');
                    self.emit_trailing_comment(arm.span.end);
                    self.out.push('\n');
                }
                self.emit_comments_before(expr.span.end, level + 1);
                self.indent(level);
                self.out.push('}');
            }
            ExprKind::Spawn(block) => {
                self.out.push_str("spawn ");
                self.fmt_block(block, level);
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
                // Grouping the whole closure extends its span. In (x => ...),
                // unlike ((x) => ...), the arrow still follows the parameter.
                if params.len() == 1
                    && (params[0].span.start == expr.span.start
                        || self.source.get(params[0].span.end..body.span.start)
                            .is_some_and(|gap| gap.trim_start().starts_with("=>")))
                {
                    self.out.push_str(&ps[0]);
                } else {
                    self.out.push_str(&format!("({})", ps.join(", ")));
                }
                if let Some(rt) = return_type {
                    self.out.push_str(&format!(" -> {}", fmt_type(rt)));
                }
                self.out.push_str(" => ");
                self.fmt_expr(body, level);
            }
            ExprKind::Block(block) => self.fmt_block(block, level),
        }
    }
}

fn fmt_type(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeExprKind::Named(n) => n.clone(),
        TypeExprKind::Qualified { module, name } => format!("{module}.{name}"),
        TypeExprKind::List(t) => format!("List<{}>", fmt_type(t)),
        TypeExprKind::Map(k, v) => format!("Map<{}, {}>", fmt_type(k), fmt_type(v)),
        TypeExprKind::Option(t) => {
            let inner = fmt_type(t);
            if inner.ends_with('?') {
                format!("{inner} ?")
            } else {
                format!("{inner}?")
            }
        }
        TypeExprKind::Result(ok, err) => format!("{}!{}", fmt_type(ok), fmt_type(err)),
        TypeExprKind::Task(t) => format!("Task<{}>", fmt_type(t)),
        TypeExprKind::Channel(t) => format!("Channel<{}>", fmt_type(t)),
    }
}

fn fmt_pattern(pat: &Pattern, out: &mut String) {
    match &pat.kind {
        PatternKind::Wildcard => out.push('_'),
        PatternKind::Int(v) => out.push_str(&v.to_string()),
        PatternKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        PatternKind::Str(s) => {
            out.push('"');
            out.push_str(&escape_double_quoted_str(s));
            out.push('"');
        }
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
