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
    let (program, mut diags) = parse(source);
    if diags.is_empty() {
        diags.extend(check(&program));
    }
    if !diags.is_empty() {
        let resp = RunResponse {
            ok: false,
            output: String::new(),
            stderr: String::new(),
            error: Some(format_diags_plain(source, &diags)),
            exit_code: Some(1),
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
