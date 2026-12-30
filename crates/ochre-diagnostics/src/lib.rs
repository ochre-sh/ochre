use ariadne::{Color, Label, Report, ReportKind, Source};
use std::ops::Range;

/// A byte-offset span within a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    /// Stable identifier when a diagnostic has a dedicated code.
    pub code: Option<&'static str>,
    pub severity: Severity,
    pub message: String,
    pub span: Span,
    pub label: Option<String>,
    pub help: Option<String>,
    pub related: Vec<(Span, String)>,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>, span: Span) -> Self {
        Self {
            code: None,
            severity: Severity::Error,
            message: message.into(),
            span,
            label: None,
            help: None,
            related: Vec::new(),
        }
    }

    pub fn warning(message: impl Into<String>, span: Span) -> Self {
        Self {
            code: None,
            severity: Severity::Warning,
            message: message.into(),
            span,
            label: None,
            help: None,
            related: Vec::new(),
        }
    }

    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn with_related(mut self, span: Span, message: impl Into<String>) -> Self {
        self.related.push((span, message.into()));
        self
    }
}

fn clamp_span_range(span: Span, src_len: usize) -> Range<usize> {
    let start = span.start.min(src_len);
    let end = span.end.min(src_len).max(start);
    if start == end && start < src_len {
        start..(start + 1)
    } else {
        start..end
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

    let range = clamp_span_range(diag.span, src_len);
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

    for (rel_span, rel_msg) in &diag.related {
        if rel_span.file_id == diag.span.file_id {
            let rel_range = clamp_span_range(*rel_span, src_len);
            builder = builder.with_label(
                Label::new((filename, rel_range))
                    .with_message(rel_msg.clone())
                    .with_color(Color::Blue),
            );
        }
    }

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
    let entries: Vec<(u32, &str)> = sources
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| (i as u32, f.source.as_str()))
        .collect();
    for diag in diagnostics {
        let primary_file_id = if sources.get(diag.span.file_id).is_some() {
            diag.span.file_id
        } else if !sources.files.is_empty() {
            0
        } else {
            render_one("<unknown>", "", diag, &mut out);
            continue;
        };
        let primary_len = sources
            .get(primary_file_id)
            .map(|f| f.source.len())
            .unwrap_or(0);
        let kind = match diag.severity {
            Severity::Error => ReportKind::Error,
            Severity::Warning => ReportKind::Warning,
        };
        let color = match diag.severity {
            Severity::Error => Color::Red,
            Severity::Warning => Color::Yellow,
        };
        let range = clamp_span_range(diag.span, primary_len);
        let mut builder =
            Report::build(kind, (primary_file_id, range.clone())).with_message(&diag.message);
        let label_msg = diag
            .label
            .clone()
            .unwrap_or_else(|| diag.message.clone());
        builder = builder.with_label(
            Label::new((primary_file_id, range))
                .with_message(label_msg)
                .with_color(color),
        );
        for (rel_span, rel_msg) in &diag.related {
            if let Some(rel_file) = sources.get(rel_span.file_id) {
                let rel_range = clamp_span_range(*rel_span, rel_file.source.len());
                builder = builder.with_label(
                    Label::new((rel_span.file_id, rel_range))
                        .with_message(rel_msg.clone())
                        .with_color(Color::Blue),
                );
            }
        }
        if let Some(help) = &diag.help {
            builder = builder.with_help(help);
        }
        let report = builder.finish();
        struct MapCache<'a> {
            sources: &'a SourceMap,
            cache: std::collections::HashMap<u32, Source<&'a str>>,
        }
        impl<'a> ariadne::Cache<u32> for MapCache<'a> {
            type Storage = &'a str;
            fn fetch(
                &mut self,
                id: &u32,
            ) -> Result<&Source<Self::Storage>, impl std::fmt::Debug> {
                self.cache
                    .get(id)
                    .ok_or_else(|| format!("unknown file_id {id}"))
            }
            fn display<'b>(&self, id: &'b u32) -> Option<impl std::fmt::Display + 'b> {
                self.sources.get(*id).map(|f| f.name.clone())
            }
        }
        let mut cache = MapCache {
            sources,
            cache: entries
                .iter()
                .map(|(id, src)| (*id, Source::from(*src)))
                .collect(),
        };
        let _ = report.write(&mut cache, &mut out);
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
