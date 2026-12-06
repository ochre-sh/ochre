use ariadne::{Color, Label, Report, ReportKind, Source};
use std::ops::Range;

/// A byte-offset span within a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub file_id: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            file_id: 0,
        }
    }

    pub fn with_file(start: usize, end: usize, file_id: u32) -> Self {
        Self {
            start,
            end,
            file_id,
        }
    }

    pub fn merge(self, other: Span) -> Span {
        if self.file_id != other.file_id {
            return self;
        }
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
            file_id: self.file_id,
        }
    }

    pub fn range(self) -> Range<usize> {
        let end = if self.end > self.start {
            self.end
        } else {
            self.start + 1
        };
        self.start..end
    }
}

/// A single source file tracked by `SourceMap`.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub source: String,
}

/// Maps `Span::file_id` values back to their original file names and source text.
#[derive(Debug, Clone, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_file(&mut self, name: impl Into<String>, source: impl Into<String>) -> u32 {
        let id = self.files.len() as u32;
        self.files.push(SourceFile {
            name: name.into(),
            source: source.into(),
        });
        id
    }

    pub fn get(&self, file_id: u32) -> Option<&SourceFile> {
        self.files.get(file_id as usize)
    }

    pub fn first(&self) -> Option<&SourceFile> {
        self.files.first()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub span: Span,
    pub label: Option<String>,
    pub help: Option<String>,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>, span: Span) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
            span,
            label: None,
            help: None,
        }
    }

    pub fn warning(message: impl Into<String>, span: Span) -> Self {
        Self {
            severity: Severity::Warning,
            message: message.into(),
            span,
            label: None,
            help: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
}

fn render_one(filename: &str, source: &str, diag: &Diagnostic, out: &mut Vec<u8>) {
    let src_len = source.len();
    let kind = match diag.severity {
        Severity::Error => ReportKind::Error,
        Severity::Warning => ReportKind::Warning,
    };
    let color = match diag.severity {
        Severity::Error => Color::Red,
        Severity::Warning => Color::Yellow,
    };

    let start = diag.span.start.min(src_len);
    let end = diag.span.end.min(src_len).max(start);
    let range = if start == end && start < src_len {
        start..(start + 1)
    } else {
        start..end
    };

    let mut builder = Report::build(kind, (filename, range.clone())).with_message(&diag.message);

    let label_msg = diag
        .label
        .clone()
        .unwrap_or_else(|| diag.message.clone());

    builder = builder.with_label(
        Label::new((filename, range))
            .with_message(label_msg)
            .with_color(color),
    );

    if let Some(help) = &diag.help {
        builder = builder.with_help(help);
    }

    let report = builder.finish();
    let _ = report.write((filename, Source::from(source)), out);
}

/// Render diagnostics with Rust-style colors and source snippets into a String.
pub fn render_to_string(filename: &str, source: &str, diagnostics: &[Diagnostic]) -> String {
    let mut out = Vec::new();
    for diag in diagnostics {
        render_one(filename, source, diag, &mut out);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Render diagnostics across multiple files using each diagnostic's `Span::file_id`.
pub fn render_to_string_with_sources(sources: &SourceMap, diagnostics: &[Diagnostic]) -> String {
    let mut out = Vec::new();
    for diag in diagnostics {
        if let Some(file) = sources.get(diag.span.file_id).or_else(|| sources.first()) {
            render_one(&file.name, &file.source, diag, &mut out);
        } else {
            render_one("<unknown>", "", diag, &mut out);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Print diagnostics directly to stderr.
pub fn eprint_diagnostics(filename: &str, source: &str, diagnostics: &[Diagnostic]) {
    let rendered = render_to_string(filename, source, diagnostics);
    eprint!("{rendered}");
}

/// Print multi-file diagnostics directly to stderr.
pub fn eprint_diagnostics_with_sources(sources: &SourceMap, diagnostics: &[Diagnostic]) {
    let rendered = render_to_string_with_sources(sources, diagnostics);
    eprint!("{rendered}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_does_not_combine_cross_file_spans() {
        let a = Span::with_file(10, 20, 0);
        let b = Span::with_file(5, 30, 1);
        assert_eq!(a.merge(b), a);

        let c = Span::with_file(15, 25, 0);
        assert_eq!(a.merge(c), Span::with_file(10, 25, 0));
    }

    #[test]
    fn renders_diagnostic_against_matching_file_id() {
        let mut sm = SourceMap::new();
        let _f0 = sm.add_file("main.och", "fn main() {}\n");
        let f1 = sm.add_file("helper.och", "fn bad() -> Int {\n    let x: Int = \"oops\"\n}\n");
        let diag = Diagnostic::error(
            "type mismatch: expected `Int`, found `Str`",
            Span::with_file(35, 41, f1),
        );
        let rendered = render_to_string_with_sources(&sm, &[diag]);
        assert!(rendered.contains("helper.och"), "missing helper.och:\n{rendered}");
        assert!(!rendered.contains("main.och"), "unexpected main.och:\n{rendered}");
    }
}
