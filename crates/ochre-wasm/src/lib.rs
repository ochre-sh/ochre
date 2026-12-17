use ochre_diagnostics::Diagnostic;
use ochre_syntax::{format_source, parse};
use ochre_types::TypeChecker;
use ochre_vm::{compile_checked, Value, Vm, VmOutcome};
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct RunResponse {
    ok: bool,
    output: String,
    stderr: String,
    error: Option<String>,
    exit_code: Option<u8>,
    phase: &'static str,
    outcome: &'static str,
}

#[derive(Serialize)]
struct FormatResponse {
    ok: bool,
    code: String,
    error: Option<String>,
}

fn format_diags_plain(source: &str, diags: &[Diagnostic]) -> String {
    let mut out = Vec::new();
    for d in diags {
        let (line, col) = offset_to_line_col(source, d.span.start);
        let mut msg = format!("error[{line}:{col}]: {}", d.message);
        for (rel_span, rel_msg) in &d.related {
            let (rl, rc) = offset_to_line_col(source, rel_span.start);
            msg.push_str(&format!("\n  note[{rl}:{rc}]: {rel_msg}"));
        }
        if let Some(help) = &d.help {
            msg.push_str(&format!("\n  help: {help}"));
        }
        out.push(msg);
    }
    out.join("\n\n")
}

fn offset_to_line_col(src: &str, offset: usize) -> (usize, usize) {
    let clamped = offset.min(src.len());
    let mut line = 1usize;
    let mut col = 1usize;
    for (idx, ch) in src.char_indices() {
        if idx >= clamped {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

#[wasm_bindgen]
pub fn run_ochre(source: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    ochre_vm::files::reset();
    let (program, parse_diags) = parse(source);
    if !parse_diags.is_empty() {
        let resp = RunResponse {
            ok: false,
            output: String::new(),
            stderr: String::new(),
            error: Some(format_diags_plain(source, &parse_diags)),
            exit_code: Some(1),
            phase: "parse",
            outcome: "parse_error",
        };
        return serde_json::to_string(&resp).unwrap_or_default();
    }

    let mut checker = TypeChecker::new();
    let type_diags = checker.check_program(&program);
    if !type_diags.is_empty() {
        let resp = RunResponse {
            ok: false,
            output: String::new(),
            stderr: String::new(),
            error: Some(format_diags_plain(source, &type_diags)),
            exit_code: Some(1),
            phase: "typecheck",
            outcome: "type_error",
        };
        return serde_json::to_string(&resp).unwrap_or_default();
    }

    let compiled = compile_checked(&program, &checker);
    let mut vm = Vm::new();
    vm.enable_stderr_capture();
    let mut buf = Vec::new();
    let res = vm.run(compiled, &mut buf);
    let output = String::from_utf8_lossy(&buf).into_owned();
    let stderr = vm.take_captured_stderr();
    match res {
        Ok(VmOutcome::Exit(code)) => {
            let resp = RunResponse {
                ok: code == 0,
                output,
                stderr,
                error: None,
                exit_code: Some(code),
                phase: "execute",
                outcome: "exit",
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Ok(VmOutcome::Value(Value::Result(Err(err_val)))) => {
            let resp = RunResponse {
                ok: false,
                output,
                stderr,
                error: Some(format!("Error: {err_val}")),
                exit_code: Some(1),
                phase: "execute",
                outcome: "runtime_error",
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Ok(VmOutcome::Value(_)) => {
            let resp = RunResponse {
                ok: true,
                output,
                stderr,
                error: None,
                exit_code: Some(0),
                phase: "execute",
                outcome: "ok",
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Err(err) => {
            let resp = RunResponse {
                ok: false,
                output,
                stderr,
                error: Some(format_diags_plain(source, &[err])),
                exit_code: Some(1),
                phase: "execute",
                outcome: "runtime_error",
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
    }
}

#[wasm_bindgen]
pub fn format_ochre(source: &str) -> String {
    match format_source(source) {
        Ok(code) => {
            let resp = FormatResponse {
                ok: true,
                code,
                error: None,
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Err(diags) => {
            let resp = FormatResponse {
                ok: false,
                code: source.to_string(),
                error: Some(format_diags_plain(source, &diags)),
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_loops_bind_scoped_positions_and_values() {
        let src = r#"let i = 99
let names = ["Ama", "Kofi", "Elorm"]
for i,name in names {
    if i == 1 { continue }
    say("{i} {name}")
}
say(i)
for i, x in [5, 6] {
    for j, y in [10, 20] { say(i * 10 + j) }
}
for name in names { say(name) }"#;
        let formatted = ochre_syntax::format_source(src).unwrap();
        assert!(formatted.contains("for i, name in names"));
        assert_eq!(ochre_syntax::format_source(&formatted).unwrap(), formatted);
        let r: serde_json::Value = serde_json::from_str(&run_ochre(&formatted)).unwrap();
        assert_eq!(r["output"], "0 Ama\n2 Elorm\n99\n0\n1\n10\n11\nAma\nKofi\nElorm\n", "{r}");
        for bad in [
            "for i, i in [2] { say(i) }",
            "for i, x in [2] { i += 1 }",
            "for i, x in [2] { say(i) }\nsay(i)",
            "for i, x in [2] { let s: String = i }",
            "for i, x in true { say(i) }",
        ] {
            let r: serde_json::Value = serde_json::from_str(&run_ochre(bad)).unwrap();
            assert_eq!(r["ok"], false, "{bad}: {r}");
        }
    }

    #[test]
    fn field_defaults_are_typed_overridable_and_independent() {
        let src = r#"struct User {
    name: String,
    active: Bool = true,
    tags: List<Int> = [1],
    note: String? = None,
    role: String = "member",
    score: Int = -1,
}
let name = "Ama"
var a = User { name }
a.tags[0] = 9
let b = User { name: "Kofi", active: false }
say(a.active)
say(b.active)
say(b.tags)
say(b.note ?? b.role)
say(b.score)
struct Empty { data: Map<Str, Int> = #{} }
say(Empty {}.data.len())"#;
        let formatted = ochre_syntax::format_source(src).unwrap();
        assert_eq!(ochre_syntax::format_source(&formatted).unwrap(), formatted);
        let r: serde_json::Value = serde_json::from_str(&run_ochre(&formatted)).unwrap();
        assert_eq!(r["output"], "true\nfalse\n[1]\nmember\n-1\n0\n", "{r}");
        for bad in [
            "struct P { x: Int = false }",
            "struct P { x: Bool = true, y: Int }\nP {}",
            "struct P { x: Int = 1 }\nP { x: false }",
            "struct P { x: Int = 1 }\nP { x: 2, x: 3 }",
            "struct P { x: Int = 1 }\nP { y: 1 }",
            "struct P { x: Int = say(42) }",
        ] {
            let r: serde_json::Value = serde_json::from_str(&run_ochre(bad)).unwrap();
            assert_eq!(r["ok"], false, "{bad}: {r}");
        }
    }

    #[test]
    fn string_alias_preserves_legacy_types_and_spelling() {
        let source = r#"fn echo(s: String) -> Str { return s }
let words: List<String> = [echo("Hi")]
let word: String? = words.first()
say(word ?? "empty")
say(type_of(words[0]))"#;
        let formatted = ochre_syntax::format_source(source).unwrap();
        assert!(formatted.contains("List<String>"));
        let r: serde_json::Value = serde_json::from_str(&run_ochre(&formatted)).unwrap();
        assert_eq!(r["output"], "Hi\nStr\n", "{r}");
        for legacy in [
            "struct String { x: Int }\nlet s: String = String { x: 7 }\nsay(s.x)",
            "enum String { Empty }\nlet s: String = String.Empty\nsay(7)",
        ] {
            let r: serde_json::Value = serde_json::from_str(&run_ochre(legacy)).unwrap();
            assert_eq!(r["output"], "7\n", "{r}");
        }
    }

    #[test]
    fn equality_assertions_dont_repeat_operands_or_override_local_functions() {
        let src = r#"fn value(n: Int) -> Int { say(n); return n }
assert(value(1) == value(2))"#;
        let r: serde_json::Value = serde_json::from_str(&run_ochre(src)).unwrap();
        assert_eq!(r["output"], "1\n2\n");
        assert!(r["error"].as_str().unwrap().contains("expected 2, received 1"));
        let local = "let assert = (ok: Bool) => say(ok)\nassert(1 == 2)";
        let r: serde_json::Value = serde_json::from_str(&run_ochre(local)).unwrap();
        assert_eq!(r["output"], "false\n", "{r}");
    }

    #[test]
    fn diagnostics_show_source_spellings_and_repairs() {
        for (src, expected) in [
            ("say(42", "expected `)`, found end of file"),
            ("fn twice(n Int) => n * 2", "expected `:`, found `Int`"),
            ("let age: Int = \"twenty\"", "let age: Int = 20"),
        ] {
            let r: serde_json::Value = serde_json::from_str(&run_ochre(src)).unwrap();
            assert!(r["error"].as_str().unwrap().contains(expected), "{r}");
        }
    }

    #[test]
    fn list_methods_preserve_values_and_short_circuit() {
        let src = r#"fn double(n: Int) => n * 2
let nums = [3, 1, 2, 1]
let total = nums
    .map(double)
    .filter(n => n > 2)
    .sum()
say(total)
say(nums.unique().sort().reverse())
say(nums)
say(nums.first() ?? 0)
say(nums.last() ?? 0)
say(nums.min() ?? 0)
say(nums.max() ?? 0)
say(nums.contains(2))
say(nums.push(9).len())
say(nums.reduce(0, (acc, n) => acc + n))
say(nums.find(n => n > 1) ?? 0)
say([1, 0].any(n => 1 / n == 1))
say([1, 0].all(n => 1 / n == 0))
let empty: List<Float> = []
say(empty.is_empty())
say(empty.first() ?? 2.5)
say(empty.sum() + 0.5)
say([1.5, 2.0].sum())
let prices = #{"lime": 12}
say(prices.len())
say(prices.contains("lime"))
say(prices.is_empty())"#;
        let formatted = ochre_syntax::format_source(src).unwrap();
        let r: serde_json::Value = serde_json::from_str(&run_ochre(&formatted)).unwrap();
        assert_eq!(r["output"], "10\n[3, 2, 1]\n[3, 1, 2, 1]\n3\n1\n1\n3\ntrue\n5\n7\n3\ntrue\nfalse\ntrue\n2.5\n0.5\n3.5\n1\ntrue\nfalse\n", "{r}");
    }

    #[test]
    fn list_method_errors_are_static() {
        for bad in [
            "[1].filter(n => n)", "[1].map()", "[1].sum(2)", "[true].sort()",
            "[1].contains(false)", "[1].find(n => 1)", "[1].push(false)",
            "[1].reduce(0, (x, y) => true)", "[1].any((x: Str) => true)",
            r#"["hi"].sum()"#, "[1].first().sum()",
        ] {
            let r: serde_json::Value = serde_json::from_str(&run_ochre(bad)).unwrap();
            assert_eq!(r["phase"], "typecheck", "{bad}: {r}");
        }
    }

    #[test]
    fn string_methods_are_checked_and_unicode_aware() {
        let src = r#"let original = "  Café "
let text = original
    .trim()
    .lower()
say(text.upper())
say(text.len())
say(text.replace("é", "e").contains("cafe"))
say(text.split("f"))
say("".is_empty())
say(original)"#;
        let r: serde_json::Value = serde_json::from_str(&run_ochre(src)).unwrap();
        assert_eq!(r["output"], "CAFÉ\n4\ntrue\n[ca, é]\ntrue\n  Café \n", "{r}");
        for bad in [r#""a".replace("a")"#, r#""a".split(1)"#, r#""a".oops()"#] {
            let r: serde_json::Value = serde_json::from_str(&run_ochre(bad)).unwrap();
            assert_eq!(r["phase"], "typecheck", "{r}");
        }
    }

    #[test]
    fn short_callbacks_keep_inference_and_capture() {
        let source = "let k = 3\nsay(map([1, 2], n => n * k))\nsay(filter([1, 2], (n) => n > 1))";
        let formatted = ochre_syntax::format_source(source).unwrap();
        assert!(formatted.contains("n => n * k"));
        assert!(formatted.contains("(n) => n > 1"));
        let r: serde_json::Value = serde_json::from_str(&run_ochre(&formatted)).unwrap();
        assert_eq!(r["output"], "[3, 6]\n[2]\n", "{r}");
    }

    #[test]
    fn say_and_println_share_output() {
        let source = "say([1, 2])\nprintln([1, 2])\nprint(1)\nsay(true)";
        let r: serde_json::Value = serde_json::from_str(&run_ochre(source)).unwrap();
        assert_eq!(r["output"], "[1, 2]\n[1, 2]\n1true\n", "{r}");
    }

    #[test]
    fn shorthand_reads_the_nearest_binding() {
        let source = r#"struct User { name: Str, age: Int }
let name = "Ada"
fn main() {
    let name = "Ama"
    let user = User { name, age: 28 }
    println(user.name)
}"#;
        let result: serde_json::Value = serde_json::from_str(&run_ochre(source)).unwrap();
        assert_eq!(result["output"], "Ama\n", "{result}");
    }

    #[test]
    fn run_ochre_reports_accurate_phase_and_outcome() {
        let parse_err: serde_json::Value =
            serde_json::from_str(&run_ochre("println(")).unwrap();
        assert_eq!(parse_err["ok"], false);
        assert_eq!(parse_err["phase"], "parse");
        assert_eq!(parse_err["outcome"], "parse_error");

        let type_err: serde_json::Value =
            serde_json::from_str(&run_ochre("let x: Int = \"oops\"")).unwrap();
        assert_eq!(type_err["ok"], false);
        assert_eq!(type_err["phase"], "typecheck");
        assert_eq!(type_err["outcome"], "type_error");

        let rt_err: serde_json::Value = serde_json::from_str(&run_ochre(
            "fn main() -> Int!Str { eprintln(\"before\"); return Err(\"boom\") }",
        ))
        .unwrap();
        assert_eq!(rt_err["ok"], false);
        assert_eq!(rt_err["phase"], "execute");
        assert_eq!(rt_err["outcome"], "runtime_error");
        assert_eq!(rt_err["stderr"], "before\n");

        let exit_nonzero: serde_json::Value =
            serde_json::from_str(&run_ochre("fn main() { println(\"hi\"); exit(7) }")).unwrap();
        assert_eq!(exit_nonzero["ok"], false);
        assert_eq!(exit_nonzero["phase"], "execute");
        assert_eq!(exit_nonzero["outcome"], "exit");
        assert_eq!(exit_nonzero["exit_code"], 7);

        let ok_res: serde_json::Value =
            serde_json::from_str(&run_ochre("println(7)")).unwrap();
        assert_eq!(ok_res["ok"], true);
        assert_eq!(ok_res["phase"], "execute");
        assert_eq!(ok_res["outcome"], "ok");
        assert_eq!(ok_res["output"], "7\n");
    }

    #[test]
    fn issue_18_void_return_semantics_in_wasm() {
        let bad: serde_json::Value =
            serde_json::from_str(&run_ochre("fn f() -> Void => 4\nsay(f())")).unwrap();
        assert_eq!(bad["ok"], false);
        assert_eq!(bad["phase"], "typecheck");
        assert!(bad["error"].as_str().unwrap().contains("expects return type `Void`, found `Int`"));

        let ok: serde_json::Value = serde_json::from_str(&run_ochre(
            "fn calculate() => 42\nfn process() -> Void {\n    calculate()\n}\nsay(type_of(process()))",
        ))
        .unwrap();
        assert_eq!(ok["ok"], true, "{ok}");
        assert_eq!(ok["output"], "Void\n");
    }
}
