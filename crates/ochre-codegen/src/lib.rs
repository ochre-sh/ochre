use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    types, AbiParam, Block as ClifBlock, InstBuilder, Signature, Type as ClifType, UserFuncName,
    Value as ClifValue,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use ochre_diagnostics::{Diagnostic, Span};
use ochre_syntax::ast::*;
use std::collections::HashMap;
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
}

struct LoopBlocks {
    continue_block: ClifBlock,
    break_block: ClifBlock,
}

struct FnLowerer<'a, 'b> {
    builder: FunctionBuilder<'a>,
    module: &'b mut ObjectModule,
    ptr_ty: ClifType,
    funcs: &'b HashMap<String, FnSigInfo>,
    rt: &'b RuntimeFns,
    str_counter: &'b mut usize,
    next_var: usize,
    vars: HashMap<String, (Variable, NativeTy)>,
    loops: Vec<LoopBlocks>,
    terminated: bool,
}

impl<'a, 'b> FnLowerer<'a, 'b> {
    fn alloc_var(&mut self, ty: ClifType) -> Variable {
        let v = Variable::from_u32(self.next_var as u32);
        self.next_var += 1;
        self.builder.declare_var(v, ty);
        v
    }
    fn lower_block(&mut self, block: &Block) -> Result<(Option<ClifValue>, NativeTy), Diagnostic> {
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
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), Diagnostic> {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                let (val, ty) = self.lower_expr(value)?;
                if let (Some(v), Some(cty)) = (val, ty.to_clif(self.ptr_ty)) {
                    let var = self.alloc_var(cty);
                    self.builder.def_var(var, v);
                    self.vars.insert(name.clone(), (var, ty));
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
                let &(var, ty) = self
                    .vars
                    .get(name)
                    .ok_or_else(|| Diagnostic::error(format!("undefined variable `{name}`"), *span))?;
                let (rhs_opt, _) = self.lower_expr(value)?;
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
                        (NativeTy::Int, AssignOp::DivAssign) => self.builder.ins().sdiv(cur, rhs),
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

                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(header);

                let (cval, _) = self.lower_expr(cond)?;
                let cv = cval.ok_or_else(|| {
                    Diagnostic::error("`while` condition produced Void", cond.span)
                })?;
                self.builder
                    .ins()
                    .brif(cv, body_block, &[], exit_block, &[]);

                self.builder.switch_to_block(body_block);
                self.builder.seal_block(body_block);
                self.loops.push(LoopBlocks {
                    continue_block: header,
                    break_block: exit_block,
                });
                self.terminated = false;
                self.lower_block(body)?;
                self.loops.pop();
                if !self.terminated {
                    self.builder.ins().jump(header, &[]);
                }

                self.builder.seal_block(header);
                self.builder.switch_to_block(exit_block);
                self.builder.seal_block(exit_block);
                self.terminated = false;
                Ok(())
            }
            StmtKind::For { var, iter, body } => {
                let ExprKind::Range { start, end } = &iter.kind else {
                    return Err(Diagnostic::error(
                        "native `ochre build` currently supports `for x in start..end` ranges only",
                        iter.span,
                    )
                    .with_help("run this program with `ochre <file.och>` (VM mode)"));
                };
                let (s_val, _) = self.lower_expr(start)?;
                let (e_val, _) = self.lower_expr(end)?;
                let sv = s_val.ok_or_else(|| Diagnostic::error("invalid range start", start.span))?;
                let ev = e_val.ok_or_else(|| Diagnostic::error("invalid range end", end.span))?;

                let idx_var = self.alloc_var(types::I64);
                self.builder.def_var(idx_var, sv);
                let end_var = self.alloc_var(types::I64);
                self.builder.def_var(end_var, ev);
                let prev_binding = self.vars.insert(var.clone(), (idx_var, NativeTy::Int));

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
                self.loops.push(LoopBlocks {
                    continue_block: step_block,
                    break_block: exit_block,
                });
                self.terminated = false;
                self.lower_block(body)?;
                self.loops.pop();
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

                if let Some(prev) = prev_binding {
                    self.vars.insert(var.clone(), prev);
                } else {
                    self.vars.remove(var);
                }
                Ok(())
            }
            StmtKind::Break => {
                let target = self
                    .loops
                    .last()
                    .ok_or_else(|| Diagnostic::error("`break` outside loop", stmt.span))?
                    .break_block;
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
                let &(var, ty) = self.vars.get(name).ok_or_else(|| {
                    Diagnostic::error(format!("undefined local `{name}`"), expr.span)
                })?;
                Ok((Some(self.builder.use_var(var)), ty))
            }
            ExprKind::Unary { op, expr: inner } => {
                let (vopt, ty) = self.lower_expr(inner)?;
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
                    if rt != NativeTy::Bool {
                        return Err(Diagnostic::error(
                            "logical operator expects `Bool`",
                            right.span,
                        ));
                    }
                    if !self.terminated {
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
                let (rv, _rt) = self.lower_expr(right)?;
                let l = lv.ok_or_else(|| Diagnostic::error("binary op on Void", left.span))?;
                let r = rv.ok_or_else(|| Diagnostic::error("binary op on Void", right.span))?;

                match lt {
                    NativeTy::Int => {
                        let (val, out_ty) = match op {
                            BinaryOp::Add => (self.builder.ins().iadd(l, r), NativeTy::Int),
                            BinaryOp::Sub => (self.builder.ins().isub(l, r), NativeTy::Int),
                            BinaryOp::Mul => (self.builder.ins().imul(l, r), NativeTy::Int),
                            BinaryOp::Div => (self.builder.ins().sdiv(l, r), NativeTy::Int),
                            BinaryOp::Mod => (self.builder.ins().srem(l, r), NativeTy::Int),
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

                if name == "print" || name == "println" {
                    let is_ln = name == "println";
                    if let Some(arg) = args.first() {
                        let (vopt, ty) = self.lower_expr(arg)?;
                        let v = vopt.ok_or_else(|| {
                            Diagnostic::error("cannot print Void in native build", arg.span)
                        })?;
                        let rt_id = match (ty, is_ln) {
                            (NativeTy::Int, false) => self.rt.print_int,
                            (NativeTy::Int, true) => self.rt.println_int,
                            (NativeTy::Float, false) => self.rt.print_float,
                            (NativeTy::Float, true) => self.rt.println_float,
                            (NativeTy::Bool, false) => self.rt.print_bool,
                            (NativeTy::Bool, true) => self.rt.println_bool,
                            (NativeTy::Str, false) => self.rt.print_str,
                            (NativeTy::Str, true) => self.rt.println_str,
                            (NativeTy::Void, _) => {
                                return Err(Diagnostic::error("cannot print Void", arg.span))
                            }
                        };
                        let fref = self.module.declare_func_in_func(rt_id, self.builder.func);
                        self.builder.ins().call(fref, &[v]);
                    }
                    return Ok((None, NativeTy::Void));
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

                let has_value = else_branch.is_some()
                    && then_ty != NativeTy::Void
                    && then_val.is_some();
                if has_value {
                    if let Some(cty) = then_ty.to_clif(self.ptr_ty) {
                        self.builder.append_block_param(merge_blk, cty);
                    }
                }
                if !then_term {
                    if has_value {
                        self.builder.ins().jump(merge_blk, &[then_val.unwrap()]);
                    } else {
                        self.builder.ins().jump(merge_blk, &[]);
                    }
                }

                // Else branch
                self.builder.switch_to_block(else_blk);
                self.builder.seal_block(else_blk);
                self.terminated = false;
                let else_val = if let Some(eb) = else_branch {
                    self.lower_expr(eb)?.0
                } else {
                    None
                };
                let else_term = self.terminated;
                if !else_term {
                    if has_value {
                        self.builder.ins().jump(merge_blk, &[else_val.unwrap()]);
                    } else {
                        self.builder.ins().jump(merge_blk, &[]);
                    }
                }

                self.builder.switch_to_block(merge_blk);
                self.builder.seal_block(merge_blk);
                self.terminated = then_term && else_term;

                if has_value {
                    let param = self.builder.block_params(merge_blk)[0];
                    Ok((Some(param), then_ty))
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

fn resolve_native_ty(ty: Option<&TypeExpr>) -> Result<NativeTy, Diagnostic> {
    let Some(t) = ty else {
        return Ok(NativeTy::Void);
    };
    match &t.kind {
        TypeExprKind::Named(n) => match n.as_str() {
            "Int" => Ok(NativeTy::Int),
            "Float" => Ok(NativeTy::Float),
            "Bool" => Ok(NativeTy::Bool),
            "Str" => Ok(NativeTy::Str),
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

    // Declare C runtime print helpers
    let mut decl_rt = |name: &str, param_ty: ClifType| -> Result<FuncId, Vec<Diagnostic>> {
        let mut sig = Signature::new(call_conv);
        sig.params.push(AbiParam::new(param_ty));
        module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| vec![Diagnostic::error(e.to_string(), Span::default())])
    };
    let rt = RuntimeFns {
        print_int: decl_rt("ochre_print_int", types::I64)?,
        println_int: decl_rt("ochre_println_int", types::I64)?,
        print_float: decl_rt("ochre_print_float", types::F64)?,
        println_float: decl_rt("ochre_println_float", types::F64)?,
        print_bool: decl_rt("ochre_print_bool", types::I8)?,
        println_bool: decl_rt("ochre_println_bool", types::I8)?,
        print_str: decl_rt("ochre_print_str", ptr_ty)?,
        println_str: decl_rt("ochre_println_str", ptr_ty)?,
    };

    // Pass 1: declare all Ochre functions
    let mut funcs: HashMap<String, FnSigInfo> = HashMap::new();
    let mut fn_defs: Vec<&FnDef> = Vec::new();
    for item in &program.items {
        if let Item::Fn(f) = item {
            fn_defs.push(f);
            let mut param_tys = Vec::with_capacity(f.params.len());
            let mut sig = Signature::new(call_conv);
            for p in &f.params {
                let nt = resolve_native_ty(Some(&p.ty)).map_err(|d| vec![d])?;
                param_tys.push(nt);
                if let Some(ct) = nt.to_clif(ptr_ty) {
                    sig.params.push(AbiParam::new(ct));
                }
            }
            let ret_ty = resolve_native_ty(f.return_type.as_ref()).map_err(|d| vec![d])?;
            if let Some(ct) = ret_ty.to_clif(ptr_ty) {
                sig.returns.push(AbiParam::new(ct));
            }
            let symbol_name = if f.name == "main" {
                "ochre_main".to_string()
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
    }

    if !funcs.contains_key("main") {
        return Err(vec![Diagnostic::error(
            "`ochre build` requires a `fn main()` entry point",
            Span::default(),
        )]);
    }

    // Pass 2: lower each function body to Cranelift IR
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

            let mut vars = HashMap::new();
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
                    vars.insert(p.name.clone(), (var, pt));
                }
            }

            let mut lowerer = FnLowerer {
                builder,
                module: &mut module,
                ptr_ty,
                funcs: &funcs,
                rt: &rt,
                str_counter: &mut str_counter,
                next_var,
                vars,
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
                } else {
                    lowerer.builder.ins().return_(&[]);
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

    let product = module.finish();
    product
        .emit()
        .map_err(|e| vec![Diagnostic::error(format!("object emit error: {e}"), Span::default())])
}

const OCHRE_RUNTIME_C: &str = r#"
#include <stdio.h>
#include <stdint.h>

extern void ochre_main(void);

void ochre_print_int(int64_t v) { printf("%lld", (long long)v); }
void ochre_println_int(int64_t v) { printf("%lld\n", (long long)v); }
void ochre_print_float(double v) { printf("%g", v); }
void ochre_println_float(double v) { printf("%g\n", v); }
void ochre_print_bool(int8_t v) { printf("%s", v ? "true" : "false"); }
void ochre_println_bool(int8_t v) { printf("%s\n", v ? "true" : "false"); }
void ochre_print_str(const char* s) { printf("%s", s); }
void ochre_println_str(const char* s) { printf("%s\n", s); }

int main(void) {
    ochre_main();
    return 0;
}
"#;

/// Compile an Ochre `Program` and link it into a standalone native executable using `cc`.
pub fn build_executable(program: &Program, output_path: &Path) -> Result<(), Vec<Diagnostic>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static BUILD_SEQ: AtomicU64 = AtomicU64::new(0);

    let obj_bytes = compile_to_object(program)?;

    let tmp_dir = std::env::temp_dir();
    let pid = std::process::id();
    let seq = BUILD_SEQ.fetch_add(1, Ordering::Relaxed);
    let obj_path = tmp_dir.join(format!("ochre_build_{pid}_{seq}.o"));
    let rt_path = tmp_dir.join(format!("ochre_rt_{pid}_{seq}.c"));

    std::fs::write(&obj_path, &obj_bytes)
        .map_err(|e| vec![Diagnostic::error(format!("failed to write object file: {e}"), Span::default())])?;
    std::fs::write(&rt_path, OCHRE_RUNTIME_C)
        .map_err(|e| vec![Diagnostic::error(format!("failed to write runtime shim: {e}"), Span::default())])?;

    let status = Command::new("cc")
        .arg("-O2")
        .arg(&obj_path)
        .arg(&rt_path)
        .arg("-o")
        .arg(output_path)
        .status();

    let _ = std::fs::remove_file(&obj_path);
    let _ = std::fs::remove_file(&rt_path);

    match status {
        Ok(s) if s.success() => Ok(()),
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
}
