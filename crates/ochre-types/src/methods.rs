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
            (
                List(_),
                "first" | "last" | "sum" | "min" | "max" | "reverse" | "sort" | "unique" | "len"
                | "is_empty",
            ) => 0,
            (List(_), "push" | "contains" | "map" | "filter" | "find" | "any" | "all") => 1,
            (List(_), "reduce") => 2,
            (Map(_, _), "len" | "is_empty") => 0,
            (Map(_, _), "contains") => 1,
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
            Map(key, _) => match name {
                "len" => Int,
                "contains" => {
                    self.check_method_arg(name, &args[0], key);
                    Bool
                }
                _ => Bool,
            },
            List(elem) => match name {
                "len" => Int,
                "is_empty" => Bool,
                "first" | "last" => Option(elem.clone()),
                "contains" | "push" => {
                    self.check_method_arg(name, &args[0], elem);
                    if name == "push" {
                        self.resolve(receiver)
                    } else {
                        Bool
                    }
                }
                "reverse" | "unique" => receiver.clone(),
                "sum" if **elem == Int => Int,
                "sum" if **elem == Float => {
                    self.float_sums.insert((span.file_id, span.start, span.end));
                    Float
                }
                "sum" => {
                    self.diagnostics.push(Diagnostic::error(
                        format!("`sum` needs a list of Int or Float, found `{receiver}`"),
                        span,
                    ));
                    Error
                }
                "min" | "max" | "sort" => {
                    if !matches!(**elem, Int | Float | Str) {
                        self.diagnostics.push(Diagnostic::error(
                            format!(
                                "`{name}` needs a list of Int, Float or Str, found `{receiver}`"
                            ),
                            span,
                        ));
                        return Error;
                    }
                    if name == "sort" {
                        receiver.clone()
                    } else {
                        Option(elem.clone())
                    }
                }
                "reduce" => {
                    let initial = self.check_expr(&args[0]);
                    let result =
                        self.check_callable_arg(&args[1], &[initial.clone(), *elem.clone()], name);
                    if let Some(ret) = result {
                        if self.unify(&ret, &initial).is_err() {
                            self.diagnostics.push(Diagnostic::error(
                                format!("`reduce` callback must return `{initial}`, found `{ret}`"),
                                args[1].span,
                            ));
                        }
                    }
                    self.resolve(&initial)
                }
                "map" | "filter" | "any" | "all" | "find" => {
                    let ret = self
                        .check_callable_arg(&args[0], std::slice::from_ref(elem.as_ref()), name)
                        .unwrap_or(Error);
                    if name == "map" {
                        return List(Box::new(ret));
                    }
                    if self.unify(&ret, &Bool).is_err() {
                        self.diagnostics.push(Diagnostic::error(
                            format!("`{name}` predicate must return Bool, found `{ret}`"),
                            args[0].span,
                        ));
                    }
                    match name {
                        "filter" => receiver.clone(),
                        "find" => Option(elem.clone()),
                        _ => Bool,
                    }
                }
                _ => unreachable!("validated list method"),
            },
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
