use ariadne::{Color, Label, Report, ReportKind, Source};
use std::ops::Range;

/// A byte-offset span within a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn merge(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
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

/// Render diagnostics with Rust-style colors and source snippets into a String.
pub fn render_to_string(filename: &str, source: &str, diagnostics: &[Diagnostic]) -> String {
    let mut out = Vec::new();
    let src_len = source.len();

    for diag in diagnostics {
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
        let _ = report.write((filename, Source::from(source)), &mut out);
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Print diagnostics directly to stderr.
pub fn eprint_diagnostics(filename: &str, source: &str, diagnostics: &[Diagnostic]) {
    let rendered = render_to_string(filename, source, diagnostics);
    eprint!("{rendered}");
}
