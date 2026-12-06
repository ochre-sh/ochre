use lsp_server::{Connection, ExtractError, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidOpenTextDocument, Notification as _, PublishDiagnostics,
};
use lsp_types::request::{Completion, Formatting, HoverRequest};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionResponse, DiagnosticSeverity,
    Hover, HoverContents, HoverProviderCapability, MarkupContent, MarkupKind, OneOf, Position,
    PublishDiagnosticsParams, Range, ServerCapabilities, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextEdit, Uri,
};
use ochre_diagnostics::{Diagnostic, Severity, SourceMap, Span};
use ochre_syntax::ast::{Item, Program};
use ochre_syntax::{format_source, parse_with_file};
use ochre_types::{analyze, SymbolTable};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

struct DocState {
    text: String,
    symbols: SymbolTable,
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "var", "struct", "enum", "impl", "import", "match", "if", "else", "while", "for",
    "in", "return", "break", "continue", "spawn", "true", "false", "Ok", "Err", "Some", "None",
];

pub fn run_lsp() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (connection, io_threads) = Connection::stdio();

    let caps = serde_json::to_value(ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        completion_provider: Some(CompletionOptions::default()),
        document_formatting_provider: Some(OneOf::Left(true)),
        ..Default::default()
    })?;

    let _init_params = connection.initialize(caps)?;
    let mut docs: HashMap<Uri, DocState> = HashMap::new();
    let mut published_imports: HashMap<Uri, HashSet<Uri>> = HashMap::new();

    for msg in &connection.receiver {
        match msg {
            Message::Request(req) => {
                if connection.handle_shutdown(&req)? {
                    break;
                }
                let req = match cast_req::<HoverRequest>(req) {
                    Ok((id, params)) => {
                        let uri = &params.text_document_position_params.text_document.uri;
                        let pos = params.text_document_position_params.position;
                        let hover = docs.get(uri).and_then(|d| {
                            let off = position_to_offset(&d.text, pos);
                            let word = ident_at_offset(&d.text, off)?;
                            let md = hover_markdown(&word, &d.symbols)?;
                            Some(Hover {
                                contents: HoverContents::Markup(MarkupContent {
                                    kind: MarkupKind::Markdown,
                                    value: md,
                                }),
                                range: None,
                            })
                        });
                        let resp = Response::new_ok(id, hover);
                        connection.sender.send(Message::Response(resp))?;
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(r)) => r,
                    Err(_) => continue,
                };

                let req = match cast_req::<Completion>(req) {
                    Ok((id, params)) => {
                        let uri = &params.text_document_position.text_document.uri;
                        let items = build_completions(docs.get(uri).map(|d| &d.symbols));
                        let resp = Response::new_ok(id, Some(CompletionResponse::Array(items)));
                        connection.sender.send(Message::Response(resp))?;
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(r)) => r,
                    Err(_) => continue,
                };

                let _req = match cast_req::<Formatting>(req) {
                    Ok((id, params)) => {
                        let uri = &params.text_document.uri;
                        let edits = docs.get(uri).and_then(|d| {
                            let formatted = format_source(&d.text).ok()?;
                            let end = offset_to_position(&d.text, d.text.len());
                            Some(vec![TextEdit {
                                range: Range::new(Position::new(0, 0), end),
                                new_text: formatted,
                            }])
                        });
                        let resp = Response::new_ok(id, edits);
                        connection.sender.send(Message::Response(resp))?;
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(r)) => r,
                    Err(_) => continue,
                };
            }
            Message::Notification(notif) => {
                if notif.method == "exit" {
                    break;
                }
                let notif = match cast_notif::<DidOpenTextDocument>(notif) {
                    Ok(params) => {
                        let uri = params.text_document.uri;
                        let text = params.text_document.text;
                        let state =
                            check_and_publish(&connection, &uri, text, &mut published_imports)?;
                        docs.insert(uri, state);
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(n)) => n,
                    Err(_) => continue,
                };

                let _notif = match cast_notif::<DidChangeTextDocument>(notif) {
                    Ok(params) => {
                        let uri = params.text_document.uri;
                        if let Some(change) = params.content_changes.into_iter().last() {
                            let state = check_and_publish(
                                &connection,
                                &uri,
                                change.text,
                                &mut published_imports,
                            )?;
                            docs.insert(uri, state);
                        }
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(n)) => n,
                    Err(_) => continue,
                };
            }
            Message::Response(_) => {}
        }
    }

    drop(connection);
    io_threads.join()?;
    Ok(())
}

fn uri_to_file_path(uri: &Uri) -> Option<PathBuf> {
    let raw = uri.as_str();
    let stripped = raw.strip_prefix("file://")?;
    Some(PathBuf::from(stripped))
}

fn file_path_to_uri(path: &Path) -> Option<Uri> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = format!("file://{}", canonical.to_string_lossy());
    s.parse::<Uri>().ok()
}

fn load_imported_module(
    file: &Path,
    import_span: Span,
    visited: &mut HashSet<PathBuf>,
    sources: &mut SourceMap,
    file_uris: &mut HashMap<u32, Uri>,
    out_items: &mut Vec<Item>,
    parse_diags: &mut Vec<Diagnostic>,
) {
    let canonical = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    if !visited.insert(canonical.clone()) {
        return;
    }
    let Ok(src) = std::fs::read_to_string(file) else {
        parse_diags.push(Diagnostic::error(
            format!("could not read imported file `{}`", file.display()),
            import_span,
        ));
        return;
    };
    let file_id = sources.add_file(canonical.display().to_string(), src.clone());
    if let Some(u) = file_path_to_uri(&canonical) {
        file_uris.insert(file_id, u);
    }
    let (prog, mut diags) = parse_with_file(&src, file_id);
    parse_diags.append(&mut diags);

    let base_dir = file.parent().unwrap_or_else(|| Path::new("."));
    let mut local_items = Vec::new();
    for item in prog.items {
        match item {
            Item::Import { path, span } => {
                load_imported_module(
                    &base_dir.join(&path),
                    span,
                    visited,
                    sources,
                    file_uris,
                    out_items,
                    parse_diags,
                );
            }
            other => local_items.push(other),
        }
    }
    out_items.extend(local_items);
}

fn check_and_publish(
    connection: &Connection,
    uri: &Uri,
    text: String,
    published_imports: &mut HashMap<Uri, HashSet<Uri>>,
) -> Result<DocState, Box<dyn std::error::Error + Send + Sync>> {
    let mut sources = SourceMap::new();
    let mut file_uris: HashMap<u32, Uri> = HashMap::new();
    let root_id = sources.add_file(uri.as_str().to_string(), text.clone());
    file_uris.insert(root_id, uri.clone());
    let (root_prog, mut diags) = parse_with_file(&text, root_id);

    let mut merged_items = Vec::new();
    let mut visited = HashSet::new();
    let root_path = uri_to_file_path(uri);
    if let Some(ref p) = root_path {
        visited.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
    }

    let mut local_items = Vec::new();
    for item in root_prog.items {
        match item {
            Item::Import { path, span } => {
                if let Some(ref rp) = root_path {
                    let base = rp.parent().unwrap_or_else(|| Path::new("."));
                    load_imported_module(
                        &base.join(&path),
                        span,
                        &mut visited,
                        &mut sources,
                        &mut file_uris,
                        &mut merged_items,
                        &mut diags,
                    );
                }
            }
            other => local_items.push(other),
        }
    }
    merged_items.extend(local_items);
    let full_prog = Program {
        items: merged_items,
    };

    let (symbols, type_diags) = if diags.is_empty() {
        analyze(&full_prog)
    } else {
        (SymbolTable::default(), Vec::new())
    };
    diags.extend(type_diags);

    // Group diagnostics by originating file URI
    let mut by_uri: HashMap<Uri, Vec<lsp_types::Diagnostic>> = HashMap::new();
    by_uri.insert(uri.clone(), Vec::new());

    for d in diags {
        let severity = match d.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
        };
        let target_uri = file_uris
            .get(&d.span.file_id)
            .cloned()
            .unwrap_or_else(|| uri.clone());
        let src_text = sources
            .get(d.span.file_id)
            .map(|f| f.source.as_str())
            .unwrap_or(text.as_str());
        let start = offset_to_position(src_text, d.span.start);
        let end = offset_to_position(src_text, d.span.end.max(d.span.start));
        by_uri
            .entry(target_uri)
            .or_default()
            .push(lsp_types::Diagnostic {
                range: Range::new(start, end),
                severity: Some(severity),
                source: Some("ochre".to_string()),
                message: d.message,
                ..Default::default()
            });
    }

    // Track current imported URIs with diagnostics and clear stale ones
    let mut new_imported_uris: HashSet<Uri> = HashSet::new();
    for target_uri in by_uri.keys() {
        if target_uri != uri {
            new_imported_uris.insert(target_uri.clone());
        }
    }
    if let Some(prev_set) = published_imports.get(uri) {
        for stale_uri in prev_set.difference(&new_imported_uris) {
            let clear_params = PublishDiagnosticsParams {
                uri: stale_uri.clone(),
                diagnostics: Vec::new(),
                version: None,
            };
            let notif = Notification::new(PublishDiagnostics::METHOD.to_string(), clear_params);
            connection.sender.send(Message::Notification(notif))?;
        }
    }
    published_imports.insert(uri.clone(), new_imported_uris);

    for (target_uri, lsp_diags) in by_uri {
        let params = PublishDiagnosticsParams {
            uri: target_uri,
            diagnostics: lsp_diags,
            version: None,
        };
        let notif = Notification::new(PublishDiagnostics::METHOD.to_string(), params);
        connection.sender.send(Message::Notification(notif))?;
    }

    Ok(DocState { text, symbols })
}

fn cast_req<R: lsp_types::request::Request>(
    req: Request,
) -> Result<(RequestId, R::Params), ExtractError<Request>> {
    req.extract(R::METHOD)
}

fn cast_notif<N: lsp_types::notification::Notification>(
    notif: Notification,
) -> Result<N::Params, ExtractError<Notification>> {
    notif.extract(N::METHOD)
}

pub fn offset_to_position(text: &str, offset: usize) -> Position {
    let clamped = offset.min(text.len());
    let mut line = 0u32;
    let mut col = 0u32;
    for (idx, ch) in text.char_indices() {
        if idx >= clamped {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf16() as u32;
        }
    }
    Position::new(line, col)
}

pub fn position_to_offset(text: &str, pos: Position) -> usize {
    let mut cur_line = 0u32;
    let mut cur_col = 0u32;
    for (idx, ch) in text.char_indices() {
        if cur_line == pos.line && cur_col >= pos.character {
            return idx;
        }
        if ch == '\n' {
            if cur_line == pos.line {
                return idx;
            }
            cur_line += 1;
            cur_col = 0;
        } else {
            cur_col += ch.len_utf16() as u32;
        }
    }
    text.len()
}

pub fn ident_at_offset(text: &str, offset: usize) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = offset.min(bytes.len().saturating_sub(1));
    if !is_ident_char(bytes[idx]) && idx > 0 && is_ident_char(bytes[idx - 1]) {
        idx -= 1;
    }
    if !is_ident_char(bytes[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_ident_char(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < bytes.len() && is_ident_char(bytes[end]) {
        end += 1;
    }
    Some(text[start..end].to_string())
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn hover_markdown(word: &str, symbols: &SymbolTable) -> Option<String> {
    if let Some((params, ret)) = symbols.functions.get(word) {
        let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
        return Some(format!("```ochre\nfn {word}({}) -> {ret}\n```", ps.join(", ")));
    }
    if let Some(fields) = symbols.structs.get(word) {
        let body: Vec<String> = fields.iter().map(|(n, t)| format!("    {n}: {t},")).collect();
        return Some(format!("```ochre\nstruct {word} {{\n{}\n}}\n```", body.join("\n")));
    }
    if let Some(variants) = symbols.enums.get(word) {
        let body: Vec<String> = variants
            .iter()
            .map(|(n, tys)| {
                if tys.is_empty() {
                    format!("    {n},")
                } else {
                    let ts: Vec<String> = tys.iter().map(|t| t.to_string()).collect();
                    format!("    {n}({}),", ts.join(", "))
                }
            })
            .collect();
        return Some(format!("```ochre\nenum {word} {{\n{}\n}}\n```", body.join("\n")));
    }
    None
}

fn build_completions(symbols: Option<&SymbolTable>) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for &kw in KEYWORDS {
        items.push(CompletionItem {
            label: kw.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            ..Default::default()
        });
    }
    if let Some(syms) = symbols {
        for (name, (params, ret)) in &syms.functions {
            let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
            items.push(CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(format!("fn({}) -> {ret}", ps.join(", "))),
                ..Default::default()
            });
        }
        for name in syms.structs.keys() {
            items.push(CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::STRUCT),
                ..Default::default()
            });
        }
        for name in syms.enums.keys() {
            items.push(CompletionItem {
                label: name.clone(),
                kind: Some(CompletionItemKind::ENUM),
                ..Default::default()
            });
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochre_syntax::parse;

    #[test]
    fn hover_and_position_helpers() {
        let src = "fn add(a: Int, b: Int) -> Int {\n    return a + b\n}\n";
        let (prog, _) = parse(src);
        let (syms, diags) = analyze(&prog);
        assert!(diags.is_empty());

        let pos = offset_to_position(src, 3);
        assert_eq!(pos, Position::new(0, 3));
        assert_eq!(ident_at_offset(src, 4).as_deref(), Some("add"));
        let md = hover_markdown("add", &syms).unwrap();
        assert!(md.contains("fn add(Int, Int) -> Int"));
    }
}
