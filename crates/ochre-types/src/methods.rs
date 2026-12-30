use super::{Diagnostic, Expr, Span, Type, TypeChecker};

impl Type {
    /// Built-in method names and explicit argument counts shared with the offline guide.
    pub fn value_methods(&self) -> &'static [(&'static str, usize)] {
        use Type::*;
        match self {
            Str => &[
                ("trim", 0),
                ("lower", 0),
                ("upper", 0),
                ("len", 0),
                ("is_empty", 0),
                ("contains", 1),
                ("split", 1),
                ("starts_with", 1),
                ("ends_with", 1),
                ("strip_prefix", 1),
                ("strip_suffix", 1),
                ("split_once", 1),
                ("replace", 2),
                ("slice", 2),
            ],
            List(_) => &[
                ("first", 0),
                ("last", 0),
                ("sum", 0),
                ("min", 0),
                ("max", 0),
                ("reverse", 0),
                ("sort", 0),
                ("unique", 0),
                ("len", 0),
                ("is_empty", 0),
                ("push", 1),
                ("contains", 1),
                ("map", 1),
                ("filter", 1),
                ("find", 1),
                ("any", 1),
                ("all", 1),
                ("join", 1),
                ("reduce", 2),
            ],
            Map(_, _) => &[("len", 0), ("is_empty", 0), ("contains", 1)],
            _ => &[],
        }
    }
}

impl TypeChecker {
    pub(super) fn check_value_method(
        &mut self,
        receiver: &Type,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Type {
        use Type::*;
        let methods = receiver.value_methods();
        let Some(&(_, arity)) = methods.iter().find(|(method, _)| *method == name) else {
            let hint = super::spelling_hint(name, methods.iter().map(|(method, _)| *method));
            let guide = if matches!(receiver, Str) {
                "see `ochre guide strings`"
            } else {
                "see `ochre guide collections`"
            };
            self.diagnostics.push(super::name_error(
                format!("`{receiver}` has no method `{name}`"),
                span,
                "E0205",
                hint,
                guide,
            ));
            return Error;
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
                    self.check_method_arg(name, arg, if name == "slice" { &Int } else { &Str });
                }
                match name {
                    "len" => Int,
                    "is_empty" | "contains" | "starts_with" | "ends_with" => Bool,
                    "strip_prefix" | "strip_suffix" => Option(Box::new(Str)),
                    "split" | "split_once" => List(Box::new(Str)),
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
                "join" => {
                    self.check_method_arg(name, &args[0], &Str);
                    if self.unify(elem, &Str).is_err() {
                        self.diagnostics.push(
                            Diagnostic::error(
                                format!("`join` expects `List<Str>`, found `{receiver}`"),
                                span,
                            )
                            .with_code("E0207")
                            .with_help("convert each element to Str before joining"),
                        );
                        return Error;
                    }
                    Str
                }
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
            self.diagnostics.push(Self::argument_error(
                format!("method `{name}` expects `{expected}`, found `{found}`"),
                arg.span,
                expected,
                &self.resolve(&found),
            ));
        }
    }
}
