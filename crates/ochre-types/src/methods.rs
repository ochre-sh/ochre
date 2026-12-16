use super::{Diagnostic, Expr, Span, Type, TypeChecker};

impl TypeChecker {
    pub(super) fn check_value_method(
        &mut self,
        receiver: &Type,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Type {
        use Type::*;
        let arity = match (receiver, name) {
            (Str, "trim" | "lower" | "upper" | "len" | "is_empty") => 0,
            (Str, "contains" | "split") => 1,
            (Str, "replace") => 2,
            _ => {
                self.diagnostics.push(Diagnostic::error(
                    format!("`{receiver}` has no method `{name}`"),
                    span,
                ));
                return Error;
            }
        };
        if args.len() != arity {
            self.diagnostics.push(Diagnostic::error(
                format!(
                    "method `{name}` expects {arity} argument(s), found {}",
                    args.len()
                ),
                span,
            ));
            return Error;
        }
        match receiver {
            Str => {
                for arg in args {
                    self.check_method_arg(name, arg, &Str);
                }
                match name {
                    "len" => Int,
                    "is_empty" | "contains" => Bool,
                    "split" => List(Box::new(Str)),
                    _ => Str,
                }
            }
            _ => unreachable!("validated receiver"),
        }
    }

    fn check_method_arg(&mut self, name: &str, arg: &Expr, expected: &Type) {
        let found = self.check_expr(arg);
        if self.unify(expected, &found).is_err() {
            self.diagnostics.push(Diagnostic::error(
                format!("method `{name}` expects `{expected}`, found `{found}`"),
                arg.span,
            ));
        }
    }
}
