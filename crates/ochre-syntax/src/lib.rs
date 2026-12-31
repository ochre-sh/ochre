pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod token;

use ast::Program;
pub use fmt::{format_program, format_program_with_comments};
use lexer::Lexer;
use ochre_diagnostics::Diagnostic;
use parser::Parser;
pub use token::Comment;

/// Lex and parse Ochre source code into an AST + diagnostics.
pub fn parse(source: &str) -> (Program, Vec<Diagnostic>) {
    parse_with_file(source, 0)
}

/// Lex and parse Ochre source code tagged with `file_id` into an AST + diagnostics.
pub fn parse_with_file(source: &str, file_id: u32) -> (Program, Vec<Diagnostic>) {
    let (tokens, mut diags) = Lexer::with_file(source, file_id).tokenize();
    let (program, mut parse_diags) = Parser::new(tokens).parse_program();
    diags.append(&mut parse_diags);
    (program, diags)
}

/// Lex and parse Ochre source code into an AST, preserved comments, and diagnostics.
pub fn parse_with_comments(source: &str) -> (Program, Vec<Comment>, Vec<Diagnostic>) {
    let (tokens, comments, mut diags) = Lexer::new(source).tokenize_with_comments();
    let (program, mut parse_diags) = Parser::new(tokens).parse_program();
    diags.append(&mut parse_diags);
    (program, comments, diags)
}

/// Format Ochre source code while preserving comments, raw strings, and semantics.
pub fn format_source(source: &str) -> Result<String, Vec<Diagnostic>> {
    let (program, comments, diags) = parse_with_comments(source);
    if !diags.is_empty() {
        return Err(diags);
    }
    Ok(format_program_with_comments(source, &program, &comments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_dot_continues_a_chain_and_keeps_comments() {
        let src = "let n = [1, 2]\n.map(x => x + 1) // next\n.filter(x => x > 2)\n[3]";
        let formatted = format_source(src).unwrap();
        assert!(formatted.contains("    .map(x => x + 1) // next\n    .filter"));
        assert_eq!(parse(&formatted).0.items.len(), 2);
        assert_eq!(format_source(&formatted).unwrap(), formatted);
    }

    #[test]
    fn preserves_initializer_spelling() {
        let formatted = format_source("Point{x,y:y,}").unwrap();
        assert_eq!(formatted.trim(), "Point { x, y: y }");
        assert_eq!(format_source(&formatted).unwrap(), formatted);
    }

    #[test]
    fn preserves_parameter_spelling_in_grouped_header_closures() {
        for param in ["x", "(x)", "(x: Int)"] {
            let header = format!("match ({param} => Item {{ n: 1 }})");
            let formatted = format_source(&format!("{header} {{ _ => 0 }}")).unwrap();
            assert!(formatted.starts_with(&header), "{formatted}");
            assert_eq!(format_source(&formatted).unwrap(), formatted);
        }
    }

    #[test]
    fn parses_interpolated_string_and_struct() {
        let src = r#"
            struct User { name: Str, age: Int }
            fn main() {
                let u = User { name: "Ada", age: 28 }
                println("Hi {u.name}, next year {u.age + 1}")
            }
        "#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert_eq!(prog.items.len(), 2);
    }

    #[test]
    fn parses_option_result_types() {
        let src = r#"
            fn div(a: Float, b: Float) -> Float!Str {
                if b == 0.0 { return Err("zero") }
                return Ok(a / b)
            }
            fn find(x: Int) -> Int? {
                return Some(x)
            }
        "#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert_eq!(prog.items.len(), 2);
    }

    #[test]
    fn parses_import_impl_and_ts_closures() {
        let src = r#"
            import "./math.och"
            struct Point { x: Int, y: Int }
            impl Point {
                fn sum(self) -> Int {
                    return self.x + self.y
                }
            }
            fn main() {
                let double = (x: Int) => x * 2
                let add = (a, b) => { a + b }
                let zero = () => 0
                println(double(add(1, zero())))
            }
        "#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert_eq!(prog.items.len(), 4);
    }

    #[test]
    fn formatter_preserves_raw_strings_and_escapes_braces() {
        let src = r#"fn main() {
    let raw = '{"a": 1, "b": "{x}"}'
    let esc = "\{literal\}"
    let interp = "hello \{world\} {1 + 2}"
    println(raw)
    println(esc)
    println(interp)
}
"#;
        let once = format_source(src).expect("format_source should succeed");
        assert!(once.contains(r#"'{"a": 1, "b": "{x}"}'"#), "raw string lost:\n{once}");
        assert!(once.contains(r#""\{literal\}""#), "escaped braces lost:\n{once}");
        assert!(
            once.contains(r#""hello \{world\} {1 + 2}""#),
            "interpolated literal braces lost:\n{once}"
        );
        // Must reparse cleanly with zero diagnostics
        let (_prog, diags) = parse(&once);
        assert!(diags.is_empty(), "formatted output failed to reparse: {diags:?}\n{once}");
        // Must be idempotent
        let twice = format_source(&once).expect("second format_source should succeed");
        assert_eq!(once, twice, "formatter is not idempotent");
    }

    #[test]
    fn formatter_preserves_comments_and_is_idempotent() {
        let src = r#"// top file comment
/* block comment */
struct Point {
    // field comment
    x: Int, // inline field comment
    y: Int,
}

// function comment
fn main() {
    // leading statement comment
    let a = (1 + 2) * 3 // inline stmt comment
    let b = 10 - (4 - 1)
    /* inner block comment */
    println(a + b)
    // trailing block comment
}
// trailing file comment
"#;
        let once = format_source(src).expect("format_source should succeed");
        for expected in [
            "// top file comment",
            "/* block comment */",
            "// field comment",
            "// inline field comment",
            "// function comment",
            "// leading statement comment",
            "// inline stmt comment",
            "/* inner block comment */",
            "// trailing block comment",
            "// trailing file comment",
            "(1 + 2) * 3",
            "10 - (4 - 1)",
        ] {
            assert!(
                once.contains(expected),
                "expected `{expected}` to be preserved in:\n{once}"
            );
        }
        let (_prog, diags) = parse(&once);
        assert!(diags.is_empty(), "formatted output failed to reparse: {diags:?}\n{once}");
        let twice = format_source(&once).expect("second format_source should succeed");
        assert_eq!(once, twice, "formatter with comments is not idempotent");
    }

    /// Normalize all spans to `Span::default()` so AST structure can be compared directly.
    fn strip_spans_program(p: &Program) -> Program {
        use ast::*;
        fn norm_span() -> ochre_diagnostics::Span {
            ochre_diagnostics::Span::default()
        }
        fn norm_type(t: &TypeExpr) -> TypeExpr {
            TypeExpr {
                kind: match &t.kind {
                    TypeExprKind::Named(n) => TypeExprKind::Named(n.clone()),
                    TypeExprKind::Qualified { module, name } => TypeExprKind::Qualified {
                        module: module.clone(),
                        name: name.clone(),
                    },
                    TypeExprKind::List(i) => TypeExprKind::List(Box::new(norm_type(i))),
                    TypeExprKind::Map(k, v) => {
                        TypeExprKind::Map(Box::new(norm_type(k)), Box::new(norm_type(v)))
                    }
                    TypeExprKind::Option(i) => TypeExprKind::Option(Box::new(norm_type(i))),
                    TypeExprKind::Result(o, e) => {
                        TypeExprKind::Result(Box::new(norm_type(o)), Box::new(norm_type(e)))
                    }
                    TypeExprKind::Task(i) => TypeExprKind::Task(Box::new(norm_type(i))),
                    TypeExprKind::Channel(i) => TypeExprKind::Channel(Box::new(norm_type(i))),
                },
                span: norm_span(),
            }
        }
        fn norm_pat(p: &Pattern) -> Pattern {
            Pattern {
                kind: p.kind.clone(),
                span: norm_span(),
            }
        }
        fn norm_expr(e: &Expr) -> Expr {
            Expr {
                kind: match &e.kind {
                    ExprKind::Int(v) => ExprKind::Int(*v),
                    ExprKind::Float(v) => ExprKind::Float(*v),
                    ExprKind::Bool(b) => ExprKind::Bool(*b),
                    ExprKind::Str(s) => ExprKind::Str(s.clone()),
                    ExprKind::RawStr(s) => ExprKind::RawStr(s.clone()),
                    ExprKind::InterpolatedStr(ps) => ExprKind::InterpolatedStr(
                        ps.iter()
                            .map(|p| match p {
                                InterpPart::Literal(s) => InterpPart::Literal(s.clone()),
                                InterpPart::Expr(ex) => InterpPart::Expr(norm_expr(ex)),
                            })
                            .collect(),
                    ),
                    ExprKind::Ident(n) => ExprKind::Ident(n.clone()),
                    ExprKind::List(es) => ExprKind::List(es.iter().map(norm_expr).collect()),
                    ExprKind::Map(es) => ExprKind::Map(
                        es.iter()
                            .map(|(k, v)| (norm_expr(k), norm_expr(v)))
                            .collect(),
                    ),
                    ExprKind::Unary { op, expr } => ExprKind::Unary {
                        op: *op,
                        expr: Box::new(norm_expr(expr)),
                    },
                    ExprKind::Binary { op, left, right } => ExprKind::Binary {
                        op: *op,
                        left: Box::new(norm_expr(left)),
                        right: Box::new(norm_expr(right)),
                    },
                    ExprKind::Call { callee, args } => ExprKind::Call {
                        callee: Box::new(norm_expr(callee)),
                        args: args.iter().map(norm_expr).collect(),
                    },
                    ExprKind::Field { object, field } => ExprKind::Field {
                        object: Box::new(norm_expr(object)),
                        field: field.clone(),
                    },
                    ExprKind::Index { object, index } => ExprKind::Index {
                        object: Box::new(norm_expr(object)),
                        index: Box::new(norm_expr(index)),
                    },
                    ExprKind::StructLit { name, fields } => ExprKind::StructLit {
                        name: name.clone(),
                        fields: fields
                            .iter()
                            .map(|field| FieldInit {
                                name: field.name.clone(),
                                name_span: norm_span(),
                                value: norm_expr(&field.value),
                                shorthand: field.shorthand,
                            })
                            .collect(),
                    },
                    ExprKind::EnumLit {
                        enum_name,
                        variant,
                        args,
                    } => ExprKind::EnumLit {
                        enum_name: enum_name.clone(),
                        variant: variant.clone(),
                        args: args.iter().map(norm_expr).collect(),
                    },
                    ExprKind::Some(i) => ExprKind::Some(Box::new(norm_expr(i))),
                    ExprKind::None => ExprKind::None,
                    ExprKind::Ok(i) => ExprKind::Ok(Box::new(norm_expr(i))),
                    ExprKind::Err(i) => ExprKind::Err(Box::new(norm_expr(i))),
                    ExprKind::Try(i) => ExprKind::Try(Box::new(norm_expr(i))),
                    ExprKind::Coalesce { left, right } => ExprKind::Coalesce {
                        left: Box::new(norm_expr(left)),
                        right: Box::new(norm_expr(right)),
                    },
                    ExprKind::Range { start, end } => ExprKind::Range {
                        start: Box::new(norm_expr(start)),
                        end: Box::new(norm_expr(end)),
                    },
                    ExprKind::If {
                        cond,
                        then_branch,
                        else_branch,
                    } => ExprKind::If {
                        cond: Box::new(norm_expr(cond)),
                        then_branch: norm_block(then_branch),
                        else_branch: else_branch.as_deref().map(|b| Box::new(norm_expr(b))),
                    },
                    ExprKind::Match { scrutinee, arms } => ExprKind::Match {
                        scrutinee: Box::new(norm_expr(scrutinee)),
                        arms: arms
                            .iter()
                            .map(|a| MatchArm {
                                pattern: norm_pat(&a.pattern),
                                body: norm_expr(&a.body),
                                span: norm_span(),
                            })
                            .collect(),
                    },
                    ExprKind::Spawn(b) => ExprKind::Spawn(norm_block(b)),
                    ExprKind::Closure {
                        params,
                        return_type,
                        body,
                    } => ExprKind::Closure {
                        params: params
                            .iter()
                            .map(|p| ClosureParam {
                                name: p.name.clone(),
                                ty: p.ty.as_ref().map(norm_type),
                                span: norm_span(),
                            })
                            .collect(),
                        return_type: return_type.as_ref().map(norm_type),
                        body: Box::new(norm_expr(body)),
                    },
                    ExprKind::Block(b) => ExprKind::Block(norm_block(b)),
                },
                span: norm_span(),
            }
        }
        fn norm_stmt(s: &Stmt) -> Stmt {
            Stmt {
                kind: match &s.kind {
                    StmtKind::Let {
                        name,
                        mutable,
                        ty,
                        value,
                    } => StmtKind::Let {
                        name: name.clone(),
                        mutable: *mutable,
                        ty: ty.as_ref().map(norm_type),
                        value: norm_expr(value),
                    },
                    StmtKind::Assign { target, op, value } => StmtKind::Assign {
                        target: match target {
                            AssignTarget::Ident(n, _) => {
                                AssignTarget::Ident(n.clone(), norm_span())
                            }
                            AssignTarget::Field { object, field, .. } => AssignTarget::Field {
                                object: Box::new(norm_expr(object)),
                                field: field.clone(),
                                span: norm_span(),
                            },
                            AssignTarget::Index { object, index, .. } => AssignTarget::Index {
                                object: Box::new(norm_expr(object)),
                                index: Box::new(norm_expr(index)),
                                span: norm_span(),
                            },
                        },
                        op: *op,
                        value: norm_expr(value),
                    },
                    StmtKind::Return(e) => StmtKind::Return(e.as_ref().map(norm_expr)),
                    StmtKind::While { cond, body } => StmtKind::While {
                        cond: norm_expr(cond),
                        body: norm_block(body),
                    },
                    StmtKind::For { index, var, iter, body } => StmtKind::For {
                        index: index.clone(),
                        var: var.clone(),
                        iter: norm_expr(iter),
                        body: norm_block(body),
                    },
                    StmtKind::Break => StmtKind::Break,
                    StmtKind::Continue => StmtKind::Continue,
                    StmtKind::Expr(e) => StmtKind::Expr(norm_expr(e)),
                },
                span: norm_span(),
            }
        }
        fn norm_block(b: &Block) -> Block {
            Block {
                stmts: b.stmts.iter().map(norm_stmt).collect(),
                tail: b.tail.as_deref().map(|t| Box::new(norm_expr(t))),
                span: norm_span(),
            }
        }
        fn norm_fn(f: &FnDef) -> FnDef {
            FnDef {
                exported: f.exported,
                test_label: f.test_label.clone(),
                expression_body: f.expression_body,
                name: f.name.clone(),
                name_span: norm_span(),
                params: f
                    .params
                    .iter()
                    .map(|p| Param {
                        name: p.name.clone(),
                        ty: norm_type(&p.ty),
                        span: norm_span(),
                    })
                    .collect(),
                return_type: f.return_type.as_ref().map(norm_type),
                body: norm_block(&f.body),
                span: norm_span(),
            }
        }
        Program {
            items: p
                .items
                .iter()
                .map(|i| match i {
                    Item::Import { path, alias, names, .. } => Item::Import {
                        alias:alias.clone(), names:names.clone(),
                        path: path.clone(),
                        span: norm_span(),
                    },
                    Item::Fn(f) => Item::Fn(norm_fn(f)),
                    Item::Struct(s) => Item::Struct(StructDef {
                        exported:s.exported,
                        name: s.name.clone(),
                        name_span: norm_span(),
                        fields: s
                            .fields
                            .iter()
                            .map(|f| FieldDef {
                                default: f.default.as_ref().map(norm_expr),
                                name: f.name.clone(),
                                ty: norm_type(&f.ty),
                                span: norm_span(),
                            })
                            .collect(),
                        span: norm_span(),
                    }),
                    Item::Enum(e) => Item::Enum(EnumDef {
                        exported:e.exported,
                        name: e.name.clone(),
                        name_span: norm_span(),
                        variants: e
                            .variants
                            .iter()
                            .map(|v| VariantDef {
                                name: v.name.clone(),
                                fields: v.fields.iter().map(norm_type).collect(),
                                span: norm_span(),
                            })
                            .collect(),
                        span: norm_span(),
                    }),
                    Item::Impl(imp) => Item::Impl(ImplBlock {
                        target: imp.target.clone(),
                        methods: imp.methods.iter().map(norm_fn).collect(),
                        span: norm_span(),
                    }),
                    Item::Stmt(s) => Item::Stmt(norm_stmt(s)),
                })
                .collect(),
        }
    }

    #[test]
    fn formatter_preserves_precedence_ast_and_idempotence_d5() {
        let cases = [
            "println(Some(1) ?? (Some(2) ?? 0))\n",
            "println((Some(1) ?? 2) == 1)\n",
            "println(1.0 + (2.0 + 3.0))\n",
            "println((1 + 2) * (3 + 4))\n",
            "println(10 - (4 - 1))\n",
            "println(!(true && false))\n",
            "println(-(1 + 2))\n",
            "println((1 < 2) == (3 < 4))\n",
            "println((true || false) && true)\n",
            "println(((x: Int) => x + 1)(41))\n",
            "println((0..5))\n",
            "println(-9223372036854775808)\n",
            // A bare struct literal's opening brace would start the control-flow body.
            "match (Item { n: 1 }) { _ => say(1), }\n",
            "match (data.Item { n: 1 }) { _ => say(1), }\n",
            "if (Item { n: 1 }) == current { say(1) }\n",
            "while ready && current != (Item { n: 2 }) { break }\n",
            "for item in (Items { n: 3 }) { say(item) }\n",
            "match maybe ?? (Item { n: 0 }) { _ => say(1), }\n",
            "match x => !(Item { n: 1 } == current) { _ => 0 }\n",
            "match (x => Item { n: 1 }) { _ => 0 }\n",
            "match ((x) => Item { n: 1 }) { _ => 0 }\n",
            "if (Item { n: 1 }).n > 0 { say(1) }\n",
            "if accepts(Item { n: 1 }) { say(1) }\n",
            "for item in [Item { n: 1 }] { say(item) }\n",
            "match #{1: Item { n: 2 }} { _ => say(1), }\n",
        ];
        for src in cases {
            let (orig_ast, orig_diags) = parse(src);
            assert!(orig_diags.is_empty(), "parse failed for {src:?}: {orig_diags:?}");

            let formatted = format_source(src).expect("format_source failed");
            let (fmt_ast, fmt_diags) = parse(&formatted);
            assert!(
                fmt_diags.is_empty(),
                "formatted failed to parse for {src:?} -> {formatted:?}: {fmt_diags:?}"
            );
            assert_eq!(
                strip_spans_program(&orig_ast),
                strip_spans_program(&fmt_ast),
                "AST changed after formatting!\norig:\n{src}\nformatted:\n{formatted}"
            );
            let twice = format_source(&formatted).expect("second format_source failed");
            assert_eq!(formatted, twice, "not idempotent for:\n{src}");
        }
    }

    #[test]
    fn rejects_adjacent_same_line_expressions_with_call_hint() {
        let (_p1, d1) = parse("let radius = float input(\"Enter radius\")");
        assert!(!d1.is_empty(), "expected error for adjacent same-line expressions");
        assert!(
            d1.iter().any(|d| d
                .help
                .as_deref()
                .is_some_and(|h| h.contains("float(...)"))),
            "expected missing-parentheses hint for `float`, got: {d1:?}"
        );

        let (_p2, d2) = parse("fn main() {\n    let a = 1 let b = 2\n}");
        assert!(!d2.is_empty(), "expected error for two statements on one line without `;`");

        // Explicit semicolon and newline separation remain valid
        let (_p3, d3) = parse("fn main() { let a = 1; let b = 2\n println(a + b) }");
        assert!(d3.is_empty(), "unexpected diagnostics for valid separated statements: {d3:?}");
    }

    #[test]
    fn supports_i64_min_literal_and_rejects_overflow() {
        let (p_min, d_min) = parse("fn main() {\n    println(-9223372036854775808)\n}");
        assert!(d_min.is_empty(), "i64::MIN literal should parse cleanly: {d_min:?}");
        assert_eq!(p_min.items.len(), 1);

        let (_p_pos, d_pos) = parse("fn main() {\n    println(9223372036854775808)\n}");
        assert!(!d_pos.is_empty(), "positive 9223372036854775808 should be rejected");

        let (_p_over, d_over) = parse("fn main() {\n    println(-9223372036854775809)\n}");
        assert!(!d_over.is_empty(), "-9223372036854775809 should be rejected");
    }

    #[test]
    fn formatter_preserves_inline_operand_and_else_block_comments() {
        let src = r#"fn main() {
    println(1 /* inline operand note */ + 2)
    if true {
        println(1)
    } /* before else */ else {
        println(2)
    }
}
"#;
        let once = format_source(src).expect("format_source failed");
        assert!(
            once.contains("1 /* inline operand note */ + 2"),
            "inline operand block comment moved:\n{once}"
        );
        assert!(
            once.contains("} /* before else */ else {"),
            "inline else block comment moved:\n{once}"
        );
        let twice = format_source(&once).expect("second format_source failed");
        assert_eq!(once, twice, "inline block comment formatting not idempotent");
    }

    #[test]
    fn formatter_preserves_adjacent_optional_and_try_tokens_issue_3() {
        let cases = [
            "let value: Int? ? = Some(Some(7))\nprintln(value)\n",
            "let deep: Int? ? ? = Some(Some(Some(7)))\nprintln(deep)\n",
            "fn pick() -> Int? {\n    let n = Some(Some(7))? ?\n    return Some(n)\n}\nprintln(pick())\n",
            "fn pick_paren() -> Int? {\n    let n = (Some(Some(7))?)?\n    return Some(n)\n}\nprintln(pick_paren())\n",
            "fn coalesce_and_try(x: Int? ?) -> Int {\n    let a = x ?? Some(1)\n    let b = a ?? 2\n    return b\n}\n",
            "fn res_opt() -> Int?!Str {\n    return Ok(Some(7))\n}\n",
        ];
        for src in cases {
            let (orig_ast, orig_diags) = parse(src);
            assert!(orig_diags.is_empty(), "original failed parse: {src}\n{orig_diags:?}");

            let formatted = format_source(src).expect("format_source failed");
            let (fmt_ast, fmt_diags) = parse(&formatted);
            assert!(
                fmt_diags.is_empty(),
                "formatted failed parse!\noriginal:\n{src}\nformatted:\n{formatted}\ndiags: {fmt_diags:?}"
            );
            assert_eq!(
                strip_spans_program(&orig_ast),
                strip_spans_program(&fmt_ast),
                "AST changed after formatting!\noriginal:\n{src}\nformatted:\n{formatted}"
            );

            let twice = format_source(&formatted).expect("second format_source failed");
            assert_eq!(formatted, twice, "formatter not idempotent:\n{formatted}");
        }
    }
}

#[test]
fn module_syntax_roundtrip(){
    let src=r#"import "@alpha" as a
from "@other" import first, second
export fn result() => a.calculate()
export struct Record { n: Int }
export enum Mode { On, Off }"#;
    let formatted=format_source(src).unwrap();
    for token in ["import \"@alpha\" as a","from \"@other\" import first, second","export fn","export struct","export enum"] {
        assert!(formatted.contains(token),"{formatted}");
    }
    assert_eq!(format_source(&formatted).unwrap(),formatted);
}
