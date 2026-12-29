use ochre_diagnostics::{eprint_diagnostics_with_sources, Diagnostic, Severity, SourceMap, Span};
use serde_json::{json, Value};
use std::process::ExitCode;

#[derive(Clone, Copy)]
pub enum CheckOutput<'a> {
    Capture(&'a std::cell::RefCell<Vec<Value>>),
    Text,
    Json,
}

fn location(sources: &SourceMap, span: Span) -> Option<Value> {
    let file = sources.get(span.file_id)?;
    let prefix = file.source.get(..span.start)?;
    file.source.get(span.start..span.end)?;
    Some(json!({
        "file": file.name,
        "start_byte": span.start,
        "end_byte": span.end,
        "line": prefix.bytes().filter(|&b| b == b'\n').count() + 1,
        "column": prefix.rsplit('\n').next()?.chars().count() + 1,
    }))
}

pub(crate) fn encode(
    sources: &SourceMap,
    diagnostics: &[Diagnostic],
    fallback: &str,
) -> Vec<Value> {
    diagnostics.iter().map(|d| {
        let related: Vec<_> = d.related.iter().map(|(span, message)| {
            json!({"location": location(sources, *span), "message": message})
        }).collect();
        json!({
            "code": d.code.unwrap_or(fallback),
            "severity": match d.severity { Severity::Error => "error", Severity::Warning => "warning" },
            "message": d.message,
            "location": location(sources, d.span),
            "label": d.label,
            "help": d.help,
            "related": related,
        })
    }).collect()
}

fn report(diagnostics: Vec<Value>) {
    println!(
        "{}",
        json!({
            "schema_version": 1,
            "compiler_version": env!("CARGO_PKG_VERSION"),
            "ok": diagnostics.is_empty(),
            "diagnostics": diagnostics,
        })
    );
}

impl CheckOutput<'_> {
    pub fn success(self, name: &str) -> ExitCode {
        match self {
            Self::Text => println!("✓ `{name}` passed syntax and type checks"),
            Self::Json => report(Vec::new()),
            Self::Capture(_) => {}
        }
        ExitCode::SUCCESS
    }

    pub fn failure(self, code: &'static str, message: String) -> ExitCode {
        match self {
            Self::Text => eprintln!("error: {message}"),
            Self::Capture(_) | Self::Json => {
                return self.errors(
                    &SourceMap::new(),
                    &[Diagnostic::error(message, Span::default())],
                    code,
                )
            }
        }
        ExitCode::FAILURE
    }

    pub fn errors(
        self,
        sources: &SourceMap,
        diagnostics: &[Diagnostic],
        fallback: &str,
    ) -> ExitCode {
        match self {
            Self::Capture(out) => out
                .borrow_mut()
                .extend(encode(sources, diagnostics, fallback)),
            Self::Text => eprint_diagnostics_with_sources(sources, diagnostics),
            Self::Json => report(encode(sources, diagnostics, fallback)),
        }
        ExitCode::FAILURE
    }
}
