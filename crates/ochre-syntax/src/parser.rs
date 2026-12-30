use crate::ast::*;
use crate::lexer::Lexer;
use crate::token::{StrPart, Token, TokenKind};
use ochre_diagnostics::{Diagnostic, Span};

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    /// Disables `Ident { ... }` struct literal parsing inside `if`/`while`/`match` headers.
    no_struct_lit: bool,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            diagnostics: Vec::new(),
            no_struct_lit: false,
        }
    }

    pub fn parse_program(mut self) -> (Program, Vec<Diagnostic>) {
        let mut items = Vec::new();
        while !self.at_eof() {
            if self.at(&TokenKind::Semi) {
                self.bump();
                continue;
            }
            if let Some(item) = self.parse_item() {
                let had_semi = self.eat(&TokenKind::Semi);
                if !had_semi && !self.at_eof() && !self.peek().preceded_by_newline {
                    self.emit_missing_separator_diag(Some(&item));
                    self.synchronize();
                }
                items.push(item);
            } else {
                self.synchronize();
            }
        }
        (Program { items }, self.diagnostics)
    }

    fn emit_missing_separator_diag(&mut self, prev_item: Option<&Item>) {
        let next_tok = self.peek().clone();
        let trailing_ident = prev_item.and_then(|item| match item {
            Item::Stmt(s) => trailing_bare_ident_in_stmt(s),
            _ => None,
        });
        let mut diag = Diagnostic::error(
            "expected newline or `;` between statements",
            next_tok.span,
        )
        .with_label("unexpected token on the same line");
        if let Some(callee) = trailing_ident {
            diag = diag.with_help(format!(
                "if you meant to call `{callee}`, wrap the argument in parentheses: `{callee}(...)`"
            ));
        }
        self.diagnostics.push(diag);
    }

    fn emit_missing_stmt_separator_diag(&mut self, prev_stmt: &Stmt) {
        let next_tok = self.peek().clone();
        let mut diag = Diagnostic::error(
            "expected newline or `;` between statements",
            next_tok.span,
        )
        .with_label("unexpected token on the same line");
        if let Some(callee) = trailing_bare_ident_in_stmt(prev_stmt) {
            diag = diag.with_help(format!(
                "if you meant to call `{callee}`, wrap the argument in parentheses: `{callee}(...)`"
            ));
        }
        self.diagnostics.push(diag);
    }

    pub fn parse_single_expr(mut self) -> (Option<Expr>, Vec<Diagnostic>) {
        let expr = self.parse_expr();
        (expr, self.diagnostics)
    }

    fn parse_item(&mut self) -> Option<Item> {
        match self.peek_kind() {
            TokenKind::Ident(name) if name == "test" && self.tokens.get(self.pos + 1)
                .is_some_and(|t| !t.preceded_by_newline && matches!(t.kind,
                    TokenKind::Str(_) | TokenKind::RawStr(_) | TokenKind::InterpolatedStr(_))) =>
            {
                self.parse_named_test().map(Item::Fn)
            }
            TokenKind::Ident(word) if word=="export" && self.tokens.get(self.pos+1).is_some_and(|t| !t.preceded_by_newline && matches!(t.kind,TokenKind::Fn|TokenKind::Enum|TokenKind::Struct)) => {
                let start=self.bump().span;
                let mut item=self.parse_item()?;
                match &mut item {
                    Item::Fn(f)=>{ f.exported=true; f.span=start.merge(f.span); }
                    Item::Struct(f)=>{ f.exported=true; f.span=start.merge(f.span); }
                    Item::Enum(f)=>{ f.exported=true; f.span=start.merge(f.span); }
                    _=>unreachable!()
                }
                Some(item)
            }
            TokenKind::Ident(word) if word=="from" && self.tokens.get(self.pos+1).is_some_and(|t|!t.preceded_by_newline && matches!(t.kind,TokenKind::Str(_)|TokenKind::RawStr(_))) => self.parse_import(true),
            TokenKind::Import => self.parse_import(false),
            TokenKind::Fn => self.parse_fn(None).map(Item::Fn),
            TokenKind::Struct => self.parse_struct().map(Item::Struct),
            TokenKind::Enum => self.parse_enum().map(Item::Enum),
            TokenKind::Impl => self.parse_impl().map(Item::Impl),
            _ => self.parse_stmt().map(Item::Stmt),
        }
    }

    fn parse_named_test(&mut self) -> Option<FnDef> {
        let start = self.bump().span;
        let label = self.bump();
        let text = match label.kind {
            TokenKind::Str(s) | TokenKind::RawStr(s)
                if !s.trim().is_empty() && !s.chars().any(char::is_control) => s,
            _ => {
                self.diagnostics.push(Diagnostic::error(
                    "test names must be nonempty, single-line string literals without interpolation",
                    label.span,
                ));
                return None;
            }
        };
        let body = self.parse_block()?;
        Some(FnDef {
            exported: false,
            // Unspellable as an identifier, and local to the declaring file.
            name: format!("test#{}#{text}", start.file_id),
            test_label: Some(text),
            expression_body: false,
            name_span: label.span,
            params: Vec::new(),
            return_type: None,
            span: start.merge(body.span),
            body,
        })
    }

    fn parse_import(&mut self, selective: bool) -> Option<Item> {
        let start = self.bump().span;
        let tok = self.peek().clone();
        if let TokenKind::Str(path) | TokenKind::RawStr(path) = tok.kind {
            self.bump();
            let mut names=Vec::new();
            let mut alias=None;
            if selective {
                self.expect(&TokenKind::Import)?;
                loop {
                    names.push(self.expect_ident("exported name")?.0);
                    if !self.eat(&TokenKind::Comma) {break;}
                }
            } else if !self.peek().preceded_by_newline && matches!(self.peek_kind(),TokenKind::Ident(n) if n=="as") {
                self.bump();
                alias=Some(self.expect_ident("module alias")?.0);
            }
            Some(Item::Import {path, alias, names, span:start.merge(self.tokens[self.pos-1].span)})
        } else {
            self.diagnostics.push(
                Diagnostic::error("expected string path after `import`", tok.span)
                    .with_help("example: `import \"./math.och\"`"),
            );
            None
        }
    }

    fn parse_impl(&mut self) -> Option<ImplBlock> {
        let start = self.expect(&TokenKind::Impl)?.span;
        let (target, _) = self.expect_ident("struct name")?;
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            if let Some(m) = self.parse_fn(Some(&target)) {
                methods.push(m);
            } else {
                self.synchronize();
            }
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(ImplBlock {
            target,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_fn(&mut self, self_type: Option<&str>) -> Option<FnDef> {
        let start = self.expect(&TokenKind::Fn)?.span;
        let (name, name_span) = self.expect_ident("function name")?;
        self.expect(&TokenKind::LParen)?;
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) && !self.at_eof() {
            let (p_name, p_span) = self.expect_ident("parameter name")?;
            let ty = if p_name == "self" && !self.at(&TokenKind::Colon) {
                if let Some(st) = self_type {
                    TypeExpr {
                        kind: TypeExprKind::Named(st.to_string()),
                        span: p_span,
                    }
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "`self` parameter is only valid inside an `impl` block",
                        p_span,
                    ));
                    return None;
                }
            } else {
                self.expect(&TokenKind::Colon)?;
                self.parse_type()?
            };
            let span = p_span.merge(ty.span);
            params.push(Param {
                name: p_name,
                ty,
                span,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        let return_type = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let expression_body = self.eat(&TokenKind::FatArrow);
        let body = if expression_body {
            let value = self.parse_expr()?;
            Block { span: value.span, stmts: Vec::new(), tail: Some(Box::new(value)) }
        } else {
            self.parse_block()?
        };
        let span = start.merge(body.span);
        Some(FnDef {
            exported: false,
            test_label: None,
            expression_body,
            name,
            name_span,
            params,
            return_type,
            body,
            span,
        })
    }

    fn parse_struct(&mut self) -> Option<StructDef> {
        let start = self.expect(&TokenKind::Struct)?.span;
        let (name, name_span) = self.expect_ident("struct name")?;
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let (f_name, f_span) = self.expect_ident("field name")?;
            self.expect(&TokenKind::Colon)?;
            let ty = self.parse_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                let value = self.parse_expr()?;
                if !is_field_default(&value) {
                    self.diagnostics.push(Diagnostic::error(
                        "a field default must be a literal value", value.span,
                    ).with_help("pass computed values explicitly when creating the struct"));
                }
                Some(value)
            } else {
                None
            };
            let span = f_span.merge(default.as_ref().map_or(ty.span, |e| e.span));
            fields.push(FieldDef {
                default,
                name: f_name,
                ty,
                span,
            });
            if !self.eat(&TokenKind::Comma) {
                self.eat(&TokenKind::Semi);
            }
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(StructDef {
            exported: false,
            name,
            name_span,
            fields,
            span: start.merge(end),
        })
    }

    fn parse_enum(&mut self) -> Option<EnumDef> {
        let start = self.expect(&TokenKind::Enum)?.span;
        let (name, name_span) = self.expect_ident("enum name")?;
        self.expect(&TokenKind::LBrace)?;
        let mut variants = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let (v_name, v_span) = self.expect_ident("variant name")?;
            let mut fields = Vec::new();
            let mut end_span = v_span;
            if self.eat(&TokenKind::LParen) {
                while !self.at(&TokenKind::RParen) && !self.at_eof() {
                    fields.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                end_span = self.expect(&TokenKind::RParen)?.span;
            }
            variants.push(VariantDef {
                name: v_name,
                fields,
                span: v_span.merge(end_span),
            });
            if !self.eat(&TokenKind::Comma) {
                self.eat(&TokenKind::Semi);
            }
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(EnumDef {
            exported: false,
            name,
            name_span,
            variants,
            span: start.merge(end),
        })
    }

    fn parse_type(&mut self) -> Option<TypeExpr> {
        let mut base = self.parse_base_type()?;

        // Postfix `?` for Option<T>
        while self.at(&TokenKind::Question) && !self.peek().preceded_by_newline {
            let q_span = self.bump().span;
            let span = base.span.merge(q_span);
            base = TypeExpr {
                kind: TypeExprKind::Option(Box::new(base)),
                span,
            };
        }

        // Infix `!` for Result<T, E>
        if self.at(&TokenKind::Bang) && !self.peek().preceded_by_newline {
            self.bump();
            let err_ty = self.parse_type()?;
            let span = base.span.merge(err_ty.span);
            base = TypeExpr {
                kind: TypeExprKind::Result(Box::new(base), Box::new(err_ty)),
                span,
            };
        }

        Some(base)
    }

    fn parse_base_type(&mut self) -> Option<TypeExpr> {
        let (name, span) = self.expect_ident("type name")?;
        if name == "List" && self.eat(&TokenKind::Lt) {
            let inner = self.parse_type()?;
            let end = self.expect(&TokenKind::Gt)?.span;
            return Some(TypeExpr {
                kind: TypeExprKind::List(Box::new(inner)),
                span: span.merge(end),
            });
        }
        if name == "Map" && self.eat(&TokenKind::Lt) {
            let key = self.parse_type()?;
            self.expect(&TokenKind::Comma)?;
            let val = self.parse_type()?;
            let end = self.expect(&TokenKind::Gt)?.span;
            return Some(TypeExpr {
                kind: TypeExprKind::Map(Box::new(key), Box::new(val)),
                span: span.merge(end),
            });
        }
        if name == "Task" && self.eat(&TokenKind::Lt) {
            let inner = self.parse_type()?;
            let end = self.expect(&TokenKind::Gt)?.span;
            return Some(TypeExpr {
                kind: TypeExprKind::Task(Box::new(inner)),
                span: span.merge(end),
            });
        }
        if name == "Channel" && self.eat(&TokenKind::Lt) {
            let inner = self.parse_type()?;
            let end = self.expect(&TokenKind::Gt)?.span;
            return Some(TypeExpr {
                kind: TypeExprKind::Channel(Box::new(inner)),
                span: span.merge(end),
            });
        }
        if self.eat(&TokenKind::Dot) {
            let (member, end) = self.expect_ident("type name")?;
            return Some(TypeExpr {
                kind: TypeExprKind::Qualified {
                    module: name,
                    name: member,
                },
                span: span.merge(end),
            });
        }
        Some(TypeExpr {
            kind: TypeExprKind::Named(name),
            span,
        })
    }

    fn parse_block(&mut self) -> Option<Block> {
        let start = self.expect(&TokenKind::LBrace)?.span;
        let mut stmts = Vec::new();
        let mut tail = None;

        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            let stmt = match self.parse_stmt() {
                Some(s) => s,
                // Leave the closing brace for this block. Consuming it during
                // recovery can swallow every declaration following the block.
                None if self.at(&TokenKind::RBrace) => break,
                None => {
                    self.synchronize();
                    continue;
                }
            };
            let had_semi = self.eat(&TokenKind::Semi);

            if self.at(&TokenKind::RBrace) && !had_semi {
                if let StmtKind::Expr(expr) = stmt.kind {
                    tail = Some(Box::new(expr));
                    break;
                }
            }
            if !had_semi
                && !self.at(&TokenKind::RBrace)
                && !self.at_eof()
                && !self.peek().preceded_by_newline
            {
                self.emit_missing_stmt_separator_diag(&stmt);
                self.synchronize();
            }
            stmts.push(stmt);
        }

        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(Block {
            stmts,
            tail,
            span: start.merge(end),
        })
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        match self.peek_kind() {
            TokenKind::Let | TokenKind::Var => self.parse_let_stmt(),
            TokenKind::Return => self.parse_return_stmt(),
            TokenKind::While => self.parse_while_stmt(),
            TokenKind::For => self.parse_for_stmt(),
            TokenKind::Break => {
                let span = self.bump().span;
                Some(Stmt {
                    kind: StmtKind::Break,
                    span,
                })
            }
            TokenKind::Continue => {
                let span = self.bump().span;
                Some(Stmt {
                    kind: StmtKind::Continue,
                    span,
                })
            }
            _ => {
                let expr = self.parse_expr()?;
                if let Some(op) = self.peek_assign_op() {
                    self.bump();
                    let value = self.parse_expr()?;
                    let span = expr.span.merge(value.span);
                    let target = match expr.kind {
                        ExprKind::Ident(name) => AssignTarget::Ident(name, expr.span),
                        ExprKind::Field { object, field } => AssignTarget::Field {
                            object,
                            field,
                            span: expr.span,
                        },
                        ExprKind::Index { object, index } => AssignTarget::Index {
                            object,
                            index,
                            span: expr.span,
                        },
                        _ => {
                            self.diagnostics.push(Diagnostic::error(
                                "invalid assignment target",
                                expr.span,
                            ));
                            return None;
                        }
                    };
                    Some(Stmt {
                        kind: StmtKind::Assign { target, op, value },
                        span,
                    })
                } else {
                    let span = expr.span;
                    Some(Stmt {
                        kind: StmtKind::Expr(expr),
                        span,
                    })
                }
            }
        }
    }

    fn peek_assign_op(&self) -> Option<AssignOp> {
        if self.peek().preceded_by_newline {
            return None;
        }
        match self.peek_kind() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::AddAssign),
            TokenKind::MinusEq => Some(AssignOp::SubAssign),
            TokenKind::StarEq => Some(AssignOp::MulAssign),
            TokenKind::SlashEq => Some(AssignOp::DivAssign),
            _ => None,
        }
    }

    fn parse_let_stmt(&mut self) -> Option<Stmt> {
        let tok = self.bump();
        let mutable = tok.kind == TokenKind::Var;
        let start = tok.span;
        let (name, _) = self.expect_ident("variable name")?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Eq)?;
        let value = self.parse_expr()?;
        let span = start.merge(value.span);
        Some(Stmt {
            kind: StmtKind::Let {
                name,
                mutable,
                ty,
                value,
            },
            span,
        })
    }

    fn parse_return_stmt(&mut self) -> Option<Stmt> {
        let start = self.expect(&TokenKind::Return)?.span;
        if self.at_eof()
            || self.at(&TokenKind::Semi)
            || self.at(&TokenKind::RBrace)
            || self.peek().preceded_by_newline
        {
            return Some(Stmt {
                kind: StmtKind::Return(None),
                span: start,
            });
        }
        let expr = self.parse_expr()?;
        let span = start.merge(expr.span);
        Some(Stmt {
            kind: StmtKind::Return(Some(expr)),
            span,
        })
    }

    fn parse_while_stmt(&mut self) -> Option<Stmt> {
        let start = self.expect(&TokenKind::While)?.span;
        let cond = self.with_no_struct_lit(|p| p.parse_expr())?;
        let body = self.parse_block()?;
        let span = start.merge(body.span);
        Some(Stmt {
            kind: StmtKind::While { cond, body },
            span,
        })
    }

    fn parse_for_stmt(&mut self) -> Option<Stmt> {
        let start = self.expect(&TokenKind::For)?.span;
        let (first, first_span) = self.expect_ident("loop variable")?;
        let (index, var) = if self.eat(&TokenKind::Comma) {
            let (value, value_span) = self.expect_ident("loop value after the index")?;
            if first == value {
                self.diagnostics.push(
                    Diagnostic::error("loop index and value must have distinct names", value_span)
                        .with_related(first_span, "index declared here"),
                );
            }
            (Some(first), value)
        } else {
            (None, first)
        };
        self.expect(&TokenKind::In)?;
        let iter = self.with_no_struct_lit(|p| p.parse_expr())?;
        let body = self.parse_block()?;
        let span = start.merge(body.span);
        Some(Stmt {
            kind: StmtKind::For { index, var, iter, body },
            span,
        })
    }

    fn parse_expr(&mut self) -> Option<Expr> {
        if matches!(self.peek_kind(), TokenKind::Ident(_))
            && self.tokens.get(self.pos + 1).is_some_and(|t| {
                !t.preceded_by_newline && t.kind == TokenKind::FatArrow
            })
        {
            let (name, span) = self.expect_ident("closure parameter")?;
            self.bump();
            let body = self.parse_expr()?;
            return Some(Expr {
                span: span.merge(body.span),
                kind: ExprKind::Closure {
                    params: vec![ClosureParam { name, ty: None, span }],
                    return_type: None,
                    body: Box::new(body),
                },
            });
        }
        self.parse_prec(1)
    }

    fn parse_prec(&mut self, min_prec: u8) -> Option<Expr> {
        let mut lhs = self.parse_unary()?;

        loop {
            // Do not continue binary expression across a newline unless it's a clearly non-prefix operator
            if self.peek().preceded_by_newline {
                break;
            }

            if self.at(&TokenKind::QuestionQuestion) {
                let prec = prec::COALESCE;
                if prec < min_prec {
                    break;
                }
                self.bump();
                let rhs = self.parse_prec(prec + 1)?;
                let span = lhs.span.merge(rhs.span);
                lhs = Expr {
                    kind: ExprKind::Coalesce {
                        left: Box::new(lhs),
                        right: Box::new(rhs),
                    },
                    span,
                };
                continue;
            }

            if self.at(&TokenKind::DotDot) {
                let prec = prec::RANGE;
                if prec < min_prec {
                    break;
                }
                self.bump();
                let rhs = self.parse_prec(prec + 1)?;
                let span = lhs.span.merge(rhs.span);
                lhs = Expr {
                    kind: ExprKind::Range {
                        start: Box::new(lhs),
                        end: Box::new(rhs),
                    },
                    span,
                };
                continue;
            }

            let Some((op, prec)) = self.peek_binary_op() else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.bump();
            let rhs = self.parse_prec(prec + 1)?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                },
                span,
            };
        }

        Some(lhs)
    }

    fn peek_binary_op(&self) -> Option<(BinaryOp, u8)> {
        let op = match self.peek_kind() {
            TokenKind::PipePipe => BinaryOp::Or,
            TokenKind::AmpAmp => BinaryOp::And,
            TokenKind::EqEq => BinaryOp::Eq,
            TokenKind::BangEq => BinaryOp::Neq,
            TokenKind::Lt => BinaryOp::Lt,
            TokenKind::LtEq => BinaryOp::LtEq,
            TokenKind::Gt => BinaryOp::Gt,
            TokenKind::GtEq => BinaryOp::GtEq,
            TokenKind::Plus => BinaryOp::Add,
            TokenKind::Minus => BinaryOp::Sub,
            TokenKind::Star => BinaryOp::Mul,
            TokenKind::Slash => BinaryOp::Div,
            TokenKind::Percent => BinaryOp::Mod,
            _ => return None,
        };
        Some((op, op.precedence()))
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        match self.peek_kind() {
            TokenKind::Minus => {
                let start = self.bump().span;
                const I64_MIN_MAGNITUDE: u64 = (i64::MAX as u64) + 1;
                if let TokenKind::Int(I64_MIN_MAGNITUDE) = self.peek_kind() {
                    let end = self.bump().span;
                    return Some(Expr {
                        kind: ExprKind::Int(i64::MIN),
                        span: start.merge(end),
                    });
                }
                let expr = self.parse_unary()?;
                let span = start.merge(expr.span);
                Some(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Bang => {
                let start = self.bump().span;
                let expr = self.parse_unary()?;
                let span = start.merge(expr.span);
                Some(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Not,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;

        loop {
            // A leading dot cannot start a statement. Other postfix operators
            // still stop at a newline so adjacent statements stay independent.
            if self.peek().preceded_by_newline && !self.at(&TokenKind::Dot) {
                break;
            }
            match self.peek_kind() {
                TokenKind::LParen => {
                    self.bump();
                    let args = self.with_struct_lit(|p| {
                        let mut args = Vec::new();
                        while !p.at(&TokenKind::RParen) && !p.at_eof() {
                            args.push(p.parse_expr()?);
                            if !p.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                        Some(args)
                    })?;
                    let end = self.expect(&TokenKind::RParen)?.span;
                    let span = expr.span.merge(end);
                    // Convert `EnumName.Variant(args)` into `ExprKind::EnumLit`
                    expr = match expr.kind {
                        ExprKind::EnumLit {
                            enum_name,
                            variant,
                            args: existing,
                        } if existing.is_empty() => Expr {
                            kind: ExprKind::EnumLit {
                                enum_name,
                                variant,
                                args,
                            },
                            span,
                        },
                        _ => Expr {
                            kind: ExprKind::Call {
                                callee: Box::new(expr),
                                args,
                            },
                            span,
                        },
                    };
                }
                TokenKind::Dot => {
                    self.bump();
                    let (field, f_span) = self.expect_ident("field or variant name")?;
                    let span = expr.span.merge(f_span);
                    // Heuristic: Uppercase `Ident.Variant` is an Enum variant literal.
                    if let ExprKind::Ident(ref name) = expr.kind {
                        if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                            expr = Expr {
                                kind: ExprKind::EnumLit {
                                    enum_name: name.clone(),
                                    variant: field,
                                    args: Vec::new(),
                                },
                                span,
                            };
                            continue;
                        }
                        // Qualified struct constructor: `module.Type { field: val }`
                        if !self.no_struct_lit
                            && self.at(&TokenKind::LBrace)
                            && !self.peek().preceded_by_newline
                            && field.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                        {
                            let (fields, end) = self.parse_struct_lit_fields()?;
                            expr = Expr {
                                kind: ExprKind::StructLit {
                                    name: format!("{name}.{field}"),
                                    fields,
                                },
                                span: expr.span.merge(end),
                            };
                            continue;
                        }
                    }
                    // Qualified enum variant: `module.Enum.Variant`
                    if let ExprKind::Field {
                        ref object,
                        field: ref type_name,
                    } = expr.kind
                    {
                        if let ExprKind::Ident(ref module) = object.kind {
                            if type_name
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_uppercase())
                            {
                                expr = Expr {
                                    kind: ExprKind::EnumLit {
                                        enum_name: format!("{module}.{type_name}"),
                                        variant: field,
                                        args: Vec::new(),
                                    },
                                    span,
                                };
                                continue;
                            }
                        }
                    }
                    expr = Expr {
                        kind: ExprKind::Field {
                            object: Box::new(expr),
                            field,
                        },
                        span,
                    };
                }
                TokenKind::LBracket => {
                    self.bump();
                    let index = self.with_struct_lit(|p| p.parse_expr())?;
                    let end = self.expect(&TokenKind::RBracket)?.span;
                    let span = expr.span.merge(end);
                    expr = Expr {
                        kind: ExprKind::Index {
                            object: Box::new(expr),
                            index: Box::new(index),
                        },
                        span,
                    };
                }
                TokenKind::Question => {
                    let q_span = self.bump().span;
                    let span = expr.span.merge(q_span);
                    expr = Expr {
                        kind: ExprKind::Try(Box::new(expr)),
                        span,
                    };
                }
                _ => break,
            }
        }

        Some(expr)
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.bump();
                let val = match i64::try_from(v) {
                    Ok(i) => i,
                    Err(_) => {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!("invalid integer literal `{v}`"),
                                tok.span,
                            )
                            .with_help(
                                "signed 64-bit integers range from -9223372036854775808 to 9223372036854775807",
                            ),
                        );
                        0
                    }
                };
                Some(Expr {
                    kind: ExprKind::Int(val),
                    span: tok.span,
                })
            }
            TokenKind::Float(v) => {
                self.bump();
                Some(Expr {
                    kind: ExprKind::Float(v),
                    span: tok.span,
                })
            }
            TokenKind::True => {
                self.bump();
                Some(Expr {
                    kind: ExprKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.bump();
                Some(Expr {
                    kind: ExprKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::Str(s) => {
                self.bump();
                Some(Expr {
                    kind: ExprKind::Str(s),
                    span: tok.span,
                })
            }
            TokenKind::RawStr(s) => {
                self.bump();
                Some(Expr {
                    kind: ExprKind::RawStr(s),
                    span: tok.span,
                })
            }
            TokenKind::InterpolatedStr(parts) => {
                self.bump();
                let mut parsed_parts = Vec::new();
                for part in parts {
                    match part {
                        StrPart::Literal(s) => parsed_parts.push(InterpPart::Literal(s)),
                        StrPart::Expr { source, offset } => {
                            let (sub_tokens, mut lex_diags) =
                                Lexer::with_offset_and_file(&source, offset, tok.span.file_id)
                                    .tokenize();
                            self.diagnostics.append(&mut lex_diags);
                            let (sub_expr, mut parse_diags) =
                                Parser::new(sub_tokens).parse_single_expr();
                            self.diagnostics.append(&mut parse_diags);
                            if let Some(e) = sub_expr {
                                parsed_parts.push(InterpPart::Expr(e));
                            }
                        }
                    }
                }
                Some(Expr {
                    kind: ExprKind::InterpolatedStr(parsed_parts),
                    span: tok.span,
                })
            }
            TokenKind::None => {
                self.bump();
                Some(Expr {
                    kind: ExprKind::None,
                    span: tok.span,
                })
            }
            TokenKind::Some => {
                self.bump();
                self.expect(&TokenKind::LParen)?;
                let inner = self.with_struct_lit(|p| p.parse_expr())?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Expr {
                    kind: ExprKind::Some(Box::new(inner)),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Ok => {
                self.bump();
                self.expect(&TokenKind::LParen)?;
                let inner = self.with_struct_lit(|p| p.parse_expr())?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Expr {
                    kind: ExprKind::Ok(Box::new(inner)),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Err => {
                self.bump();
                self.expect(&TokenKind::LParen)?;
                let inner = self.with_struct_lit(|p| p.parse_expr())?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Expr {
                    kind: ExprKind::Err(Box::new(inner)),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Ident(name) => {
                self.bump();
                // Struct literal: `User { name: "Ada", age: 28 }`
                if !self.no_struct_lit
                    && self.at(&TokenKind::LBrace)
                    && !self.peek().preceded_by_newline
                    && name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                {
                    let (fields, end) = self.parse_struct_lit_fields()?;
                    return Some(Expr {
                        kind: ExprKind::StructLit { name, fields },
                        span: tok.span.merge(end),
                    });
                }
                Some(Expr {
                    kind: ExprKind::Ident(name),
                    span: tok.span,
                })
            }
            TokenKind::LParen => {
                if self.is_closure_ahead() {
                    return self.parse_closure();
                }
                self.bump();
                let inner = self.with_struct_lit(|p| p.parse_expr())?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Expr {
                    kind: inner.kind,
                    span: tok.span.merge(end),
                })
            }
            TokenKind::LBracket => {
                self.bump();
                let elems = self.with_struct_lit(|p| {
                    let mut elems = Vec::new();
                    while !p.at(&TokenKind::RBracket) && !p.at_eof() {
                        elems.push(p.parse_expr()?);
                        if !p.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    Some(elems)
                })?;
                let end = self.expect(&TokenKind::RBracket)?.span;
                Some(Expr {
                    kind: ExprKind::List(elems),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::HashBrace => {
                self.bump();
                let entries = self.with_struct_lit(|p| {
                    let mut entries = Vec::new();
                    while !p.at(&TokenKind::RBrace) && !p.at_eof() {
                        let k = p.parse_expr()?;
                        p.expect(&TokenKind::Colon)?;
                        let v = p.parse_expr()?;
                        entries.push((k, v));
                        if !p.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    Some(entries)
                })?;
                let end = self.expect(&TokenKind::RBrace)?.span;
                Some(Expr {
                    kind: ExprKind::Map(entries),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::If => self.parse_if_expr(),
            TokenKind::Match => self.parse_match_expr(),
            TokenKind::Spawn => {
                let start = self.bump().span;
                let block = self.parse_block()?;
                let span = start.merge(block.span);
                Some(Expr {
                    kind: ExprKind::Spawn(block),
                    span,
                })
            }
            TokenKind::LBrace => {
                let block = self.parse_block()?;
                let span = block.span;
                Some(Expr {
                    kind: ExprKind::Block(block),
                    span,
                })
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("expected an expression", tok.span)
                        .with_label(format!("found {}", tok.kind.description())),
                );
                None
            }
        }
    }

    /// Look ahead from `(` to see if this is a TypeScript-style closure:
    /// `() => ...`, `(x) => ...`, `(x: Int, y: Int) => ...`, `(x: Int) -> Int => ...`.
    fn is_closure_ahead(&self) -> bool {
        let mut i = self.pos;
        if !matches!(self.tokens.get(i).map(|t| &t.kind), Some(TokenKind::LParen)) {
            return false;
        }
        let mut depth = 0usize;
        while let Some(tok) = self.tokens.get(i) {
            match tok.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 {
            return false;
        }
        // Directly `=>` after `)`
        if matches!(self.tokens.get(i).map(|t| &t.kind), Some(TokenKind::FatArrow)) {
            return true;
        }
        // Optional `-> ReturnType =>`
        if matches!(self.tokens.get(i).map(|t| &t.kind), Some(TokenKind::Arrow)) {
            i += 1;
            let mut angle = 0usize;
            while let Some(tok) = self.tokens.get(i) {
                match tok.kind {
                    TokenKind::Lt => angle += 1,
                    TokenKind::Gt => angle = angle.saturating_sub(1),
                    TokenKind::FatArrow if angle == 0 => return true,
                    TokenKind::LBrace | TokenKind::Semi | TokenKind::Eof => return false,
                    _ => {}
                }
                i += 1;
            }
        }
        false
    }

    fn parse_closure(&mut self) -> Option<Expr> {
        let start = self.expect(&TokenKind::LParen)?.span;
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) && !self.at_eof() {
            let (name, p_span) = self.expect_ident("closure parameter")?;
            let (ty, span) = if self.eat(&TokenKind::Colon) {
                let t = self.parse_type()?;
                let s = p_span.merge(t.span);
                (Some(t), s)
            } else {
                (None, p_span)
            };
            params.push(ClosureParam { name, ty, span });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        let return_type = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::FatArrow)?;
        let body = self.parse_expr()?;
        let span = start.merge(body.span);
        Some(Expr {
            kind: ExprKind::Closure {
                params,
                return_type,
                body: Box::new(body),
            },
            span,
        })
    }

    fn parse_if_expr(&mut self) -> Option<Expr> {
        let start = self.expect(&TokenKind::If)?.span;
        let cond = self.with_no_struct_lit(|p| p.parse_expr())?;
        let then_branch = self.parse_block()?;
        let mut end = then_branch.span;
        let else_branch = if self.eat(&TokenKind::Else) {
            if self.at(&TokenKind::If) {
                let elif = self.parse_if_expr()?;
                end = elif.span;
                Some(Box::new(elif))
            } else {
                let block = self.parse_block()?;
                end = block.span;
                let bspan = block.span;
                Some(Box::new(Expr {
                    kind: ExprKind::Block(block),
                    span: bspan,
                }))
            }
        } else {
            None
        };
        Some(Expr {
            kind: ExprKind::If {
                cond: Box::new(cond),
                then_branch,
                else_branch,
            },
            span: start.merge(end),
        })
    }

    fn parse_match_expr(&mut self) -> Option<Expr> {
        let start = self.expect(&TokenKind::Match)?.span;
        let scrutinee = self.with_no_struct_lit(|p| p.parse_expr())?;
        self.expect(&TokenKind::LBrace)?;
        let mut arms = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let pattern = self.parse_pattern()?;
            self.expect(&TokenKind::FatArrow)?;
            let body = self.parse_expr()?;
            let span = pattern.span.merge(body.span);
            arms.push(MatchArm {
                pattern,
                body,
                span,
            });
            self.eat(&TokenKind::Comma);
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(Expr {
            kind: ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span: start.merge(end),
        })
    }

    fn parse_pattern(&mut self) -> Option<Pattern> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Minus => {
                let start = self.bump().span;
                const I64_MIN_MAGNITUDE: u64 = (i64::MAX as u64) + 1;
                if let TokenKind::Int(v) = self.peek().kind {
                    let end = self.bump().span;
                    let val = if v == I64_MIN_MAGNITUDE {
                        i64::MIN
                    } else if let Ok(i) = i64::try_from(v) {
                        -i
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            format!("invalid integer pattern `-{v}`"),
                            start.merge(end),
                        ));
                        0
                    };
                    Some(Pattern {
                        kind: PatternKind::Int(val),
                        span: start.merge(end),
                    })
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "expected integer literal after `-` in pattern",
                        self.peek().span,
                    ));
                    None
                }
            }
            TokenKind::Int(v) => {
                self.bump();
                let val = match i64::try_from(v) {
                    Ok(i) => i,
                    Err(_) => {
                        self.diagnostics.push(Diagnostic::error(
                            format!("invalid integer literal `{v}`"),
                            tok.span,
                        ));
                        0
                    }
                };
                Some(Pattern {
                    kind: PatternKind::Int(val),
                    span: tok.span,
                })
            }
            TokenKind::True => {
                self.bump();
                Some(Pattern {
                    kind: PatternKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.bump();
                Some(Pattern {
                    kind: PatternKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::Str(s) | TokenKind::RawStr(s) => {
                self.bump();
                Some(Pattern {
                    kind: PatternKind::Str(s),
                    span: tok.span,
                })
            }
            TokenKind::None => {
                self.bump();
                Some(Pattern {
                    kind: PatternKind::None,
                    span: tok.span,
                })
            }
            TokenKind::Some => {
                self.bump();
                self.expect(&TokenKind::LParen)?;
                let (name, _) = self.expect_ident("binding name")?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Pattern {
                    kind: PatternKind::Some(name),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Ok => {
                self.bump();
                self.expect(&TokenKind::LParen)?;
                let (name, _) = self.expect_ident("binding name")?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Pattern {
                    kind: PatternKind::Ok(name),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Err => {
                self.bump();
                self.expect(&TokenKind::LParen)?;
                let (name, _) = self.expect_ident("binding name")?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Pattern {
                    kind: PatternKind::Err(name),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Ident(ref name) if name == "_" => {
                self.bump();
                Some(Pattern {
                    kind: PatternKind::Wildcard,
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                self.bump();
                if self.eat(&TokenKind::Dot) {
                    let (first, mut end) = self.expect_ident("variant or enum name")?;
                    let (enum_name, variant) = if self.eat(&TokenKind::Dot) {
                        let (v, v_end) = self.expect_ident("variant name")?;
                        end = v_end;
                        (format!("{name}.{first}"), v)
                    } else {
                        (name, first)
                    };
                    let mut bindings = Vec::new();
                    if self.eat(&TokenKind::LParen) {
                        while !self.at(&TokenKind::RParen) && !self.at_eof() {
                            let (b, _) = self.expect_ident("binding name")?;
                            bindings.push(b);
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                        end = self.expect(&TokenKind::RParen)?.span;
                    }
                    Some(Pattern {
                        kind: PatternKind::Enum {
                            enum_name,
                            variant,
                            bindings,
                        },
                        span: tok.span.merge(end),
                    })
                } else {
                    Some(Pattern {
                        kind: PatternKind::Ident(name),
                        span: tok.span,
                    })
                }
            }
            _ => {
                self.diagnostics.push(Diagnostic::error(
                    "expected a match pattern",
                    tok.span,
                ));
                None
            }
        }
    }

    fn parse_struct_lit_fields(&mut self) -> Option<(Vec<FieldInit>, Span)> {
        self.bump(); // '{'
        let mut fields = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let (name, name_span) = self.expect_ident("field name")?;
            let shorthand = self.at(&TokenKind::Comma) || self.at(&TokenKind::RBrace);
            let value = if shorthand {
                Expr {
                    kind: ExprKind::Ident(name.clone()),
                    span: name_span,
                }
            } else {
                self.expect(&TokenKind::Colon)?;
                self.parse_expr()?
            };
            fields.push(FieldInit {
                name,
                name_span,
                value,
                shorthand,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some((fields, end))
    }

    fn with_no_struct_lit<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let prev = self.no_struct_lit;
        self.no_struct_lit = true;
        let out = f(self);
        self.no_struct_lit = prev;
        out
    }

    fn with_struct_lit<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let prev = self.no_struct_lit;
        self.no_struct_lit = false;
        let out = f(self);
        self.no_struct_lit = prev;
        out
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.peek_kind() == kind
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Eof)
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &TokenKind) -> Option<Token> {
        if self.at(expected) {
            Some(self.bump())
        } else {
            let found = self.peek().clone();
            self.diagnostics.push(
                Diagnostic::error(
                    format!("expected {}, found {}", expected.description(), found.kind.description()),
                    found.span,
                )
                .with_label(format!("expected {} here", expected.description())),
            );
            None
        }
    }

    fn expect_ident(&mut self, what: &str) -> Option<(String, Span)> {
        let tok = self.peek().clone();
        if let TokenKind::Ident(name) = tok.kind {
            self.bump();
            Some((name, tok.span))
        } else {
            self.diagnostics.push(
                Diagnostic::error(
                    format!("expected {what}, found {}", tok.kind.description()),
                    tok.span,
                )
                .with_label(format!("expected {what}")),
            );
            None
        }
    }

    fn synchronize(&mut self) {
        self.bump();
        while !self.at_eof() {
            if self.peek().preceded_by_newline {
                return;
            }
            match self.peek_kind() {
                TokenKind::Fn
                | TokenKind::Struct
                | TokenKind::Enum
                | TokenKind::Let
                | TokenKind::Var
                | TokenKind::Return
                | TokenKind::While
                | TokenKind::For
                | TokenKind::RBrace => return,
                _ => {
                    self.bump();
                }
            }
        }
    }
}

// Defaults are constant data. Restrict them at parse time so the untyped REPL
// and the checked compiler have the same rules about captures and side effects.
fn is_field_default(expr: &Expr) -> bool {
    use ExprKind::*;
    match &expr.kind {
        Bool(_) | Int(_) | Float(_) | Str(_) | RawStr(_) | None => true,
        Unary { op: UnaryOp::Neg, expr } => matches!(expr.kind, Int(_) | Float(_)),
        Some(value) | Ok(value) | Err(value) => is_field_default(value),
        List(items) => items.iter().all(is_field_default),
        Map(entries) => entries.iter().all(|(k, v)| is_field_default(k) && is_field_default(v)),
        _ => false,
    }
}

fn trailing_bare_ident_in_stmt(stmt: &Stmt) -> Option<&str> {
    let expr = match &stmt.kind {
        StmtKind::Let { value, .. }
        | StmtKind::Assign { value, .. }
        | StmtKind::Return(Some(value))
        | StmtKind::Expr(value) => value,
        _ => return None,
    };
    trailing_bare_ident_in_expr(expr)
}

fn trailing_bare_ident_in_expr(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Ident(name) => Some(name.as_str()),
        ExprKind::Binary { right, .. } | ExprKind::Coalesce { right, .. } => {
            trailing_bare_ident_in_expr(right)
        }
        ExprKind::Unary { expr, .. } => trailing_bare_ident_in_expr(expr),
        _ => None,
    }
}
