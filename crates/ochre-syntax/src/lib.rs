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
}
