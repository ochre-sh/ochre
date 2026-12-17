use crate::bytecode::{Chunk, CompiledFn, CompiledProgram, Op};
use crate::value::Value;
use ochre_diagnostics::Span;
use ochre_syntax::ast::*;
use std::collections::HashMap;
use std::sync::Arc;

fn is_explicit_void_type(return_type: &Option<TypeExpr>) -> bool {
    matches!(
        return_type,
        Some(TypeExpr {
            kind: TypeExprKind::Named(name),
            ..
        }) if name == "Void"
    )
}

fn is_void_return(return_type: &Option<TypeExpr>, expression_body: bool) -> bool {
    match return_type {
        Some(TypeExpr {
            kind: TypeExprKind::Named(name),
            ..
        }) => name == "Void",
        None => !expression_body,
        _ => false,
    }
}

enum LValueStep<'b> {
    Field(String, Span),
    Index(&'b Expr, Span),
}

struct LoopCtx {
    continue_jumps: Vec<usize>,
    break_jumps: Vec<usize>,
}

struct FnCompiler<'a> {
    chunk: Chunk,
    scopes: Vec<HashMap<String, usize>>,
    next_local: usize,
    is_script: bool,
    loops: Vec<LoopCtx>,
    extra_fns: &'a mut Vec<CompiledFn>,
    base_fn_count: usize,
    float_sum: &'a dyn Fn(Span) -> bool,
}

impl<'a> FnCompiler<'a> {
    fn new(is_script: bool, extra_fns: &'a mut Vec<CompiledFn>, base_fn_count: usize, float_sum: &'a dyn Fn(Span) -> bool) -> Self {
        Self {
            chunk: Chunk::default(),
            scopes: vec![HashMap::new()],
            next_local: 0,
            is_script,
            loops: Vec::new(),
            extra_fns,
            base_fn_count,
            float_sum,
        }
    }

    fn visible_locals(&self) -> Vec<(String, usize)> {
        let mut seen = HashMap::new();
        for scope in &self.scopes {
            for (name, &slot) in scope {
                seen.insert(name.clone(), slot);
            }
        }
        let mut pairs: Vec<(String, usize)> = seen.into_iter().collect();
        pairs.sort_by_key(|(_, slot)| *slot);
        pairs
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn alloc_local(&mut self, name: Option<String>) -> usize {
        let slot = self.next_local;
        self.next_local += 1;
        if let Some(n) = name {
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(n, slot);
            }
        }
        slot
    }

    fn resolve_local(&self, name: &str) -> Option<usize> {
        for scope in self.scopes.iter().rev() {
            if let Some(&slot) = scope.get(name) {
                return Some(slot);
            }
        }
        None
    }

    fn compile_block(&mut self, block: &Block, keep_value: bool) {
        self.push_scope();
        for stmt in &block.stmts {
            self.compile_stmt(stmt);
        }
        if let Some(tail) = &block.tail {
            self.compile_expr(tail);
            if !keep_value {
                self.chunk.emit(Op::Pop, tail.span);
            }
        } else if keep_value {
            self.chunk.emit(Op::Void, block.span);
        }
        self.pop_scope();
    }

    fn compile_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                self.compile_expr(value);
                if self.is_script && self.scopes.len() == 1 {
                    self.chunk.emit(Op::SetGlobal(name.clone()), stmt.span);
                } else {
                    let slot = self.alloc_local(Some(name.clone()));
                    self.chunk.emit(Op::SetLocal(slot), stmt.span);
                }
            }
            StmtKind::Assign { target, op, value } => match target {
                AssignTarget::Ident(name, span) => {
                    if *op != AssignOp::Assign {
                        self.emit_load_var(name, *span);
                        self.compile_expr(value);
                        self.emit_compound_op(*op, stmt.span);
                    } else {
                        self.compile_expr(value);
                    }
                    self.emit_store_var(name, *span);
                }
                AssignTarget::Field {
                    object,
                    field,
                    span,
                } => {
                    self.compile_nested_assign(
                        object,
                        LValueStep::Field(field.clone(), *span),
                        *op,
                        value,
                        stmt.span,
                    );
                }
                AssignTarget::Index {
                    object,
                    index,
                    span,
                } => {
                    self.compile_nested_assign(
                        object,
                        LValueStep::Index(index, *span),
                        *op,
                        value,
                        stmt.span,
                    );
                }
            },
            StmtKind::Return(expr) => {
                if let Some(e) = expr {
                    self.compile_expr(e);
                } else {
                    self.chunk.emit(Op::Void, stmt.span);
                }
                self.chunk.emit(Op::Return, stmt.span);
            }
            StmtKind::While { cond, body } => {
                let loop_start = self.chunk.code.len();
                self.loops.push(LoopCtx {
                    continue_jumps: Vec::new(),
                    break_jumps: Vec::new(),
                });
                self.compile_expr(cond);
                let exit_jump = self.chunk.emit(Op::JumpIfFalse(0), cond.span);
                self.compile_block(body, false);
                let continue_target = loop_start;
                self.chunk.emit(Op::Jump(loop_start), stmt.span);
                let loop_end = self.chunk.code.len();
                self.chunk.patch_jump(exit_jump, loop_end);

                if let Some(ctx) = self.loops.pop() {
                    for j in ctx.continue_jumps {
                        self.chunk.patch_jump(j, continue_target);
                    }
                    for j in ctx.break_jumps {
                        self.chunk.patch_jump(j, loop_end);
                    }
                }
            }
            StmtKind::For { index, var, iter, body } => {
                self.push_scope();
                self.compile_expr(iter);
                self.chunk.emit(Op::IterIntoList, iter.span);
                let list_slot = self.alloc_local(None);
                self.chunk.emit(Op::SetLocal(list_slot), iter.span);

                let zero = self.chunk.add_const(Value::Int(0));
                self.chunk.emit(Op::Const(zero), iter.span);
                let idx_slot = self.alloc_local(None);
                self.chunk.emit(Op::SetLocal(idx_slot), iter.span);

                let index_binding = index.as_ref().map(|name| self.alloc_local(Some(name.clone())));
                let var_slot = self.alloc_local(Some(var.clone()));

                let loop_start = self.chunk.code.len();
                self.loops.push(LoopCtx {
                    continue_jumps: Vec::new(),
                    break_jumps: Vec::new(),
                });

                self.chunk.emit(Op::GetLocal(idx_slot), stmt.span);
                self.chunk.emit(Op::GetLocal(list_slot), stmt.span);
                self.chunk.emit(Op::ListLen, stmt.span);
                self.chunk.emit(Op::Lt, stmt.span);
                let exit_jump = self.chunk.emit(Op::JumpIfFalse(0), stmt.span);

                if let Some(slot) = index_binding {
                    self.chunk.emit(Op::GetLocal(idx_slot), stmt.span);
                    self.chunk.emit(Op::SetLocal(slot), stmt.span);
                }
                self.chunk.emit(Op::GetLocal(list_slot), stmt.span);
                self.chunk.emit(Op::GetLocal(idx_slot), stmt.span);
                self.chunk.emit(Op::GetIndex, stmt.span);
                self.chunk.emit(Op::SetLocal(var_slot), stmt.span);

                self.compile_block(body, false);

                let continue_target = self.chunk.code.len();
                self.chunk.emit(Op::GetLocal(idx_slot), stmt.span);
                let one = self.chunk.add_const(Value::Int(1));
                self.chunk.emit(Op::Const(one), stmt.span);
                self.chunk.emit(Op::Add, stmt.span);
                self.chunk.emit(Op::SetLocal(idx_slot), stmt.span);
                self.chunk.emit(Op::Jump(loop_start), stmt.span);

                let loop_end = self.chunk.code.len();
                self.chunk.patch_jump(exit_jump, loop_end);

                if let Some(ctx) = self.loops.pop() {
                    for j in ctx.continue_jumps {
                        self.chunk.patch_jump(j, continue_target);
                    }
                    for j in ctx.break_jumps {
                        self.chunk.patch_jump(j, loop_end);
                    }
                }
                self.pop_scope();
            }
            StmtKind::Break => {
                if let Some(ctx) = self.loops.last_mut() {
                    let j = self.chunk.emit(Op::Jump(0), stmt.span);
                    ctx.break_jumps.push(j);
                }
            }
            StmtKind::Continue => {
                if let Some(ctx) = self.loops.last_mut() {
                    let j = self.chunk.emit(Op::Jump(0), stmt.span);
                    ctx.continue_jumps.push(j);
                }
            }
            StmtKind::Expr(e) => {
                self.compile_expr(e);
                self.chunk.emit(Op::Pop, stmt.span);
            }
        }
    }

    fn emit_load_var(&mut self, name: &str, span: Span) {
        if let Some(slot) = self.resolve_local(name) {
            self.chunk.emit(Op::GetLocal(slot), span);
        } else {
            self.chunk.emit(Op::GetGlobal(name.to_string()), span);
        }
    }

    fn emit_store_var(&mut self, name: &str, span: Span) {
        if let Some(slot) = self.resolve_local(name) {
            self.chunk.emit(Op::SetLocal(slot), span);
        } else {
            self.chunk.emit(Op::SetGlobal(name.to_string()), span);
        }
    }

    fn emit_compound_op(&mut self, op: AssignOp, span: Span) {
        match op {
            AssignOp::AddAssign => self.chunk.emit(Op::Add, span),
            AssignOp::SubAssign => self.chunk.emit(Op::Sub, span),
            AssignOp::MulAssign => self.chunk.emit(Op::Mul, span),
            AssignOp::DivAssign => self.chunk.emit(Op::Div, span),
            AssignOp::Assign => 0,
        };
    }

    /// Flatten and compile a nested field/index assignment (`a[i].b[j] = val` or `+= val`)
    /// so that every object and index expression is evaluated **exact once**, and Copy-on-Write
    /// updates are written back up the entire chain to the root binding.
    fn compile_nested_assign<'b>(
        &mut self,
        object: &'b Expr,
        last_step: LValueStep<'b>,
        op: AssignOp,
        value: &Expr,
        stmt_span: Span,
    ) {
        let mut steps = vec![last_step];
        let mut cur = object;
        loop {
            match &cur.kind {
                ExprKind::Field { object: inner, field } => {
                    steps.push(LValueStep::Field(field.clone(), cur.span));
                    cur = inner;
                }
                ExprKind::Index { object: inner, index } => {
                    steps.push(LValueStep::Index(index, cur.span));
                    cur = inner;
                }
                _ => break,
            }
        }
        steps.reverse();

        let root_ident = match &cur.kind {
            ExprKind::Ident(name) => Some((name.clone(), cur.span)),
            _ => None,
        };

        self.push_scope();
        let depth = steps.len();
        let mut container_slots = Vec::with_capacity(depth);
        let mut index_slots: Vec<Option<usize>> = vec![None; depth];

        // 1. Evaluate root once into container_slots[0].
        if let Some((ref name, span)) = root_ident {
            self.emit_load_var(name, span);
        } else {
            self.compile_expr(cur);
        }
        let root_slot = self.alloc_local(None);
        self.chunk.emit(Op::SetLocal(root_slot), cur.span);
        container_slots.push(root_slot);

        // 2. Walk down the chain, evaluating each index expression EXACTLY ONCE.
        for i in 0..depth {
            let is_last = i + 1 == depth;
            match &steps[i] {
                LValueStep::Field(field, span) => {
                    if !is_last {
                        self.chunk.emit(Op::GetLocal(container_slots[i]), *span);
                        self.chunk.emit(Op::GetField(field.clone()), *span);
                        let next_slot = self.alloc_local(None);
                        self.chunk.emit(Op::SetLocal(next_slot), *span);
                        container_slots.push(next_slot);
                    }
                }
                LValueStep::Index(idx_expr, span) => {
                    self.compile_expr(idx_expr);
                    let idx_slot = self.alloc_local(None);
                    self.chunk.emit(Op::SetLocal(idx_slot), idx_expr.span);
                    index_slots[i] = Some(idx_slot);
                    if !is_last {
                        self.chunk.emit(Op::GetLocal(container_slots[i]), *span);
                        self.chunk.emit(Op::GetLocal(idx_slot), idx_expr.span);
                        self.chunk.emit(Op::GetIndex, *span);
                        let next_slot = self.alloc_local(None);
                        self.chunk.emit(Op::SetLocal(next_slot), *span);
                        container_slots.push(next_slot);
                    }
                }
            }
        }

        // 3. Compute the new leaf value (reusing saved container & index for compound ops).
        let last = depth - 1;
        if op != AssignOp::Assign {
            self.chunk.emit(Op::GetLocal(container_slots[last]), stmt_span);
            match &steps[last] {
                LValueStep::Field(field, span) => {
                    self.chunk.emit(Op::GetField(field.clone()), *span);
                }
                LValueStep::Index(_, span) => {
                    let idx_slot = index_slots[last].unwrap();
                    self.chunk.emit(Op::GetLocal(idx_slot), *span);
                    self.chunk.emit(Op::GetIndex, *span);
                }
            }
            self.compile_expr(value);
            self.emit_compound_op(op, stmt_span);
        } else {
            self.compile_expr(value);
        }
        let val_slot = self.alloc_local(None);
        self.chunk.emit(Op::SetLocal(val_slot), stmt_span);

        // 4. Walk back up the chain emitting CoW SetField / SetIndex without re-evaluating anything.
        for i in (0..depth).rev() {
            self.chunk.emit(Op::GetLocal(container_slots[i]), stmt_span);
            match &steps[i] {
                LValueStep::Field(field, span) => {
                    self.chunk.emit(Op::GetLocal(val_slot), *span);
                    self.chunk.emit(Op::SetField(field.clone()), *span);
                }
                LValueStep::Index(_, span) => {
                    let idx_slot = index_slots[i].unwrap();
                    self.chunk.emit(Op::GetLocal(idx_slot), *span);
                    self.chunk.emit(Op::GetLocal(val_slot), *span);
                    self.chunk.emit(Op::SetIndex, *span);
                }
            }
            self.chunk.emit(Op::SetLocal(val_slot), stmt_span);
        }

        // 5. Store updated root back into the root variable.
        if let Some((name, span)) = root_ident {
            self.chunk.emit(Op::GetLocal(val_slot), span);
            self.emit_store_var(&name, span);
        }
        self.pop_scope();
    }

    fn compile_expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Int(v) => {
                let c = self.chunk.add_const(Value::Int(*v));
                self.chunk.emit(Op::Const(c), expr.span);
            }
            ExprKind::Float(v) => {
                let c = self.chunk.add_const(Value::Float(*v));
                self.chunk.emit(Op::Const(c), expr.span);
            }
            ExprKind::Bool(b) => {
                let c = self.chunk.add_const(Value::Bool(*b));
                self.chunk.emit(Op::Const(c), expr.span);
            }
            ExprKind::Str(s) | ExprKind::RawStr(s) => {
                let c = self.chunk.add_const(Value::Str(Arc::new(s.clone())));
                self.chunk.emit(Op::Const(c), expr.span);
            }
            ExprKind::InterpolatedStr(parts) => {
                for p in parts {
                    match p {
                        InterpPart::Literal(s) => {
                            let c = self.chunk.add_const(Value::Str(Arc::new(s.clone())));
                            self.chunk.emit(Op::Const(c), expr.span);
                        }
                        InterpPart::Expr(e) => {
                            self.compile_expr(e);
                        }
                    }
                }
                self.chunk.emit(Op::Concat(parts.len()), expr.span);
            }
            ExprKind::Ident(name) => {
                self.emit_load_var(name, expr.span);
            }
            ExprKind::List(elems) => {
                for e in elems {
                    self.compile_expr(e);
                }
                self.chunk.emit(Op::MakeList(elems.len()), expr.span);
            }
            ExprKind::Map(entries) => {
                for (k, v) in entries {
                    self.compile_expr(k);
                    self.compile_expr(v);
                }
                self.chunk.emit(Op::MakeMap(entries.len()), expr.span);
            }
            ExprKind::Unary { op, expr: inner } => {
                self.compile_expr(inner);
                match op {
                    UnaryOp::Neg => self.chunk.emit(Op::Neg, expr.span),
                    UnaryOp::Not => self.chunk.emit(Op::Not, expr.span),
                };
            }
            ExprKind::Binary { op, left, right } => match op {
                BinaryOp::And => {
                    self.compile_expr(left);
                    self.chunk.emit(Op::Dup, expr.span);
                    let short = self.chunk.emit(Op::JumpIfFalse(0), expr.span);
                    self.chunk.emit(Op::Pop, expr.span);
                    self.compile_expr(right);
                    let end = self.chunk.code.len();
                    self.chunk.patch_jump(short, end);
                }
                BinaryOp::Or => {
                    self.compile_expr(left);
                    self.chunk.emit(Op::Dup, expr.span);
                    let eval_rhs = self.chunk.emit(Op::JumpIfFalse(0), expr.span);
                    let done = self.chunk.emit(Op::Jump(0), expr.span);
                    let rhs_start = self.chunk.code.len();
                    self.chunk.patch_jump(eval_rhs, rhs_start);
                    self.chunk.emit(Op::Pop, expr.span);
                    self.compile_expr(right);
                    let end = self.chunk.code.len();
                    self.chunk.patch_jump(done, end);
                }
                _ => {
                    self.compile_expr(left);
                    self.compile_expr(right);
                    let code = match op {
                        BinaryOp::Add => Op::Add,
                        BinaryOp::Sub => Op::Sub,
                        BinaryOp::Mul => Op::Mul,
                        BinaryOp::Div => Op::Div,
                        BinaryOp::Mod => Op::Mod,
                        BinaryOp::Eq => Op::Eq,
                        BinaryOp::Neq => Op::Neq,
                        BinaryOp::Lt => Op::Lt,
                        BinaryOp::LtEq => Op::LtEq,
                        BinaryOp::Gt => Op::Gt,
                        BinaryOp::GtEq => Op::GtEq,
                        BinaryOp::And | BinaryOp::Or => unreachable!(),
                    };
                    self.chunk.emit(code, expr.span);
                }
            },
            ExprKind::Call { callee, args } => {
                if let ExprKind::Field { object, field } = &callee.kind {
                    self.compile_expr(object);
                    for a in args {
                        self.compile_expr(a);
                    }
                    let method = if field == "sum" && (self.float_sum)(expr.span) {
                        "sum#float".to_owned()
                    } else {
                        field.clone()
                    };
                    self.chunk.emit(Op::CallMethod(method, args.len()), expr.span);
                    return;
                }
                self.compile_expr(callee);
                if let (ExprKind::Ident(name), [arg]) = (&callee.kind, args.as_slice()) {
                    if let ("assert", ExprKind::Binary { op: BinaryOp::Eq, left, right }) =
                        (name.as_str(), &arg.kind)
                    {
                        self.compile_expr(left);
                        self.compile_expr(right);
                        self.chunk.emit(Op::AssertEq, expr.span);
                        self.chunk.emit(Op::Call(1), expr.span);
                        return;
                    }
                }
                for a in args {
                    self.compile_expr(a);
                }
                self.chunk.emit(Op::Call(args.len()), expr.span);
            }
            ExprKind::Field { object, field } => {
                self.compile_expr(object);
                self.chunk.emit(Op::GetField(field.clone()), expr.span);
            }
            ExprKind::Index { object, index } => {
                self.compile_expr(object);
                self.compile_expr(index);
                self.chunk.emit(Op::GetIndex, expr.span);
            }
            ExprKind::StructLit { name, fields } => {
                let mut field_names = Vec::with_capacity(fields.len());
                for field in fields {
                    field_names.push(field.name.clone());
                    self.compile_expr(&field.value);
                }
                self.chunk
                    .emit(Op::MakeStruct(name.clone(), field_names), expr.span);
            }
            ExprKind::EnumLit {
                enum_name,
                variant,
                args,
            } => {
                for a in args {
                    self.compile_expr(a);
                }
                self.chunk.emit(
                    Op::MakeEnum(enum_name.clone(), variant.clone(), args.len()),
                    expr.span,
                );
            }
            ExprKind::Some(inner) => {
                self.compile_expr(inner);
                self.chunk.emit(Op::MakeSome, expr.span);
            }
            ExprKind::None => {
                self.chunk.emit(Op::MakeNone, expr.span);
            }
            ExprKind::Ok(inner) => {
                self.compile_expr(inner);
                self.chunk.emit(Op::MakeOk, expr.span);
            }
            ExprKind::Err(inner) => {
                self.compile_expr(inner);
                self.chunk.emit(Op::MakeErr, expr.span);
            }
            ExprKind::Try(inner) => {
                self.compile_expr(inner);
                self.chunk.emit(Op::TryUnwrap, expr.span);
            }
            ExprKind::Coalesce { left, right } => {
                self.compile_expr(left);
                let jump = self.chunk.emit(Op::CoalesceJump(0), expr.span);
                self.compile_expr(right);
                let end = self.chunk.code.len();
                self.chunk.patch_jump(jump, end);
            }
            ExprKind::Range { start, end } => {
                self.compile_expr(start);
                self.compile_expr(end);
                self.chunk.emit(Op::MakeRange, expr.span);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.compile_expr(cond);
                let else_jump = self.chunk.emit(Op::JumpIfFalse(0), cond.span);
                self.compile_block(then_branch, true);
                let end_jump = self.chunk.emit(Op::Jump(0), expr.span);
                let else_start = self.chunk.code.len();
                self.chunk.patch_jump(else_jump, else_start);
                if let Some(eb) = else_branch {
                    self.compile_expr(eb);
                } else {
                    self.chunk.emit(Op::Void, expr.span);
                }
                let end = self.chunk.code.len();
                self.chunk.patch_jump(end_jump, end);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.push_scope();
                self.compile_expr(scrutinee);
                let scr_slot = self.alloc_local(None);
                self.chunk.emit(Op::SetLocal(scr_slot), scrutinee.span);

                let mut end_jumps = Vec::new();
                for arm in arms {
                    self.push_scope();
                    let fail_jump = match &arm.pattern.kind {
                        PatternKind::Wildcard => None,
                        PatternKind::Ident(name) => {
                            let slot = self.alloc_local(Some(name.clone()));
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            self.chunk.emit(Op::SetLocal(slot), arm.pattern.span);
                            None
                        }
                        PatternKind::Int(v) => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            let c = self.chunk.add_const(Value::Int(*v));
                            self.chunk.emit(Op::Const(c), arm.pattern.span);
                            self.chunk.emit(Op::Eq, arm.pattern.span);
                            Some(self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span))
                        }
                        PatternKind::Bool(b) => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            let c = self.chunk.add_const(Value::Bool(*b));
                            self.chunk.emit(Op::Const(c), arm.pattern.span);
                            self.chunk.emit(Op::Eq, arm.pattern.span);
                            Some(self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span))
                        }
                        PatternKind::Str(s) => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            let c = self.chunk.add_const(Value::Str(Arc::new(s.clone())));
                            self.chunk.emit(Op::Const(c), arm.pattern.span);
                            self.chunk.emit(Op::Eq, arm.pattern.span);
                            Some(self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span))
                        }
                        PatternKind::None => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            self.chunk.emit(Op::MatchNone, arm.pattern.span);
                            Some(self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span))
                        }
                        PatternKind::Some(binding) => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            self.chunk.emit(Op::MatchSome, arm.pattern.span);
                            let j = self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span);
                            let slot = self.alloc_local(Some(binding.clone()));
                            self.chunk.emit(Op::SetLocal(slot), arm.pattern.span);
                            Some(j)
                        }
                        PatternKind::Ok(binding) => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            self.chunk.emit(Op::MatchOk, arm.pattern.span);
                            let j = self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span);
                            let slot = self.alloc_local(Some(binding.clone()));
                            self.chunk.emit(Op::SetLocal(slot), arm.pattern.span);
                            Some(j)
                        }
                        PatternKind::Err(binding) => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            self.chunk.emit(Op::MatchErr, arm.pattern.span);
                            let j = self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span);
                            let slot = self.alloc_local(Some(binding.clone()));
                            self.chunk.emit(Op::SetLocal(slot), arm.pattern.span);
                            Some(j)
                        }
                        PatternKind::Enum {
                            enum_name,
                            variant,
                            bindings,
                        } => {
                            self.chunk.emit(Op::GetLocal(scr_slot), arm.pattern.span);
                            self.chunk.emit(
                                Op::MatchEnum(
                                    enum_name.clone(),
                                    variant.clone(),
                                    bindings.len(),
                                ),
                                arm.pattern.span,
                            );
                            let j = self.chunk.emit(Op::JumpIfFalse(0), arm.pattern.span);
                            let mut slots = Vec::with_capacity(bindings.len());
                            for b in bindings {
                                slots.push(self.alloc_local(Some(b.clone())));
                            }
                            for slot in slots.into_iter().rev() {
                                self.chunk.emit(Op::SetLocal(slot), arm.pattern.span);
                            }
                            Some(j)
                        }
                    };

                    self.compile_expr(&arm.body);
                    end_jumps.push(self.chunk.emit(Op::Jump(0), arm.span));
                    if let Some(fj) = fail_jump {
                        let next_arm = self.chunk.code.len();
                        self.chunk.patch_jump(fj, next_arm);
                    }
                    self.pop_scope();
                }

                // Fallback if no arm matched at runtime
                self.chunk.emit(Op::Void, expr.span);
                let match_end = self.chunk.code.len();
                for ej in end_jumps {
                    self.chunk.patch_jump(ej, match_end);
                }
                self.pop_scope();
            }
            ExprKind::Spawn(block) => {
                let captured = self.visible_locals();
                let mut child = FnCompiler::new(false, self.extra_fns, self.base_fn_count, self.float_sum);
                for (name, _) in &captured {
                    child.alloc_local(Some(name.clone()));
                }
                child.compile_block(block, true);
                child.chunk.emit(Op::Return, block.span);
                let child_locals = child.next_local;
                let child_chunk = child.chunk;

                let task_fn_idx = self.base_fn_count + self.extra_fns.len();
                self.extra_fns.push(CompiledFn {
                    name: format!("<spawn#{task_fn_idx}>"),
                    arity: captured.len(),
                    num_locals: child_locals,
                    chunk: child_chunk,
                });

                for (_, outer_slot) in &captured {
                    self.chunk.emit(Op::GetLocal(*outer_slot), expr.span);
                }
                self.chunk
                    .emit(Op::Spawn(task_fn_idx, captured.len()), expr.span);
            }
            ExprKind::Closure {
                params,
                return_type,
                body,
            } => {
                let captured = self.visible_locals();
                let mut child = FnCompiler::new(false, self.extra_fns, self.base_fn_count, self.float_sum);
                for (name, _) in &captured {
                    child.alloc_local(Some(name.clone()));
                }
                for p in params {
                    child.alloc_local(Some(p.name.clone()));
                }
                if is_explicit_void_type(return_type) {
                    if let ExprKind::Block(b) = &body.kind {
                        child.compile_block(b, false);
                    } else {
                        child.compile_expr(body);
                        child.chunk.emit(Op::Pop, body.span);
                    }
                    child.chunk.emit(Op::Void, body.span);
                } else {
                    child.compile_expr(body);
                }
                child.chunk.emit(Op::Return, body.span);
                let child_locals = child.next_local;
                let child_chunk = child.chunk;

                let closure_fn_idx = self.base_fn_count + self.extra_fns.len();
                self.extra_fns.push(CompiledFn {
                    name: format!("<closure#{closure_fn_idx}>"),
                    arity: captured.len() + params.len(),
                    num_locals: child_locals,
                    chunk: child_chunk,
                });

                for (_, outer_slot) in &captured {
                    self.chunk.emit(Op::GetLocal(*outer_slot), expr.span);
                }
                self.chunk
                    .emit(Op::MakeClosure(closure_fn_idx, captured.len()), expr.span);
            }
            ExprKind::Block(block) => {
                self.compile_block(block, true);
            }
        }
    }
}

pub fn compile(program: &Program) -> CompiledProgram {
    compile_with_options(program, true, false, None)
}

pub fn compile_for_test(program: &Program) -> CompiledProgram {
    compile_with_options(program, false, false, None)
}

pub fn compile_for_repl(program: &Program) -> CompiledProgram {
    compile_with_options(program, false, true, None)
}

/// Reuse the analysis of this program for type-directed bytecode generation.
pub fn compile_checked(program: &Program, checker: &ochre_types::TypeChecker) -> CompiledProgram {
    compile_with_options(program, true, false, Some(checker))
}

pub fn compile_checked_tests(program: &Program, checker: &ochre_types::TypeChecker) -> CompiledProgram {
    compile_with_options(program, false, false, Some(checker))
}

fn compile_with_options(
    program: &Program,
    auto_run_main: bool,
    repl_mode: bool,
    checked: Option<&ochre_types::TypeChecker>,
) -> CompiledProgram {
    // An empty list has no runtime element tag. Recover the typed zero only
    // for programs using sum, sharing the answer across all nested functions.
    let sums = std::cell::OnceCell::new();
    let float_sum = |span: Span| {
        let checker = checked.unwrap_or_else(|| sums.get_or_init(|| {
            let mut checker = ochre_types::TypeChecker::new();
            checker.check_program(program);
            checker
        }));
        checker.is_float_sum(span)
    };
    let mut functions = Vec::new();
    let mut fn_indices = HashMap::new();

    // Pre-register function & impl method indices
    for item in &program.items {
        match item {
            Item::Fn(f) => {
                let idx = functions.len();
                fn_indices.insert(f.name.clone(), idx);
                functions.push(CompiledFn {
                    name: f.name.clone(),
                    arity: f.params.len(),
                    num_locals: 0,
                    chunk: Chunk::default(),
                });
            }
            Item::Impl(imp) => {
                for m in &imp.methods {
                    let mangled = format!("{}::{}", imp.target, m.name);
                    let idx = functions.len();
                    fn_indices.insert(mangled.clone(), idx);
                    functions.push(CompiledFn {
                        name: mangled,
                        arity: m.params.len(),
                        num_locals: 0,
                        chunk: Chunk::default(),
                    });
                }
            }
            _ => {}
        }
    }

    let base_fn_count = functions.len();
    let mut extra_fns: Vec<CompiledFn> = Vec::new();

    // Compile function & impl method bodies
    for item in &program.items {
        match item {
            Item::Fn(f) => {
                let mut fc = FnCompiler::new(false, &mut extra_fns, base_fn_count, &float_sum);
                for p in &f.params {
                    fc.alloc_local(Some(p.name.clone()));
                }
                if is_void_return(&f.return_type, f.expression_body) {
                    fc.compile_block(&f.body, false);
                    fc.chunk.emit(Op::Void, f.span);
                } else {
                    fc.compile_block(&f.body, true);
                }
                fc.chunk.emit(Op::Return, f.span);
                let idx = fn_indices[&f.name];
                functions[idx].num_locals = fc.next_local;
                functions[idx].chunk = fc.chunk;
            }
            Item::Impl(imp) => {
                for m in &imp.methods {
                    let mut fc = FnCompiler::new(false, &mut extra_fns, base_fn_count, &float_sum);
                    for p in &m.params {
                        fc.alloc_local(Some(p.name.clone()));
                    }
                    if is_void_return(&m.return_type, m.expression_body) {
                        fc.compile_block(&m.body, false);
                        fc.chunk.emit(Op::Void, m.span);
                    } else {
                        fc.compile_block(&m.body, true);
                    }
                    fc.chunk.emit(Op::Return, m.span);
                    let mangled = format!("{}::{}", imp.target, m.name);
                    let idx = fn_indices[&mangled];
                    functions[idx].num_locals = fc.next_local;
                    functions[idx].chunk = fc.chunk;
                }
            }
            _ => {}
        }
    }

    let top_stmts: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();

    let mut script_compiler = FnCompiler::new(true, &mut extra_fns, base_fn_count, &float_sum);

    // Register literal templates before user code, including forward references.
    for item in &program.items {
        let Item::Struct(def) = item else { continue };
        let mut names = Vec::new();
        for field in &def.fields {
            if let Some(value) = &field.default {
                script_compiler.compile_expr(value);
                names.push(field.name.clone());
            }
        }
        if !names.is_empty() || repl_mode {
            script_compiler.chunk.emit(Op::DefineDefaults(def.name.clone(), names), def.span);
        }
    }

    // Top-level statements always execute in source order.
    // In REPL mode only, keep the last expression's value for interactive display.
    let mut has_tail = false;
    for (i, stmt) in top_stmts.iter().enumerate() {
        let is_last = i + 1 == top_stmts.len();
        if repl_mode && is_last {
            if let StmtKind::Expr(e) = &stmt.kind {
                script_compiler.compile_expr(e);
                has_tail = true;
                continue;
            }
        }
        script_compiler.compile_stmt(stmt);
    }

    // In normal program execution, invoke `main()` after top-level statements if defined.
    if auto_run_main && fn_indices.contains_key("main") {
        script_compiler
            .chunk
            .emit(Op::GetGlobal("main".into()), Span::default());
        script_compiler.chunk.emit(Op::Call(0), Span::default());
        has_tail = true;
    }

    if !has_tail {
        script_compiler.chunk.emit(Op::Void, Span::default());
    }
    script_compiler.chunk.emit(Op::Return, Span::default());

    let script = script_compiler.chunk;
    let script_locals = script_compiler.next_local;
    functions.extend(extra_fns);

    CompiledProgram {
        functions,
        fn_indices,
        script,
        script_locals,
    }
}
