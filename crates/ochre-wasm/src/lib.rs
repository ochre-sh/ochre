use ochre_diagnostics::Diagnostic;
use ochre_syntax::{format_source, parse};
use ochre_types::check;
use ochre_vm::{compile, Value, Vm, VmOutcome};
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

    let type_diags = check(&program);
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

    let compiled = compile(&program);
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
}
