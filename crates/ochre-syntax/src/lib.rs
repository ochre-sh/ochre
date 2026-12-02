pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod token;

use ast::Program;
pub use fmt::format_program;
use lexer::Lexer;
use ochre_diagnostics::Diagnostic;
use parser::Parser;

/// Lex and parse Ochre source code into an AST + diagnostics.
pub fn parse(source: &str) -> (Program, Vec<Diagnostic>) {
    let (tokens, mut diags) = Lexer::new(source).tokenize();
    let (program, mut parse_diags) = Parser::new(tokens).parse_program();
    diags.append(&mut parse_diags);
    (program, diags)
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
}
