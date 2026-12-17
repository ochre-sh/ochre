use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    types, AbiParam, Block as ClifBlock, InstBuilder, Signature, TrapCode, Type as ClifType,
    UserFuncName, Value as ClifValue,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use ochre_diagnostics::{Diagnostic, Span};
use ochre_syntax::ast::*;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use target_lexicon::Triple;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeTy {
    Int,
    Float,
    Bool,
    Str,
    Void,
}

impl NativeTy {
    fn to_clif(self, ptr_ty: ClifType) -> Option<ClifType> {
        match self {
            NativeTy::Int => Some(types::I64),
            NativeTy::Float => Some(types::F64),
            NativeTy::Bool => Some(types::I8),
            NativeTy::Str => Some(ptr_ty),
            NativeTy::Void => None,
        }
    }
}

struct FnSigInfo {
    func_id: FuncId,
    params: Vec<NativeTy>,
    ret: NativeTy,
}

struct RuntimeFns {
    print_int: FuncId,
    println_int: FuncId,
    print_float: FuncId,
    println_float: FuncId,
    print_bool: FuncId,
    println_bool: FuncId,
    print_str: FuncId,
    println_str: FuncId,
    eprintln_int: FuncId,
    eprintln_float: FuncId,
    eprintln_bool: FuncId,
    eprintln_str: FuncId,
    eprintln_empty: FuncId,
    is_finite: FuncId,
    exit_fn: FuncId,
    fmod: FuncId,
    panic_div_zero: FuncId,
    panic_mod_zero: FuncId,
    panic_div_overflow: FuncId,
    panic_mod_overflow: FuncId,
}

struct LoopBlocks {
    continue_block: ClifBlock,
    break_block: ClifBlock,
    had_break: bool,
}

struct FnLowerer<'a, 'b> {
    builder: FunctionBuilder<'a>,
    module: &'b mut ObjectModule,
    ptr_ty: ClifType,
    funcs: &'b HashMap<String, FnSigInfo>,
    top_level_globals: &'b HashSet<String>,
    rt: &'b RuntimeFns,
    str_counter: &'b mut usize,
    next_var: usize,
    scopes: Vec<HashMap<String, (Variable, NativeTy)>>,
    loops: Vec<LoopBlocks>,
    terminated: bool,
}

impl<'a, 'b> FnLowerer<'a, 'b> {
    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define_var(&mut self, name: String, var: Variable, ty: NativeTy) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, (var, ty));
        }
    }

    fn lookup_var(&self, name: &str) -> Option<(Variable, NativeTy)> {
        for scope in self.scopes.iter().rev() {
            if let Some(&entry) = scope.get(name) {
                return Some(entry);
            }
        }
        None
    }

    fn alloc_var(&mut self, ty: ClifType) -> Variable {
        let v = Variable::from_u32(self.next_var as u32);
        self.next_var += 1;
        self.builder.declare_var(v, ty);
        v
    }

    fn lower_checked_int_div_or_mod(
        &mut self,
        l: ClifValue,
        r: ClifValue,
        is_mod: bool,
    ) -> ClifValue {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let is_zero = self.builder.ins().icmp(IntCC::Equal, r, zero);
        let zero_blk = self.builder.create_block();
        let check_ovf_blk = self.builder.create_block();
        let ovf_blk = self.builder.create_block();
        let ok_blk = self.builder.create_block();

        self.builder
            .ins()
            .brif(is_zero, zero_blk, &[], check_ovf_blk, &[]);

        // Division / remainder by zero trap
        self.builder.switch_to_block(zero_blk);
        self.builder.seal_block(zero_blk);
        let zero_fn = if is_mod {
            self.rt.panic_mod_zero
        } else {
            self.rt.panic_div_zero
        };
        let zref = self.module.declare_func_in_func(zero_fn, self.builder.func);
        self.builder.ins().call(zref, &[]);
        self.builder.ins().trap(TrapCode::unwrap_user(1));

        // Signed overflow check: i64::MIN / -1 or i64::MIN % -1
        self.builder.switch_to_block(check_ovf_blk);
        self.builder.seal_block(check_ovf_blk);
        let min_val = self.builder.ins().iconst(types::I64, i64::MIN);
        let neg_one = self.builder.ins().iconst(types::I64, -1);
        let is_min = self.builder.ins().icmp(IntCC::Equal, l, min_val);
        let is_neg1 = self.builder.ins().icmp(IntCC::Equal, r, neg_one);
        let is_ovf = self.builder.ins().band(is_min, is_neg1);
        self.builder
            .ins()
            .brif(is_ovf, ovf_blk, &[], ok_blk, &[]);

        self.builder.switch_to_block(ovf_blk);
        self.builder.seal_block(ovf_blk);
        let ovf_fn = if is_mod {
            self.rt.panic_mod_overflow
        } else {
            self.rt.panic_div_overflow
        };
        let oref = self.module.declare_func_in_func(ovf_fn, self.builder.func);
        self.builder.ins().call(oref, &[]);
        self.builder.ins().trap(TrapCode::unwrap_user(2));

        self.builder.switch_to_block(ok_blk);
        self.builder.seal_block(ok_blk);
        if is_mod {
            self.builder.ins().srem(l, r)
        } else {
            self.builder.ins().sdiv(l, r)
        }
    }

    fn lower_block(&mut self, block: &Block) -> Result<(Option<ClifValue>, NativeTy), Diagnostic> {
        self.push_scope();
        let res = (|| {
            for stmt in &block.stmts {
                if self.terminated {
                    break;
                }
                self.lower_stmt(stmt)?;
            }
            if self.terminated {
                return Ok((None, NativeTy::Void));
            }
            if let Some(tail) = &block.tail {
                self.lower_expr(tail)
            } else {
                Ok((None, NativeTy::Void))
            }
        })();
        self.pop_scope();
        res
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), Diagnostic> {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                let (val, ty) = self.lower_expr(value)?;
                if self.terminated {
                    return Ok(());
                }
                if let (Some(v), Some(cty)) = (val, ty.to_clif(self.ptr_ty)) {
                    let var = self.alloc_var(cty);
                    self.builder.def_var(var, v);
                    self.define_var(name.clone(), var, ty);
                }
                Ok(())
            }
            StmtKind::Assign { target, op, value } => {
                let AssignTarget::Ident(name, span) = target else {
                    return Err(Diagnostic::error(
                        "native `ochre build` currently supports assigning to local variables only",
                        stmt.span,
                    )
                    .with_help("run this program with `ochre <file.och>` (VM mode)"));
                };
                let (var, ty) = self
                    .lookup_var(name)
                    .ok_or_else(|| Diagnostic::error(format!("undefined variable `{name}`"), *span))?;
                let (rhs_opt, _) = self.lower_expr(value)?;
                if self.terminated {
                    return Ok(());
                }
                let rhs = rhs_opt.ok_or_else(|| {
                    Diagnostic::error("assignment value produced Void", value.span)
                })?;
                let new_val = if *op == AssignOp::Assign {
                    rhs
                } else {
                    let cur = self.builder.use_var(var);
                    match (ty, op) {
                        (NativeTy::Int, AssignOp::AddAssign) => self.builder.ins().iadd(cur, rhs),
                        (NativeTy::Int, AssignOp::SubAssign) => self.builder.ins().isub(cur, rhs),
                        (NativeTy::Int, AssignOp::MulAssign) => self.builder.ins().imul(cur, rhs),
                        (NativeTy::Int, AssignOp::DivAssign) => {
                            self.lower_checked_int_div_or_mod(cur, rhs, false)
                        }
                        (NativeTy::Float, AssignOp::AddAssign) => self.builder.ins().fadd(cur, rhs),
                        (NativeTy::Float, AssignOp::SubAssign) => self.builder.ins().fsub(cur, rhs),
                        (NativeTy::Float, AssignOp::MulAssign) => self.builder.ins().fmul(cur, rhs),
                        (NativeTy::Float, AssignOp::DivAssign) => self.builder.ins().fdiv(cur, rhs),
                        _ => {
                            return Err(Diagnostic::error(
                                "unsupported compound assignment in native build",
                                stmt.span,
                            ))
                        }
                    }
                };
                self.builder.def_var(var, new_val);
                Ok(())
            }
            StmtKind::Return(expr) => {
                if let Some(e) = expr {
                    let (val, _) = self.lower_expr(e)?;
                    if self.terminated {
                        return Ok(());
                    }
                    if let Some(v) = val {
                        self.builder.ins().return_(&[v]);
                    } else {
                        self.builder.ins().return_(&[]);
                    }
                } else {
                    self.builder.ins().return_(&[]);
                }
                self.terminated = true;
                Ok(())
            }
            StmtKind::While { cond, body } => {
                let header = self.builder.create_block();
                let body_block = self.builder.create_block();
                let exit_block = self.builder.create_block();
                let is_literal_true = matches!(cond.kind, ExprKind::Bool(true));

                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(header);

                if is_literal_true {
                    self.builder.ins().jump(body_block, &[]);
                } else {
                    let (cval, _) = self.lower_expr(cond)?;
                    if self.terminated {
                        self.builder.seal_block(header);
                        self.builder.seal_block(body_block);
                        self.builder.seal_block(exit_block);
                        return Ok(());
                    }
                    let cv = cval.ok_or_else(|| {
                        Diagnostic::error("`while` condition produced Void", cond.span)
                    })?;
                    self.builder
                        .ins()
                        .brif(cv, body_block, &[], exit_block, &[]);
                }

                self.builder.switch_to_block(body_block);
                self.builder.seal_block(body_block);
                self.loops.push(LoopBlocks {
                    continue_block: header,
                    break_block: exit_block,
                    had_break: false,
                });
                self.terminated = false;
                let body_res = self.lower_block(body);
                let loop_info = self.loops.pop().unwrap();
                body_res?;
                if !self.terminated {
                    self.builder.ins().jump(header, &[]);
                }

                self.builder.seal_block(header);
                if !is_literal_true || loop_info.had_break {
                    self.builder.switch_to_block(exit_block);
                    self.builder.seal_block(exit_block);
                    self.terminated = false;
                } else {
                    self.builder.seal_block(exit_block);
                    self.terminated = true;
                }
                Ok(())
            }
            StmtKind::For { index, var, iter, body } => {
                let ExprKind::Range { start, end } = &iter.kind else {
                    return Err(Diagnostic::error(
                        "native `ochre build` currently supports `for x in start..end` ranges only",
                        iter.span,
                    )
                    .with_help("run this program with `ochre <file.och>` (VM mode)"));
                };
                let (s_val, _) = self.lower_expr(start)?;
                if self.terminated {
                    return Ok(());
                }
                let (e_val, _) = self.lower_expr(end)?;
                if self.terminated {
                    return Ok(());
                }
                let sv = s_val.ok_or_else(|| Diagnostic::error("invalid range start", start.span))?;
                let ev = e_val.ok_or_else(|| Diagnostic::error("invalid range end", end.span))?;

                let idx_var = self.alloc_var(types::I64);
                self.builder.def_var(idx_var, sv);
                let end_var = self.alloc_var(types::I64);
                self.builder.def_var(end_var, ev);
                self.push_scope();
                self.define_var(var.clone(), idx_var, NativeTy::Int);

                let header = self.builder.create_block();
                let body_block = self.builder.create_block();
                let step_block = self.builder.create_block();
                let exit_block = self.builder.create_block();

                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(header);
                let cur = self.builder.use_var(idx_var);
                let lim = self.builder.use_var(end_var);
                let cond = self.builder.ins().icmp(IntCC::SignedLessThan, cur, lim);
                self.builder
                    .ins()
                    .brif(cond, body_block, &[], exit_block, &[]);

                self.builder.switch_to_block(body_block);
                self.builder.seal_block(body_block);
                if let Some(index) = index {
                    // A range's position is independent of its lower bound.
                    let position = self.builder.ins().isub(cur, sv);
                    let slot = self.alloc_var(types::I64);
                    self.builder.def_var(slot, position);
                    self.define_var(index.clone(), slot, NativeTy::Int);
                }
                self.loops.push(LoopBlocks {
                    continue_block: step_block,
                    break_block: exit_block,
                    had_break: false,
                });
                self.terminated = false;
                let body_res = self.lower_block(body);
                self.loops.pop();
                self.pop_scope();
                body_res?;
                if !self.terminated {
                    self.builder.ins().jump(step_block, &[]);
                }

                self.builder.switch_to_block(step_block);
                self.builder.seal_block(step_block);
                let cur2 = self.builder.use_var(idx_var);
                let one = self.builder.ins().iconst(types::I64, 1);
                let next = self.builder.ins().iadd(cur2, one);
                self.builder.def_var(idx_var, next);
                self.builder.ins().jump(header, &[]);

                self.builder.seal_block(header);
                self.builder.switch_to_block(exit_block);
                self.builder.seal_block(exit_block);
                self.terminated = false;
                Ok(())
            }
            StmtKind::Break => {
                let loop_info = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| Diagnostic::error("`break` outside loop", stmt.span))?;
                loop_info.had_break = true;
                let target = loop_info.break_block;
                self.builder.ins().jump(target, &[]);
                self.terminated = true;
                Ok(())
            }
            StmtKind::Continue => {
                let target = self
                    .loops
                    .last()
                    .ok_or_else(|| Diagnostic::error("`continue` outside loop", stmt.span))?
                    .continue_block;
                self.builder.ins().jump(target, &[]);
                self.terminated = true;
                Ok(())
            }
            StmtKind::Expr(e) => {
                self.lower_expr(e)?;
                Ok(())
            }
        }
    }

    fn lower_expr(&mut self, expr: &Expr) -> Result<(Option<ClifValue>, NativeTy), Diagnostic> {
        match &expr.kind {
            ExprKind::Int(v) => Ok((Some(self.builder.ins().iconst(types::I64, *v)), NativeTy::Int)),
            ExprKind::Float(v) => Ok((Some(self.builder.ins().f64const(*v)), NativeTy::Float)),
            ExprKind::Bool(b) => Ok((
                Some(self.builder.ins().iconst(types::I8, i64::from(*b))),
                NativeTy::Bool,
            )),
            ExprKind::Str(s) | ExprKind::RawStr(s) => {
                let ptr = self.emit_string_const(s, expr.span)?;
                Ok((Some(ptr), NativeTy::Str))
            }
            ExprKind::Ident(name) => {
                let (var, ty) = self.lookup_var(name).ok_or_else(|| {
                    if self.top_level_globals.contains(name) {
                        Diagnostic::error(
                            format!(
                                "top-level global `{name}` is not yet supported inside functions in native `ochre build`"
                            ),
                            expr.span,
                        )
                        .with_help(
                            "move the variable inside `main()` or pass it as a parameter, or run with `ochre <file.och>` (VM mode)",
                        )
                    } else {
                        Diagnostic::error(format!("undefined local `{name}`"), expr.span)
                    }
                })?;
                Ok((Some(self.builder.use_var(var)), ty))
            }
            ExprKind::Unary { op, expr: inner } => {
                let (vopt, ty) = self.lower_expr(inner)?;
                if self.terminated {
                    return Ok((None, NativeTy::Void));
                }
                let v = vopt.ok_or_else(|| Diagnostic::error("unary op on Void", expr.span))?;
                match (op, ty) {
                    (UnaryOp::Neg, NativeTy::Int) => {
                        Ok((Some(self.builder.ins().ineg(v)), NativeTy::Int))
                    }
                    (UnaryOp::Neg, NativeTy::Float) => {
                        Ok((Some(self.builder.ins().fneg(v)), NativeTy::Float))
                    }
                    (UnaryOp::Not, NativeTy::Bool) => {
                        let one = self.builder.ins().iconst(types::I8, 1);
                        Ok((Some(self.builder.ins().bxor(v, one)), NativeTy::Bool))
                    }
                    _ => Err(Diagnostic::error("unsupported unary op in native build", expr.span)),
                }
            }
            ExprKind::Binary { op, left, right } => {
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let (lv, lt) = self.lower_expr(left)?;
                    if self.terminated {
                        return Ok((None, NativeTy::Void));
                    }
                    if lt != NativeTy::Bool {
                        return Err(Diagnostic::error(
                            "logical operator expects `Bool`",
                            left.span,
                        ));
                    }
                    let l = lv.ok_or_else(|| Diagnostic::error("binary op on Void", left.span))?;
                    let rhs_blk = self.builder.create_block();
                    let merge_blk = self.builder.create_block();
                    self.builder.append_block_param(merge_blk, types::I8);

                    if *op == BinaryOp::And {
                        let false_val = self.builder.ins().iconst(types::I8, 0);
                        self.builder
                            .ins()
                            .brif(l, rhs_blk, &[], merge_blk, &[false_val]);
                    } else {
                        let true_val = self.builder.ins().iconst(types::I8, 1);
                        self.builder
                            .ins()
                            .brif(l, merge_blk, &[true_val], rhs_blk, &[]);
                    }

                    self.builder.switch_to_block(rhs_blk);
                    self.builder.seal_block(rhs_blk);
                    self.terminated = false;
                    let (rv, rt) = self.lower_expr(right)?;
                    if !self.terminated {
                        if rt != NativeTy::Bool {
                            return Err(Diagnostic::error(
                                "logical operator expects `Bool`",
                                right.span,
                            ));
                        }
                        let r = rv
                            .ok_or_else(|| Diagnostic::error("binary op on Void", right.span))?;
                        self.builder.ins().jump(merge_blk, &[r]);
                    }

                    self.builder.switch_to_block(merge_blk);
                    self.builder.seal_block(merge_blk);
                    self.terminated = false;
                    let res = self.builder.block_params(merge_blk)[0];
                    return Ok((Some(res), NativeTy::Bool));
                }

                let (lv, lt) = self.lower_expr(left)?;
                if self.terminated {
                    return Ok((None, NativeTy::Void));
                }
                let (rv, _rt) = self.lower_expr(right)?;
                if self.terminated {
                    return Ok((None, NativeTy::Void));
                }
                let l = lv.ok_or_else(|| Diagnostic::error("binary op on Void", left.span))?;
                let r = rv.ok_or_else(|| Diagnostic::error("binary op on Void", right.span))?;

                match lt {
                    NativeTy::Int => {
                        let (val, out_ty) = match op {
                            BinaryOp::Add => (self.builder.ins().iadd(l, r), NativeTy::Int),
                            BinaryOp::Sub => (self.builder.ins().isub(l, r), NativeTy::Int),
                            BinaryOp::Mul => (self.builder.ins().imul(l, r), NativeTy::Int),
                            BinaryOp::Div => (
                                self.lower_checked_int_div_or_mod(l, r, false),
                                NativeTy::Int,
                            ),
                            BinaryOp::Mod => (
                                self.lower_checked_int_div_or_mod(l, r, true),
                                NativeTy::Int,
                            ),
                            BinaryOp::Eq => (self.builder.ins().icmp(IntCC::Equal, l, r), NativeTy::Bool),
                            BinaryOp::Neq => (self.builder.ins().icmp(IntCC::NotEqual, l, r), NativeTy::Bool),
                            BinaryOp::Lt => (self.builder.ins().icmp(IntCC::SignedLessThan, l, r), NativeTy::Bool),
                            BinaryOp::LtEq => (self.builder.ins().icmp(IntCC::SignedLessThanOrEqual, l, r), NativeTy::Bool),
                            BinaryOp::Gt => (self.builder.ins().icmp(IntCC::SignedGreaterThan, l, r), NativeTy::Bool),
                            BinaryOp::GtEq => (self.builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, l, r), NativeTy::Bool),
                            _ => {
                                return Err(Diagnostic::error(
                                    "invalid binary op on Int",
                                    expr.span,
                                ))
                            }
                        };
                        Ok((Some(val), out_ty))
                    }
                    NativeTy::Float => {
                        let (val, out_ty) = match op {
                            BinaryOp::Add => (self.builder.ins().fadd(l, r), NativeTy::Float),
                            BinaryOp::Sub => (self.builder.ins().fsub(l, r), NativeTy::Float),
                            BinaryOp::Mul => (self.builder.ins().fmul(l, r), NativeTy::Float),
                            BinaryOp::Div => (self.builder.ins().fdiv(l, r), NativeTy::Float),
                            BinaryOp::Mod => {
                                let fref = self
                                    .module
                                    .declare_func_in_func(self.rt.fmod, self.builder.func);
                                let call = self.builder.ins().call(fref, &[l, r]);
                                (self.builder.inst_results(call)[0], NativeTy::Float)
                            }
                            BinaryOp::Eq => (self.builder.ins().fcmp(FloatCC::Equal, l, r), NativeTy::Bool),
                            BinaryOp::Neq => (self.builder.ins().fcmp(FloatCC::NotEqual, l, r), NativeTy::Bool),
                            BinaryOp::Lt => (self.builder.ins().fcmp(FloatCC::LessThan, l, r), NativeTy::Bool),
                            BinaryOp::LtEq => (self.builder.ins().fcmp(FloatCC::LessThanOrEqual, l, r), NativeTy::Bool),
                            BinaryOp::Gt => (self.builder.ins().fcmp(FloatCC::GreaterThan, l, r), NativeTy::Bool),
                            BinaryOp::GtEq => (self.builder.ins().fcmp(FloatCC::GreaterThanOrEqual, l, r), NativeTy::Bool),
                            _ => {
                                return Err(Diagnostic::error(
                                    "invalid binary op on Float",
                                    expr.span,
                                ))
                            }
                        };
                        Ok((Some(val), out_ty))
                    }
                    NativeTy::Bool => {
                        let val = match op {
                            BinaryOp::And => self.builder.ins().band(l, r),
                            BinaryOp::Or => self.builder.ins().bor(l, r),
                            BinaryOp::Eq => self.builder.ins().icmp(IntCC::Equal, l, r),
                            BinaryOp::Neq => self.builder.ins().icmp(IntCC::NotEqual, l, r),
                            _ => {
                                return Err(Diagnostic::error(
                                    "invalid binary op on Bool",
                                    expr.span,
                                ))
                            }
                        };
                        Ok((Some(val), NativeTy::Bool))
                    }
                    _ => Err(Diagnostic::error(
                        "binary op on this type is not yet supported in native `ochre build`",
                        expr.span,
                    )),
                }
            }
            ExprKind::Call { callee, args } => {
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err(Diagnostic::error(
                        "indirect calls are not yet supported in native `ochre build`",
                        callee.span,
                    ));
                };

                let say = name == "say" && !self.funcs.contains_key(name);
                if say || name == "print" || name == "println" || name == "eprintln" {
                    let is_err = name == "eprintln";
                    let is_ln = say || name == "println" || is_err;
                    if let Some(arg) = args.first() {
                        let (vopt, ty) = self.lower_expr(arg)?;
                        if self.terminated {
                            return Ok((None, NativeTy::Void));
                        }
                        let v = vopt.ok_or_else(|| {
                            Diagnostic::error("cannot print Void in native build", arg.span)
                        })?;
                        let rt_id = match (ty, is_err, is_ln) {
                            (NativeTy::Int, true, _) => self.rt.eprintln_int,
                            (NativeTy::Float, true, _) => self.rt.eprintln_float,
                            (NativeTy::Bool, true, _) => self.rt.eprintln_bool,
                            (NativeTy::Str, true, _) => self.rt.eprintln_str,
                            (NativeTy::Int, false, false) => self.rt.print_int,
                            (NativeTy::Int, false, true) => self.rt.println_int,
                            (NativeTy::Float, false, false) => self.rt.print_float,
                            (NativeTy::Float, false, true) => self.rt.println_float,
                            (NativeTy::Bool, false, false) => self.rt.print_bool,
                            (NativeTy::Bool, false, true) => self.rt.println_bool,
                            (NativeTy::Str, false, false) => self.rt.print_str,
                            (NativeTy::Str, false, true) => self.rt.println_str,
                            (NativeTy::Void, _, _) => {
                                return Err(Diagnostic::error("cannot print Void", arg.span))
                            }
                        };
                        let fref = self.module.declare_func_in_func(rt_id, self.builder.func);
                        self.builder.ins().call(fref, &[v]);
                    } else if is_err {
                        let fref = self
                            .module
                            .declare_func_in_func(self.rt.eprintln_empty, self.builder.func);
                        self.builder.ins().call(fref, &[]);
                    }
                    return Ok((None, NativeTy::Void));
                }

                if name == "is_finite" {
                    if let Some(arg) = args.first() {
                        let (vopt, _) = self.lower_expr(arg)?;
                        if self.terminated {
                            return Ok((None, NativeTy::Void));
                        }
                        let v = vopt.ok_or_else(|| {
                            Diagnostic::error("`is_finite` argument produced Void", arg.span)
                        })?;
                        let fref = self
                            .module
                            .declare_func_in_func(self.rt.is_finite, self.builder.func);
                        let call = self.builder.ins().call(fref, &[v]);
                        let res = self.builder.inst_results(call)[0];
                        return Ok((Some(res), NativeTy::Bool));
                    }
                }

                if name == "exit" {
                    if let Some(arg) = args.first() {
                        let (vopt, _) = self.lower_expr(arg)?;
                        if self.terminated {
                            return Ok((None, NativeTy::Void));
                        }
                        let v = vopt.ok_or_else(|| {
                            Diagnostic::error("`exit` argument produced Void", arg.span)
                        })?;
                        let fref = self
                            .module
                            .declare_func_in_func(self.rt.exit_fn, self.builder.func);
                        self.builder.ins().call(fref, &[v]);
                        self.builder.ins().trap(TrapCode::unwrap_user(3));
                        self.terminated = true;
                        return Ok((None, NativeTy::Void));
                    }
                }

                let sig = self.funcs.get(name).ok_or_else(|| {
                    Diagnostic::error(
                        format!("function `{name}` is not available in native `ochre build`"),
                        callee.span,
                    )
                    .with_help("run this program with `ochre <file.och>` (VM mode)")
                })?;

                let mut arg_vals = Vec::with_capacity(args.len());
                for a in args {
                    let (vopt, _) = self.lower_expr(a)?;
                    if self.terminated {
                        return Ok((None, NativeTy::Void));
                    }
                    if let Some(v) = vopt {
                        arg_vals.push(v);
                    }
                }
                let fref = self
                    .module
                    .declare_func_in_func(sig.func_id, self.builder.func);
                let call = self.builder.ins().call(fref, &arg_vals);
                let results = self.builder.inst_results(call);
                if results.is_empty() {
                    Ok((None, NativeTy::Void))
                } else {
                    Ok((Some(results[0]), sig.ret))
                }
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let (cval, _) = self.lower_expr(cond)?;
                if self.terminated {
                    return Ok((None, NativeTy::Void));
                }
                let cv = cval.ok_or_else(|| {
                    Diagnostic::error("`if` condition produced Void", cond.span)
                })?;

                let then_blk = self.builder.create_block();
                let else_blk = self.builder.create_block();
                let merge_blk = self.builder.create_block();

                self.builder.ins().brif(cv, then_blk, &[], else_blk, &[]);

                // Then branch
                self.builder.switch_to_block(then_blk);
                self.builder.seal_block(then_blk);
                self.terminated = false;
                let (then_val, then_ty) = self.lower_block(then_branch)?;
                let then_term = self.terminated;

                let mut result_ty = NativeTy::Void;
                let mut has_param = false;
                if !then_term {
                    if else_branch.is_some() && then_ty != NativeTy::Void && then_val.is_some() {
                        if let Some(cty) = then_ty.to_clif(self.ptr_ty) {
                            self.builder.append_block_param(merge_blk, cty);
                            result_ty = then_ty;
                            has_param = true;
                        }
                    }
                    if has_param {
                        self.builder.ins().jump(merge_blk, &[then_val.unwrap()]);
                    } else {
                        self.builder.ins().jump(merge_blk, &[]);
                    }
                }

                // Else branch
                self.builder.switch_to_block(else_blk);
                self.builder.seal_block(else_blk);
                self.terminated = false;
                let (else_val, else_ty) = if let Some(eb) = else_branch {
                    self.lower_expr(eb)?
                } else {
                    (None, NativeTy::Void)
                };
                let else_term = self.terminated;
                if !else_term {
                    if !has_param && then_term && else_ty != NativeTy::Void && else_val.is_some() {
                        if let Some(cty) = else_ty.to_clif(self.ptr_ty) {
                            self.builder.append_block_param(merge_blk, cty);
                            result_ty = else_ty;
                            has_param = true;
                        }
                    }
                    if has_param {
                        let ev = else_val.ok_or_else(|| {
                            Diagnostic::error(
                                "`else` branch produced Void where a value was expected",
                                expr.span,
                            )
                        })?;
                        self.builder.ins().jump(merge_blk, &[ev]);
                    } else {
                        self.builder.ins().jump(merge_blk, &[]);
                    }
                }

                if then_term && else_term {
                    self.builder.seal_block(merge_blk);
                    self.terminated = true;
                    return Ok((None, NativeTy::Void));
                }

                self.builder.switch_to_block(merge_blk);
                self.builder.seal_block(merge_blk);
                self.terminated = false;

                if has_param {
                    let param = self.builder.block_params(merge_blk)[0];
                    Ok((Some(param), result_ty))
                } else {
                    Ok((None, NativeTy::Void))
                }
            }
            ExprKind::Block(block) => self.lower_block(block),
            _ => Err(Diagnostic::error(
                "this expression is not yet supported by native `ochre build`",
                expr.span,
            )
            .with_help("run this program with `ochre <file.och>` (VM mode)")),
        }
    }

    fn emit_string_const(&mut self, s: &str, span: Span) -> Result<ClifValue, Diagnostic> {
        let id_num = *self.str_counter;
        *self.str_counter += 1;
        let sym = format!(".ochre_str_{id_num}");
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0); // null terminator for C printf

        let mut desc = DataDescription::new();
        desc.define(bytes.into_boxed_slice());
        let data_id = self
            .module
            .declare_data(&sym, Linkage::Local, false, false)
            .map_err(|e| Diagnostic::error(format!("codegen data error: {e}"), span))?;
        self.module
            .define_data(data_id, &desc)
            .map_err(|e| Diagnostic::error(format!("codegen data define error: {e}"), span))?;

        let gv = self.module.declare_data_in_func(data_id, self.builder.func);
        Ok(self.builder.ins().symbol_value(self.ptr_ty, gv))
    }
}

fn resolve_native_ty(ty: Option<&TypeExpr>, string_alias: bool) -> Result<NativeTy, Diagnostic> {
    let Some(t) = ty else {
        return Ok(NativeTy::Void);
    };
    match &t.kind {
        TypeExprKind::Named(n) => match n.as_str() {
            "Int" => Ok(NativeTy::Int),
            "Float" => Ok(NativeTy::Float),
            "Bool" => Ok(NativeTy::Bool),
            "Str" => Ok(NativeTy::Str),
            "String" if string_alias => Ok(NativeTy::Str),
            "Void" => Ok(NativeTy::Void),
            other => Err(Diagnostic::error(
                format!("type `{other}` is not yet supported in native `ochre build`"),
                t.span,
            )
            .with_help("run this program with `ochre <file.och>` (VM mode)")),
        },
        _ => Err(Diagnostic::error(
            "generic/composite types are not yet supported in native `ochre build`",
            t.span,
        )
        .with_help("run this program with `ochre <file.och>` (VM mode)")),
    }
}

/// Compile a checked Ochre `Program` into native relocatable object bytes (`.o`).
pub fn compile_to_object(program: &Program) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let mut flag_builder = settings::builder();
    flag_builder
        .set("opt_level", "speed")
        .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])?;
    flag_builder
        .set("is_pic", "true")
        .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])?;
    let isa_flags = settings::Flags::new(flag_builder);
    let isa = cranelift_codegen::isa::lookup(Triple::host())
        .map_err(|e| vec![Diagnostic::error(format!("unsupported host ISA: {e}"), Span::default())])?
        .finish(isa_flags)
        .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])?;

    let ptr_ty = isa.pointer_type();
    let call_conv = isa.default_call_conv();

    let obj_builder = ObjectBuilder::new(
        isa,
        "ochre_module",
        cranelift_module::default_libcall_names(),
    )
    .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])?;
    let mut module = ObjectModule::new(obj_builder);

    // Declare C runtime helpers
    let mut decl_rt = |name: &str,
                       params: &[ClifType],
                       ret: Option<ClifType>|
     -> Result<FuncId, Vec<Diagnostic>> {
        let mut sig = Signature::new(call_conv);
        for &p in params {
            sig.params.push(AbiParam::new(p));
        }
        if let Some(r) = ret {
            sig.returns.push(AbiParam::new(r));
        }
        module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])
    };
    let rt = RuntimeFns {
        print_int: decl_rt("ochre_print_int", &[types::I64], None)?,
        println_int: decl_rt("ochre_println_int", &[types::I64], None)?,
        print_float: decl_rt("ochre_print_float", &[types::F64], None)?,
        println_float: decl_rt("ochre_println_float", &[types::F64], None)?,
        print_bool: decl_rt("ochre_print_bool", &[types::I8], None)?,
        println_bool: decl_rt("ochre_println_bool", &[types::I8], None)?,
        print_str: decl_rt("ochre_print_str", &[ptr_ty], None)?,
        println_str: decl_rt("ochre_println_str", &[ptr_ty], None)?,
        eprintln_int: decl_rt("ochre_eprintln_int", &[types::I64], None)?,
        eprintln_float: decl_rt("ochre_eprintln_float", &[types::F64], None)?,
        eprintln_bool: decl_rt("ochre_eprintln_bool", &[types::I8], None)?,
        eprintln_str: decl_rt("ochre_eprintln_str", &[ptr_ty], None)?,
        eprintln_empty: decl_rt("ochre_eprintln_empty", &[], None)?,
        is_finite: decl_rt("ochre_is_finite", &[types::F64], Some(types::I8))?,
        exit_fn: decl_rt("ochre_exit", &[types::I64], None)?,
        fmod: decl_rt("fmod", &[types::F64, types::F64], Some(types::F64))?,
        panic_div_zero: decl_rt("ochre_panic_div_zero", &[], None)?,
        panic_mod_zero: decl_rt("ochre_panic_mod_zero", &[], None)?,
        panic_div_overflow: decl_rt("ochre_panic_div_overflow", &[], None)?,
        panic_mod_overflow: decl_rt("ochre_panic_mod_overflow", &[], None)?,
    };

    let inferred = if program.items.iter().any(|item| {
        matches!(item, Item::Fn(f) if f.expression_body && f.return_type.is_none())
    }) {
        let (symbols, errors) = ochre_types::analyze(program);
        if !errors.is_empty() { return Err(errors); }
        Some(symbols.functions)
    } else {
        None
    };

    let string_alias = !program.items.iter().any(|item| match item {
        Item::Struct(s) => s.name == "String",
        Item::Enum(e) => e.name == "String",
        _ => false,
    });

    // Pass 1: declare all Ochre functions and collect top-level statements
    let mut funcs: HashMap<String, FnSigInfo> = HashMap::new();
    let mut fn_defs: Vec<&FnDef> = Vec::new();
    let mut top_stmts: Vec<&Stmt> = Vec::new();
    let mut top_level_globals: HashSet<String> = HashSet::new();
    for item in &program.items {
        match item {
            Item::Fn(f) if f.test_label.is_some() => continue,
            Item::Fn(f) => {
                if f.name == "main" {
                    if !f.params.is_empty() {
                        return Err(vec![Diagnostic::error(
                            "`main` function cannot take parameters",
                            f.name_span,
                        )
                        .with_help("use `args()` to read command-line arguments")]);
                    }
                    if f.return_type.is_some() {
                        let is_void = matches!(
                            &f.return_type.as_ref().unwrap().kind,
                            TypeExprKind::Named(n) if n == "Void"
                        );
                        if !is_void {
                            return Err(vec![Diagnostic::error(
                                "fallible or non-Void `main` return type is not yet supported in native `ochre build`",
                                f.return_type.as_ref().unwrap().span,
                            )
                            .with_help("run this program with `ochre <file.och>` (VM mode)")]);
                        }
                    }
                }
                fn_defs.push(f);
                let mut param_tys = Vec::with_capacity(f.params.len());
                let mut sig = Signature::new(call_conv);
                for p in &f.params {
                    let nt = resolve_native_ty(Some(&p.ty), string_alias).map_err(|d| vec![d])?;
                    param_tys.push(nt);
                    if let Some(ct) = nt.to_clif(ptr_ty) {
                        sig.params.push(AbiParam::new(ct));
                    }
                }
                let ret_ty = if f.expression_body && f.return_type.is_none() {
                    use ochre_types::Type;
                    match &inferred.as_ref().unwrap()[&f.name].1 {
                        Type::Int => NativeTy::Int,
                        Type::Float => NativeTy::Float,
                        Type::Bool => NativeTy::Bool,
                        Type::Str => NativeTy::Str,
                        Type::Void => NativeTy::Void,
                        ty => return Err(vec![Diagnostic::error(
                            format!("inferred return type `{ty}` is not supported in native builds"),
                            f.body.span,
                        )]),
                    }
                } else {
                    resolve_native_ty(f.return_type.as_ref(), string_alias).map_err(|d| vec![d])?
                };
                if let Some(ct) = ret_ty.to_clif(ptr_ty) {
                    sig.returns.push(AbiParam::new(ct));
                }
                let symbol_name = if f.name == "main" {
                    "ochre_user_main".to_string()
                } else {
                    format!("ochre_fn_{}", f.name)
                };
                let func_id = module
                    .declare_function(&symbol_name, Linkage::Export, &sig)
                    .map_err(|e| vec![Diagnostic::error(e.to_string(), f.span)])?;
                funcs.insert(
                    f.name.clone(),
                    FnSigInfo {
                        func_id,
                        params: param_tys,
                        ret: ret_ty,
                    },
                );
            }
            Item::Stmt(s) => {
                if let StmtKind::Let { name, .. } = &s.kind {
                    top_level_globals.insert(name.clone());
                }
                top_stmts.push(s);
            }
            _ => {}
        }
    }

    if !funcs.contains_key("main") && top_stmts.is_empty() {
        return Err(vec![Diagnostic::error(
            "`ochre build` requires a `fn main()` entry point or top-level statements",
            Span::default(),
        )]);
    }

    // Declare the C-called `ochre_main()` entrypoint which runs top-level statements
    // in source order and then calls `ochre_user_main()` if defined.
    let entry_sig = Signature::new(call_conv);
    let entry_func_id = module
        .declare_function("ochre_main", Linkage::Export, &entry_sig)
        .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])?;

    // Pass 2: lower each user function body to Cranelift IR
    let mut ctx = module.make_context();
    let mut fn_builder_ctx = FunctionBuilderContext::new();
    let mut str_counter = 0usize;

    for (idx, f) in fn_defs.iter().enumerate() {
        let info = &funcs[&f.name];
        let mut sig = Signature::new(call_conv);
        for &pt in &info.params {
            if let Some(ct) = pt.to_clif(ptr_ty) {
                sig.params.push(AbiParam::new(ct));
            }
        }
        if let Some(ct) = info.ret.to_clif(ptr_ty) {
            sig.returns.push(AbiParam::new(ct));
        }

        ctx.func = cranelift_codegen::ir::Function::with_name_signature(
            UserFuncName::user(0, idx as u32),
            sig,
        );

        {
            let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fn_builder_ctx);
            let entry = builder.create_block();
            builder.append_block_params_for_function_params(entry);
            builder.switch_to_block(entry);
            builder.seal_block(entry);

            let mut root_scope = HashMap::new();
            let mut next_var = 0usize;
            let block_params: Vec<ClifValue> = builder.block_params(entry).to_vec();
            for ((p, &pt), val) in f
                .params
                .iter()
                .zip(info.params.iter())
                .zip(block_params.into_iter())
            {
                if let Some(ct) = pt.to_clif(ptr_ty) {
                    let var = Variable::from_u32(next_var as u32);
                    next_var += 1;
                    builder.declare_var(var, ct);
                    builder.def_var(var, val);
                    root_scope.insert(p.name.clone(), (var, pt));
                }
            }

            let mut lowerer = FnLowerer {
                builder,
                module: &mut module,
                ptr_ty,
                funcs: &funcs,
                top_level_globals: &top_level_globals,
                rt: &rt,
                str_counter: &mut str_counter,
                next_var,
                scopes: vec![root_scope],
                loops: Vec::new(),
                terminated: false,
            };

            let (tail_val, _) = lowerer.lower_block(&f.body).map_err(|d| vec![d])?;
            if !lowerer.terminated {
                if let Some(v) = tail_val {
                    if info.ret != NativeTy::Void {
                        lowerer.builder.ins().return_(&[v]);
                    } else {
                        lowerer.builder.ins().return_(&[]);
                    }
                } else if info.ret == NativeTy::Void {
                    lowerer.builder.ins().return_(&[]);
                } else {
                    return Err(vec![Diagnostic::error(
                        format!(
                            "function `{}` may fall through without returning a value",
                            f.name
                        ),
                        f.span,
                    )]);
                }
            }
            lowerer.builder.finalize();
        }

        let func_id = info.func_id;
        module
            .define_function(func_id, &mut ctx)
            .map_err(|e| vec![Diagnostic::error(format!("Cranelift verify error: {e:?}"), f.span)])?;
        module.clear_context(&mut ctx);
    }

    // Pass 3: lower synthetic `ochre_main()` entrypoint (top-level statements + optional `main()`)
    {
        let sig = Signature::new(call_conv);
        ctx.func = cranelift_codegen::ir::Function::with_name_signature(
            UserFuncName::user(0, fn_defs.len() as u32),
            sig,
        );
        {
            let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fn_builder_ctx);
            let entry = builder.create_block();
            builder.switch_to_block(entry);
            builder.seal_block(entry);

            let mut lowerer = FnLowerer {
                builder,
                module: &mut module,
                ptr_ty,
                funcs: &funcs,
                top_level_globals: &top_level_globals,
                rt: &rt,
                str_counter: &mut str_counter,
                next_var: 0,
                scopes: vec![HashMap::new()],
                loops: Vec::new(),
                terminated: false,
            };

            for stmt in &top_stmts {
                if lowerer.terminated {
                    break;
                }
                lowerer.lower_stmt(stmt).map_err(|d| vec![d])?;
            }
            if !lowerer.terminated {
                if let Some(main_info) = funcs.get("main") {
                    let fref = lowerer
                        .module
                        .declare_func_in_func(main_info.func_id, lowerer.builder.func);
                    lowerer.builder.ins().call(fref, &[]);
                }
                lowerer.builder.ins().return_(&[]);
            }
            lowerer.builder.finalize();
        }
        module
            .define_function(entry_func_id, &mut ctx)
            .map_err(|e| {
                vec![Diagnostic::error(
                    format!("Cranelift verify error in entrypoint: {e:?}"),
                    Span::default(),
                )]
            })?;
        module.clear_context(&mut ctx);
    }

    let product = module.finish();
    product
        .emit()
        .map_err(|e| vec![Diagnostic::error(format!("object emit error: {e}"), Span::default())])
}

const OCHRE_RUNTIME_C: &str = r#"
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern void ochre_main(void);

static void ochre_write_float_stream(FILE* stream, double v, int newline) {
    if (isnan(v)) {
        fprintf(stream, newline ? "NaN\n" : "NaN");
        return;
    }
    if (isinf(v)) {
        if (v < 0) {
            fprintf(stream, newline ? "-inf\n" : "-inf");
        } else {
            fprintf(stream, newline ? "inf\n" : "inf");
        }
        return;
    }
    if (v == 0.0) {
        if (signbit(v)) {
            fprintf(stream, newline ? "-0.0\n" : "-0.0");
        } else {
            fprintf(stream, newline ? "0.0\n" : "0.0");
        }
        return;
    }
    char buf[64];
    for (int prec = 1; prec <= 17; prec++) {
        snprintf(buf, sizeof(buf), "%.*g", prec, v);
        if (strtod(buf, NULL) == v) {
            break;
        }
    }
    if (!strchr(buf, '.') && !strchr(buf, 'e') && !strchr(buf, 'E')) {
        strncat(buf, ".0", sizeof(buf) - strlen(buf) - 1);
    }
    if (newline) {
        fprintf(stream, "%s\n", buf);
    } else {
        fprintf(stream, "%s", buf);
    }
}

void ochre_print_int(int64_t v) { printf("%lld", (long long)v); }
void ochre_println_int(int64_t v) { printf("%lld\n", (long long)v); }
void ochre_print_float(double v) { ochre_write_float_stream(stdout, v, 0); }
void ochre_println_float(double v) { ochre_write_float_stream(stdout, v, 1); }
void ochre_print_bool(int8_t v) { printf("%s", v ? "true" : "false"); }
void ochre_println_bool(int8_t v) { printf("%s\n", v ? "true" : "false"); }
void ochre_print_str(const char* s) { printf("%s", s); }
void ochre_println_str(const char* s) { printf("%s\n", s); }

void ochre_eprintln_int(int64_t v) { fprintf(stderr, "%lld\n", (long long)v); }
void ochre_eprintln_float(double v) { ochre_write_float_stream(stderr, v, 1); }
void ochre_eprintln_bool(int8_t v) { fprintf(stderr, "%s\n", v ? "true" : "false"); }
void ochre_eprintln_str(const char* s) { fprintf(stderr, "%s\n", s); }
void ochre_eprintln_empty(void) { fprintf(stderr, "\n"); }

int8_t ochre_is_finite(double v) { return isfinite(v) ? 1 : 0; }

void ochre_exit(int64_t code) {
    if (code < 0 || code > 255) {
        fprintf(stderr, "Error: `exit` code must be in 0..=255, got %lld\n", (long long)code);
        exit(1);
    }
    exit((int)code);
}

void ochre_panic_div_zero(void) {
    fprintf(stderr, "Error: integer division by zero\n");
    exit(1);
}
void ochre_panic_mod_zero(void) {
    fprintf(stderr, "Error: modulo by zero\n");
    exit(1);
}
void ochre_panic_div_overflow(void) {
    fprintf(stderr, "Error: integer division overflow\n");
    exit(1);
}
void ochre_panic_mod_overflow(void) {
    fprintf(stderr, "Error: integer remainder overflow\n");
    exit(1);
}

int main(void) {
    ochre_main();
    return 0;
}
"#;

const RUNTIME_CACHE_SCHEMA_VERSION: &str = "ochre-rt-cache-v2";

/// Minimal pure-Rust SHA-256 implementation (FIPS 180-4) for cache keying and artifact integrity.
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, b) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

struct TempFileGuard(Option<std::path::PathBuf>);
impl TempFileGuard {
    fn new(path: std::path::PathBuf) -> Self {
        Self(Some(path))
    }
    fn path(&self) -> &Path {
        self.0.as_deref().expect("temp file guard already disarmed")
    }
    fn disarm(mut self) -> std::path::PathBuf {
        self.0.take().expect("temp file guard already disarmed")
    }
}
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn unique_nonce(pid: u32, seq: u64) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{pid}_{seq}_{nanos:x}")
}

fn create_exclusive_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.flush()
}

fn runtime_compile_flags() -> &'static [&'static str] {
    #[cfg(unix)]
    {
        &["-O2", "-fPIC", "-c"]
    }
    #[cfg(not(unix))]
    {
        &["-O2", "-c"]
    }
}

fn resolve_cc_in_path() -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("cc");
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let candidate_exe = dir.join("cc.exe");
            if candidate_exe.is_file() {
                return Some(candidate_exe);
            }
        }
    }
    None
}

fn runtime_cache_key() -> String {
    let mut buf = Vec::new();
    let mut push_field = |label: &[u8], val: &[u8]| {
        buf.extend_from_slice(label);
        buf.push(0);
        buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
        buf.extend_from_slice(val);
        buf.push(0);
    };

    push_field(b"schema", RUNTIME_CACHE_SCHEMA_VERSION.as_bytes());
    push_field(b"runtime_c", OCHRE_RUNTIME_C.as_bytes());
    push_field(b"triple", Triple::host().to_string().as_bytes());
    for flag in runtime_compile_flags() {
        push_field(b"flag", flag.as_bytes());
    }

    if let Some(cc_path) = resolve_cc_in_path() {
        push_field(b"cc_path", cc_path.to_string_lossy().as_bytes());
        if let Ok(canon) = std::fs::canonicalize(&cc_path) {
            push_field(b"cc_canon", canon.to_string_lossy().as_bytes());
            if let Ok(meta) = std::fs::metadata(&canon) {
                push_field(b"cc_len", &meta.len().to_le_bytes());
                if let Ok(mtime) = meta.modified() {
                    if let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH) {
                        push_field(b"cc_mtime", &dur.as_nanos().to_le_bytes());
                    }
                }
            }
        }
    } else {
        push_field(b"cc_path", b"cc");
    }

    if let Ok(ver) = Command::new("cc").arg("--version").output() {
        push_field(b"cc_ver_out", &ver.stdout);
        push_field(b"cc_ver_err", &ver.stderr);
    }

    // Include key toolchain environment variables that affect cc behavior without executing them.
    for var in ["CPATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "SDKROOT", "SYSROOT"] {
        if let Ok(v) = std::env::var(var) {
            push_field(var.as_bytes(), v.as_bytes());
        }
    }

    sha256_hex(&buf)
}

fn has_valid_object_header(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        &bytes[0..4] == b"\x7fELF"
    }
    #[cfg(target_os = "macos")]
    {
        matches!(
            &bytes[0..4],
            b"\xcf\xfa\xed\xfe" | b"\xfe\xed\xfa\xcf" | b"\xce\xfa\xed\xfe" | b"\xca\xfe\xba\xbe"
        )
    }
    #[cfg(target_os = "windows")]
    {
        // COFF object machine header (x86_64 = 0x8664, aarch64 = 0xAA64, i386 = 0x014C)
        matches!(&bytes[0..2], b"\x64\x86" | b"\x64\xaa" | b"\x4c\x01")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        !bytes.is_empty()
    }
}

#[cfg(unix)]
fn is_safe_private_dir(dir: &Path, expected_uid: Option<u32>) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return false;
    }
    if (meta.mode() & 0o022) != 0 {
        return false;
    }
    if let Some(uid) = expected_uid {
        if meta.uid() != uid {
            return false;
        }
    }
    true
}

#[cfg(unix)]
fn current_process_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    // On Linux `/proc/self` directly reflects effective UID; fallback checks `$HOME` or temp probe.
    std::fs::metadata("/proc/self").ok().map(|m| m.uid())
}

fn resolve_private_cache_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)?;
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| std::path::PathBuf::from(h).join(".cache"))
        })?;

    let ochre_dir = base.join("ochre");
    let rt_dir = ochre_dir.join("runtime");

    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        use std::os::unix::fs::PermissionsExt;
        let expected_uid = current_process_uid();
        for d in [&ochre_dir, &rt_dir] {
            match std::fs::symlink_metadata(d) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                        return None;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let mut builder = std::fs::DirBuilder::new();
                    builder.recursive(true).mode(0o700);
                    builder.create(d).ok()?;
                }
                Err(_) => return None,
            }
        }
        // Tighten permissions on `rt_dir` if owned by current user.
        if let Ok(meta) = std::fs::symlink_metadata(&rt_dir) {
            if !meta.file_type().is_symlink() && meta.file_type().is_dir() {
                let _ = std::fs::set_permissions(&rt_dir, std::fs::Permissions::from_mode(0o700));
            }
        }
        if !is_safe_private_dir(&rt_dir, expected_uid) {
            return None;
        }
    }

    #[cfg(not(unix))]
    {
        if std::fs::create_dir_all(&rt_dir).is_err() {
            return None;
        }
        let meta = std::fs::symlink_metadata(&rt_dir).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return None;
        }
    }

    Some(rt_dir)
}

fn validate_cached_object(obj_path: &Path, expected_sha256: &str) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(obj_path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (meta.mode() & 0o022) != 0 {
            return false;
        }
        if let Some(uid) = current_process_uid() {
            if meta.uid() != uid {
                return false;
            }
        }
    }
    let Ok(bytes) = std::fs::read(obj_path) else {
        return false;
    };
    has_valid_object_header(&bytes) && sha256_hex(&bytes) == expected_sha256
}

fn compile_runtime_to_temp(
    work_dir: &Path,
    nonce: &str,
) -> Result<(TempFileGuard, Vec<u8>), Vec<Diagnostic>> {
    use std::io::Write;
    use std::process::Stdio;

    let rt_obj_path = work_dir.join(format!("ochre_rt_tmp_{nonce}.o"));
    let obj_guard = TempFileGuard::new(rt_obj_path.clone());

    let mut cmd = Command::new("cc");
    for flag in runtime_compile_flags() {
        cmd.arg(flag);
    }
    let mut child = cmd
        .arg("-x")
        .arg("c")
        .arg("-")
        .arg("-o")
        .arg(&rt_obj_path)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| {
            vec![Diagnostic::error(
                format!("failed to invoke system compiler `cc`: {e}"),
                Span::default(),
            )
            .with_help("install gcc or clang (`sudo apt install build-essential`)")]
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(OCHRE_RUNTIME_C.as_bytes()).map_err(|e| {
            vec![Diagnostic::error(
                format!("failed to stream runtime shim to `cc`: {e}"),
                Span::default(),
            )]
        })?;
    }

    let status = child.wait().map_err(|e| {
        vec![Diagnostic::error(
            format!("failed waiting for system compiler `cc`: {e}"),
            Span::default(),
        )]
    })?;

    if !status.success() {
        return Err(vec![Diagnostic::error(
            format!("C compiler `cc` exited with status {status} while compiling runtime shim"),
            Span::default(),
        )]);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&rt_obj_path, std::fs::Permissions::from_mode(0o600));
    }

    let bytes = std::fs::read(&rt_obj_path).map_err(|e| {
        vec![Diagnostic::error(
            format!("failed to read compiled runtime object: {e}"),
            Span::default(),
        )]
    })?;
    if !has_valid_object_header(&bytes) {
        return Err(vec![Diagnostic::error(
            "compiled runtime object failed header validation",
            Span::default(),
        )]);
    }

    Ok((obj_guard, bytes))
}

struct RuntimeObjectHandle {
    path: std::path::PathBuf,
    cleanup_after_link: bool,
    from_cache: bool,
    cache_ref_path: Option<std::path::PathBuf>,
}

/// Return a validated path to a compiled runtime object, using a per-user content-addressed cache
/// when available and falling back to a temporary object otherwise.
fn ensure_runtime_object(
    fallback_dir: &Path,
    pid: u32,
    seq: u64,
) -> Result<RuntimeObjectHandle, Vec<Diagnostic>> {
    ensure_runtime_object_in_dir(resolve_private_cache_dir(), fallback_dir, pid, seq)
}

fn ensure_runtime_object_in_dir(
    cache_dir_opt: Option<std::path::PathBuf>,
    fallback_dir: &Path,
    pid: u32,
    seq: u64,
) -> Result<RuntimeObjectHandle, Vec<Diagnostic>> {
    let nonce = unique_nonce(pid, seq);
    if let Some(cache_dir) = cache_dir_opt {
        let key = runtime_cache_key();
        let ref_path = cache_dir.join(format!("key_{key}.ref"));

        // 1. Check existing cache entry: `.ref` points to content-addressed `obj_<sha256>.o`.
        if let Ok(ref_meta) = std::fs::symlink_metadata(&ref_path) {
            if !ref_meta.file_type().is_symlink() && ref_meta.file_type().is_file() {
                if let Ok(ref_text) = std::fs::read_to_string(&ref_path) {
                    let obj_hash = ref_text.trim();
                    if obj_hash.len() == 64 && obj_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                        let obj_path = cache_dir.join(format!("obj_{obj_hash}.o"));
                        if validate_cached_object(&obj_path, obj_hash) {
                            return Ok(RuntimeObjectHandle {
                                path: obj_path,
                                cleanup_after_link: false,
                                from_cache: true,
                                cache_ref_path: Some(ref_path),
                            });
                        }
                        let _ = std::fs::remove_file(&obj_path);
                    }
                }
            }
            let _ = std::fs::remove_file(&ref_path);
        }

        // 2. Compile in the private cache dir (fallback to uncached dir if cache dir is not writable).
        if let Ok((obj_guard, bytes)) = compile_runtime_to_temp(&cache_dir, &nonce) {
            let obj_hash = sha256_hex(&bytes);
            let final_obj = cache_dir.join(format!("obj_{obj_hash}.o"));
            let obj_tmp_path = obj_guard.path().to_path_buf();

            let obj_ready = if validate_cached_object(&final_obj, &obj_hash) {
                drop(obj_guard);
                true
            } else if std::fs::rename(&obj_tmp_path, &final_obj).is_ok() {
                let _ = obj_guard.disarm();
                true
            } else if validate_cached_object(&final_obj, &obj_hash) {
                drop(obj_guard);
                true
            } else {
                // Could not publish atomically; keep the temp object and clean up after link.
                let temp_path = obj_guard.disarm();
                return Ok(RuntimeObjectHandle {
                    path: temp_path,
                    cleanup_after_link: true,
                    from_cache: false,
                    cache_ref_path: None,
                });
            };

            if obj_ready {
                // Atomically publish the key reference pointing to the immutable content-addressed object.
                let ref_tmp = cache_dir.join(format!("key_tmp_{nonce}.ref"));
                if create_exclusive_file(&ref_tmp, obj_hash.as_bytes()).is_ok() {
                    let ref_guard = TempFileGuard::new(ref_tmp.clone());
                    if std::fs::rename(&ref_tmp, &ref_path).is_ok() {
                        let _ = ref_guard.disarm();
                    }
                }
                return Ok(RuntimeObjectHandle {
                    path: final_obj,
                    cleanup_after_link: false,
                    from_cache: true,
                    cache_ref_path: Some(ref_path),
                });
            }
        }
    }

    // Safe uncached fallback when cache dir is unavailable or unwritable.
    let (obj_guard, _bytes) = compile_runtime_to_temp(fallback_dir, &nonce)?;
    Ok(RuntimeObjectHandle {
        path: obj_guard.disarm(),
        cleanup_after_link: true,
        from_cache: false,
        cache_ref_path: None,
    })
}

fn invoke_linker(
    obj_path: &Path,
    rt_obj_path: &Path,
    output_path: &Path,
) -> Result<std::process::ExitStatus, std::io::Error> {
    Command::new("cc")
        .arg(obj_path)
        .arg(rt_obj_path)
        .arg("-lm")
        .arg("-o")
        .arg(output_path)
        .status()
}

/// Compile an Ochre `Program` and link it into a standalone native executable using `cc`.
pub fn build_executable(program: &Program, output_path: &Path) -> Result<(), Vec<Diagnostic>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static BUILD_SEQ: AtomicU64 = AtomicU64::new(0);

    let obj_bytes = compile_to_object(program)?;

    let tmp_dir = std::env::temp_dir();
    let pid = std::process::id();
    let seq = BUILD_SEQ.fetch_add(1, Ordering::Relaxed);
    let nonce = unique_nonce(pid, seq);
    let obj_path = tmp_dir.join(format!("ochre_build_{nonce}.o"));

    create_exclusive_file(&obj_path, &obj_bytes).map_err(|e| {
        vec![Diagnostic::error(
            format!("failed to write object file: {e}"),
            Span::default(),
        )]
    })?;
    let _obj_guard = TempFileGuard::new(obj_path.clone());

    let rt_handle = ensure_runtime_object(&tmp_dir, pid, seq)?;
    let _rt_guard = if rt_handle.cleanup_after_link {
        Some(TempFileGuard::new(rt_handle.path.clone()))
    } else {
        None
    };

    let status = invoke_linker(&obj_path, &rt_handle.path, output_path);

    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(_s) if rt_handle.from_cache => {
            // Bounded single-retry recovery: discard potentially incompatible cached entry
            // and retry once with a freshly compiled uncached runtime object.
            if let Some(ref ref_path) = rt_handle.cache_ref_path {
                let _ = std::fs::remove_file(ref_path);
            }
            let _ = std::fs::remove_file(&rt_handle.path);
            let retry_nonce = unique_nonce(pid, BUILD_SEQ.fetch_add(1, Ordering::Relaxed));
            let (fresh_rt_guard, _) = compile_runtime_to_temp(&tmp_dir, &retry_nonce)?;
            match invoke_linker(&obj_path, fresh_rt_guard.path(), output_path) {
                Ok(s2) if s2.success() => Ok(()),
                Ok(s2) => Err(vec![Diagnostic::error(
                    format!("linker `cc` exited with status {s2}"),
                    Span::default(),
                )]),
                Err(e) => Err(vec![Diagnostic::error(
                    format!("failed to invoke system linker `cc`: {e}"),
                    Span::default(),
                )
                .with_help("install gcc or clang (`sudo apt install build-essential`)")]),
            }
        }
        Ok(s) => Err(vec![Diagnostic::error(
            format!("linker `cc` exited with status {s}"),
            Span::default(),
        )]),
        Err(e) => Err(vec![Diagnostic::error(
            format!("failed to invoke system linker `cc`: {e}"),
            Span::default(),
        )
        .with_help("install gcc or clang (`sudo apt install build-essential`)")]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochre_syntax::parse;

    #[test]
    fn indexed_ranges_start_at_zero_and_step_on_continue() {
        let src = r#"for i, n in 5..11 {
    if n == 6 { continue }
    if i == 3 { break }
    say(i * 10 + n)
}
for i, n in 4..4 { say(i) }"#;
        assert_vm_matches_aot("indexed_ranges", src, "5\n27\n");
    }

    #[test]
    fn string_alias_matches_str_in_native_signatures() {
        let src = "fn echo(s: String) -> String { return s }\nlet s: Str = echo(\"ok\")\nsay(s)";
        assert_vm_matches_aot("string_alias", src, "ok\n");
        let (program, _) = parse("struct String { x: Int }\nfn echo(s: String) -> String { return s }");
        assert!(compile_to_object(&program).is_err());
    }

    #[test]
    fn expression_functions_infer_forward_calls() {
        let src = "fn twice(n: Int) => add(n, n)\nfn add(x: Int, y: Int) => x + y\nsay(twice(5))";
        assert_vm_matches_aot("arrow", &ochre_syntax::format_source(src).unwrap(), "10\n");
    }

    #[test]
    fn say_prints_lines_and_preserves_user_functions() {
        assert_vm_matches_aot("say_lines", "say(42)\nprintln(42)", "42\n42\n");
        assert_vm_matches_aot("own_say", "fn say(n: Int) -> Int { return n + 1 }\nprintln(say(2))", "3\n");
    }

    #[test]
    fn compiles_fib_to_native_object() {
        let src = r#"
            fn fib(n: Int) -> Int {
                if n <= 1 { return n }
                return fib(n - 1) + fib(n - 2)
            }
            fn main() {
                println(fib(10))
            }
        "#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty());
        let obj = compile_to_object(&prog).expect("Cranelift compilation failed");
        assert!(obj.len() > 64, "expected non-empty native ELF/Mach-O object");
    }

    fn assert_vm_matches_aot(name: &str, src: &str, expected_stdout: &str) {
        let (prog, pdiags) = parse(src);
        assert!(pdiags.is_empty(), "parse errors: {pdiags:?}");
        let tdiags = ochre_types::check(&prog);
        assert!(tdiags.is_empty(), "type errors: {tdiags:?}");

        // 1. Run on VM
        let compiled = ochre_vm::compile(&prog);
        let mut vm = ochre_vm::Vm::new();
        let mut vm_out = Vec::new();
        vm.run(compiled, &mut vm_out).expect("VM runtime error");
        let vm_stdout = String::from_utf8(vm_out).unwrap();

        // 2. Build & run Native AOT executable
        let bin_path = std::env::temp_dir().join(format!(
            "ochre_diff_{name}_{}",
            std::process::id()
        ));
        build_executable(&prog, &bin_path).expect("AOT build failed");
        let output = Command::new(&bin_path)
            .output()
            .expect("failed to execute native binary");
        let _ = std::fs::remove_file(&bin_path);
        assert!(
            output.status.success(),
            "native binary exited with {:?}",
            output.status
        );
        let aot_stdout = String::from_utf8(output.stdout).unwrap();

        assert_eq!(vm_stdout, expected_stdout, "VM output mismatch for `{name}`");
        assert_eq!(
            aot_stdout, vm_stdout,
            "VM vs AOT semantic divergence for `{name}`"
        );
    }

    #[test]
    fn differential_short_circuit_and_or() {
        let src = r#"
            fn boom(tag: Int) -> Bool {
                println(tag)
                return true
            }
            fn main() {
                let a = false && boom(101)
                let b = true || boom(202)
                let c = true && boom(303)
                let d = false || boom(404)
                println(a)
                println(b)
                println(c)
                println(d)
            }
        "#;
        assert_vm_matches_aot(
            "short_circuit",
            src,
            "303\n404\nfalse\ntrue\ntrue\ntrue\n",
        );
    }

    #[test]
    fn differential_fib_loops_and_raw_strings() {
        let src = r#"
            fn fib(n: Int) -> Int {
                if n <= 1 { return n }
                return fib(n - 1) + fib(n - 2)
            }
            fn main() {
                var sum = 0
                for i in 0..8 {
                    sum += fib(i)
                }
                println(sum)
                println('{"ok": true}')
            }
        "#;
        assert_vm_matches_aot("fib_raw", src, "33\n{\"ok\": true}\n");
    }

    #[test]
    fn d1_differential_lexical_block_shadowing() {
        let src = r#"
            fn main() {
                let interval = 3
                if false {
                    let interval = 4
                    println(interval)
                }
                println(interval)

                if true {
                    let interval = 9
                    println(interval)
                }
                println(interval)

                if true {
                    let interval = "shadowed_str"
                    println(interval)
                }
                println(interval)

                var count = 10
                if true {
                    var count = 99
                    count += 1
                    println(count)
                }
                count += 5
                println(count)
            }
        "#;
        assert_vm_matches_aot("d1_shadowing", src, "3\n9\n3\nshadowed_str\n3\n100\n15\n");
    }

    #[test]
    fn d10_differential_top_level_and_main() {
        let src = r#"
            println(4)
            fn main() {
                println(7)
            }
        "#;
        assert_vm_matches_aot("d10_mixed", src, "4\n7\n");

        let script_only = r#"
            let a = 2
            let b = 5
            println(a * b)
        "#;
        assert_vm_matches_aot("d10_script", script_only, "10\n");
    }

    #[test]
    fn d11_and_float_parity_between_vm_and_aot() {
        // Float precision, special values, and float remainder
        let float_src = r#"
            fn main() {
                println(1.123456789012345)
                println(2.0)
                println(0.0)
                println(-0.0)
                println(1.0 / 0.0)
                println(-1.0 / 0.0)
                println(0.0 / 0.0)
                println(5.5 % 2.0)
            }
        "#;
        assert_vm_matches_aot(
            "float_parity",
            float_src,
            "1.123456789012345\n2.0\n0.0\n-0.0\ninf\n-inf\nNaN\n1.5\n",
        );

        // Controlled integer division by zero (exit 1, not SIGILL)
        let div0_src = "fn main() {\n    let zero = 0\n    println(3 / zero)\n}\n";
        let (prog, pdiags) = parse(div0_src);
        assert!(pdiags.is_empty());
        let bin_path =
            std::env::temp_dir().join(format!("ochre_diff_div0_{}", std::process::id()));
        build_executable(&prog, &bin_path).expect("AOT build failed");
        let output = Command::new(&bin_path).output().unwrap();
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(output.status.code(), Some(1), "expected exit code 1, got {:?}", output.status);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("integer division by zero"),
            "expected div-by-zero diagnostic, got: {stderr}"
        );

        // Controlled i64::MIN / -1 overflow (exit 1, not SIGILL)
        let ovf_src = "fn main() {\n    let m = -9223372036854775808\n    let d = -1\n    println(m / d)\n}\n";
        let (prog2, pdiags2) = parse(ovf_src);
        assert!(pdiags2.is_empty());
        let bin_path2 =
            std::env::temp_dir().join(format!("ochre_diff_ovf_{}", std::process::id()));
        build_executable(&prog2, &bin_path2).expect("AOT build failed");
        let output2 = Command::new(&bin_path2).output().unwrap();
        let _ = std::fs::remove_file(&bin_path2);
        assert_eq!(output2.status.code(), Some(1), "expected exit code 1, got {:?}", output2.status);
        let stderr2 = String::from_utf8_lossy(&output2.stderr);
        assert!(
            stderr2.contains("integer division overflow"),
            "expected overflow diagnostic, got: {stderr2}"
        );
    }

    #[test]
    fn d9_and_fallible_main_rejected_in_native_build() {
        let (p1, _) = parse("fn main(x: Int) { println(x) }");
        assert!(compile_to_object(&p1).is_err(), "parameterized main must fail native build");

        let (p2, _) = parse("fn main() -> Int!Str { return Ok(0) }");
        assert!(compile_to_object(&p2).is_err(), "fallible main must fail native build explicitly");
    }

    #[test]
    fn r1_differential_nested_early_return_vm_and_aot() {
        let src = r#"
            fn f(flag: Bool) -> Int {
                return 10 + (if flag { return 4 } else { 5 })
            }
            fn g(a: Bool, b: Bool) -> Int {
                let x = if a { return 1 } else { 2 }
                let y = if b { 3 } else { return 4 }
                return x + y
            }
            fn main() {
                println(f(false))
                println(f(true))
                println(g(true, true))
                println(g(false, false))
                println(g(false, true))
            }
        "#;
        assert_vm_matches_aot("r1_nested_return", src, "15\n4\n1\n4\n5\n");
    }

    #[test]
    fn p3_differential_nan_comparisons_and_native_global_diag() {
        let nan_src = r#"
            fn main() {
                let nan = 0.0 / 0.0
                let inf = 1.0 / 0.0
                let ninf = -1.0 / 0.0
                println(nan < 1.0)
                println(nan <= 1.0)
                println(nan > 1.0)
                println(nan >= 1.0)
                println(1.0 < nan)
                println(1.0 >= nan)
                println(nan == nan)
                println(nan != nan)
                println(ninf < 0.0)
                println(inf > 100.0)
                println(-0.0 == 0.0)
            }
        "#;
        assert_vm_matches_aot(
            "p3_nan_cmp",
            nan_src,
            "false\nfalse\nfalse\nfalse\nfalse\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\n",
        );

        let (p_glob, pdiags) = parse("let LIMIT = 10\nfn main() { println(LIMIT) }\n");
        assert!(pdiags.is_empty());
        let err = compile_to_object(&p_glob).unwrap_err();
        assert!(
            err.iter()
                .any(|d| d.message.contains("top-level global `LIMIT` is not yet supported")),
            "expected capability-specific diagnostic for top-level global, got: {err:?}"
        );
    }

    #[test]
    fn alpha6_differential_is_finite_eprintln_and_exit() {
        let fin_src = r#"
            fn main() {
                println(is_finite(1.5))
                println(is_finite(-0.0))
                println(is_finite(1.0 / 0.0))
                println(is_finite(-1.0 / 0.0))
                println(is_finite(0.0 / 0.0))
            }
        "#;
        assert_vm_matches_aot(
            "is_finite",
            fin_src,
            "true\ntrue\nfalse\nfalse\nfalse\n",
        );

        let ex_src = "fn main() {\n    println(\"ok\")\n    eprintln(\"warn\")\n    exit(9)\n}\n";
        let (prog, pdiags) = parse(ex_src);
        assert!(pdiags.is_empty());
        let bin = std::env::temp_dir().join(format!("ochre_diff_exit_{}", std::process::id()));
        build_executable(&prog, &bin).expect("AOT build failed");
        let out = Command::new(&bin).output().unwrap();
        let _ = std::fs::remove_file(&bin);
        assert_eq!(out.status.code(), Some(9));
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "ok\n");
        assert_eq!(String::from_utf8(out.stderr).unwrap(), "warn\n");
    }

    #[test]
    fn runtime_cache_sha256_and_damaged_entry_recovery() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let isolated = std::env::temp_dir().join(format!(
            "ochre_rt_cache_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&isolated);
        let rt_dir = isolated.join("runtime");
        std::fs::create_dir_all(&rt_dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&rt_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }

        // Cold build populates cache
        let h1 = ensure_runtime_object_in_dir(Some(rt_dir.clone()), &isolated, 1, 1)
            .expect("cold runtime cache compile");
        assert!(h1.from_cache);
        assert!(h1.path.is_file());

        // Warm build hits cache
        let h2 = ensure_runtime_object_in_dir(Some(rt_dir.clone()), &isolated, 1, 2)
            .expect("warm runtime cache hit");
        assert!(h2.from_cache);
        assert_eq!(h1.path, h2.path);

        // Corrupt cached .o file with non-empty invalid bytes; next call must discard and rebuild
        std::fs::write(&h1.path, b"not-a-valid-object-file").unwrap();
        let h3 = ensure_runtime_object_in_dir(Some(rt_dir.clone()), &isolated, 1, 3)
            .expect("recovery from damaged cached object");
        assert!(h3.from_cache);
        let recovered_bytes = std::fs::read(&h3.path).unwrap();
        assert!(has_valid_object_header(&recovered_bytes));

        // Uncached fallback when cache dir is None
        let h4 = ensure_runtime_object_in_dir(None, &isolated, 1, 4)
            .expect("uncached fallback");
        assert!(!h4.from_cache && h4.cleanup_after_link);
        let _ = std::fs::remove_file(&h4.path);

        let _ = std::fs::remove_dir_all(&isolated);
    }

    #[test]
    fn issue_2_guaranteed_return_loops_and_diverging_control_flow() {
        // 1. Exact issue #2 reproduction + multi-iteration continue + nested inner break +
        //    conditional break with post-loop return + exhaustive diverging if/else +
        //    diverging short-circuit RHS.
        let src = r#"
            fn exact() -> Int {
                while true {
                    return 9
                }
            }

            fn count_to_five() -> Int {
                var i = 0
                while true {
                    i += 1
                    if i < 5 {
                        continue
                    }
                    return i * 10
                }
            }

            fn nested_inner_break() -> Int {
                var outer = 0
                while true {
                    outer += 1
                    var inner = 0
                    while true {
                        inner += 1
                        if inner == 3 {
                            break
                        }
                    }
                    if outer == 2 {
                        return outer * 100 + inner
                    }
                }
            }

            fn cond_break(flag: Bool) -> Int {
                while true {
                    if flag {
                        break
                    }
                    return 42
                }
                return 99
            }

            fn exhaustive_if(x: Int) -> Int {
                if x > 0 {
                    return 1
                } else {
                    return -1
                }
            }

            fn short_circuit_diverge(flag: Bool) -> Int {
                let _ = flag && ({ return 77 })
                return 88
            }

            fn main() {
                println(exact())
                println(count_to_five())
                println(nested_inner_break())
                println(cond_break(false))
                println(cond_break(true))
                println(exhaustive_if(5))
                println(exhaustive_if(-2))
                println(short_circuit_diverge(true))
                println(short_circuit_diverge(false))
            }
        "#;
        assert_vm_matches_aot(
            "issue2_loops",
            src,
            "9\n50\n203\n42\n99\n1\n-1\n77\n88\n",
        );

        // 2. Genuine fallthrough negative control must produce a clear diagnostic (not Cranelift IR verify error)
        let bad_src = "fn bad(flag: Bool) -> Int {\n    while true {\n        if flag { break }\n        return 1\n    }\n}\nfn main() { println(bad(true)) }\n";
        let (prog, pdiags) = parse(bad_src);
        assert!(pdiags.is_empty());
        let err = compile_to_object(&prog).unwrap_err();
        assert!(
            err.iter().any(|d| d.message.contains("fall through")),
            "expected explicit fallthrough diagnostic, got: {err:?}"
        );
    }

    #[test]
    fn issue_18_void_discarded_call_matches_vm_and_aot() {
        let src = r#"
            fn calculate() => 42
            fn process() -> Void {
                calculate()
            }
            fn implicit_void() {
                calculate()
            }
            fn main() {
                process()
                implicit_void()
                println(calculate())
            }
        "#;
        assert_vm_matches_aot("issue18_void_discard", src, "42\n");
    }
}
