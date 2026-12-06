use ochre_diagnostics::Diagnostic;
use ochre_syntax::{format_source, parse};
use ochre_types::check;
use ochre_vm::{compile, Value, Vm};
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct RunResponse {
    ok: bool,
    output: String,
    error: Option<String>,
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
            error: Some(format_diags_plain(source, &diags)),
        };
        return serde_json::to_string(&resp).unwrap_or_default();
    }

    let compiled = compile(&program);
    let mut vm = Vm::new();
    let mut buf = Vec::new();
    match vm.run(compiled, &mut buf) {
        Ok(Value::Result(Err(err_val))) => {
            let resp = RunResponse {
                ok: false,
                output: String::from_utf8_lossy(&buf).into_owned(),
                error: Some(format!("Error: {err_val}")),
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Ok(_) => {
            let resp = RunResponse {
                ok: true,
                output: String::from_utf8_lossy(&buf).into_owned(),
                error: None,
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Err(err) => {
            let resp = RunResponse {
                ok: false,
                output: String::from_utf8_lossy(&buf).into_owned(),
                error: Some(format_diags_plain(source, &[err])),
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
