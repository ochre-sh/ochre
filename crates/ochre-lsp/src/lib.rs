use lsp_server::{Connection, ExtractError, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument, DidOpenTextDocument,
    DidSaveTextDocument, Notification as _, PublishDiagnostics,
};
use lsp_types::request::{Completion, Formatting, GotoDefinition, HoverRequest};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionResponse,
    DiagnosticRelatedInformation, DiagnosticSeverity, GotoDefinitionResponse, Hover, HoverContents,
    HoverProviderCapability, Location, MarkupContent, MarkupKind, OneOf, Position,
    PublishDiagnosticsParams, Range, ServerCapabilities, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncOptions, TextDocumentSyncSaveOptions, TextEdit, Uri,
};
use ochre_diagnostics::{Diagnostic, Severity, SourceMap, Span};
use ochre_syntax::ast::{Item, Program};
use ochre_syntax::{format_source, parse_with_file};
use ochre_types::{analyze, SymbolTable};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

struct DocState {
    text: String,
    version: Option<i32>,
    path: Option<PathBuf>,
    symbols: SymbolTable,
    deps: HashSet<PathBuf>,
    namespaces: HashMap<String, HashMap<String, String>>,
    imports: HashMap<String, String>,
    definitions: HashMap<String, Location>,
}

#[derive(Default)]
struct WorkspaceState {
    docs: HashMap<Uri, DocState>,
    path_to_uri: HashMap<PathBuf, Uri>,
    /// `dep_path -> set of open importer URIs that directly or transitively import dep_path`.
    reverse_deps: HashMap<PathBuf, HashSet<Uri>>,
    /// `owner_uri -> (target_uri -> diagnostics emitted while checking owner_uri)`.
    diag_owners: HashMap<Uri, HashMap<Uri, Vec<lsp_types::Diagnostic>>>,
    /// Last set of URIs to which we published non-empty diagnostics (or tracked targets).
    published_uris: HashSet<Uri>,
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "var", "struct", "enum", "impl", "import", "match", "if", "else", "while", "for",
    "in", "return", "break", "continue", "spawn", "true", "false", "Ok", "Err", "Some", "None",
];

pub fn run_lsp() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (connection, io_threads) = Connection::stdio();

    let caps = serde_json::to_value(ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                save: Some(TextDocumentSyncSaveOptions::Supported(true)),
                ..Default::default()
            },
        )),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_string()]),
            ..Default::default()
        }),
        document_formatting_provider: Some(OneOf::Left(true)),
        ..Default::default()
    })?;

    let _init_params = connection.initialize(caps)?;
    let mut ws = WorkspaceState::default();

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
                        let hover = ws.docs.get(uri).and_then(|d| {
                            let off = position_to_offset(&d.text, pos);
                            let (ns, word) = qualified_ident_at_offset(&d.text, off)?;
                            let (display, lookup) = resolve_symbol_lookup(d, ns.as_deref(), &word);
                            let md = hover_markdown_for(&display, &lookup, &d.symbols)?;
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

                let req = match cast_req::<GotoDefinition>(req) {
                    Ok((id, params)) => {
                        let uri = &params.text_document_position_params.text_document.uri;
                        let pos = params.text_document_position_params.position;
                        let loc = ws.docs.get(uri).and_then(|d| {
                            let off = position_to_offset(&d.text, pos);
                            let (ns, word) = qualified_ident_at_offset(&d.text, off)?;
                            let (_, lookup) = resolve_symbol_lookup(d, ns.as_deref(), &word);
                            d.definitions
                                .get(&lookup)
                                .cloned()
                                .map(GotoDefinitionResponse::Scalar)
                        });
                        let resp = Response::new_ok(id, loc);
                        connection.sender.send(Message::Response(resp))?;
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(r)) => r,
                    Err(_) => continue,
                };

                let req = match cast_req::<Completion>(req) {
                    Ok((id, params)) => {
                        let uri = &params.text_document_position.text_document.uri;
                        let pos = params.text_document_position.position;
                        let items = match ws.docs.get(uri) {
                            Some(d) => {
                                let off = position_to_offset(&d.text, pos);
                                if let Some(ns) = namespace_prefix_at_offset(&d.text, off) {
                                    build_namespace_completions(&ns, d)
                                } else {
                                    build_doc_completions(d)
                                }
                            }
                            None => build_completions(None),
                        };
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
                        let edits = ws.docs.get(uri).and_then(|d| {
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
                        let version = Some(params.text_document.version);
                        let path = uri_to_file_path(&uri);
                        if let Some(ref p) = path {
                            ws.path_to_uri.insert(p.clone(), uri.clone());
                        }
                        ws.docs.insert(
                            uri.clone(),
                            DocState {
                                text,
                                version,
                                path: path.clone(),
                                symbols: SymbolTable::default(),
                                deps: HashSet::new(),
                                namespaces: HashMap::new(),
                                imports: HashMap::new(),
                                definitions: HashMap::new(),
                            },
                        );
                        recheck_affected(&connection, &mut ws, &uri, path.as_deref())?;
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(n)) => n,
                    Err(_) => continue,
                };

                let notif = match cast_notif::<DidChangeTextDocument>(notif) {
                    Ok(params) => {
                        let uri = params.text_document.uri;
                        let new_ver = params.text_document.version;
                        // Ignore stale / out-of-order document versions.
                        if let Some(existing) = ws.docs.get(&uri) {
                            if let Some(prev_ver) = existing.version {
                                if new_ver <= prev_ver {
                                    continue;
                                }
                            }
                        }
                        if let Some(change) = params.content_changes.into_iter().last() {
                            let path = ws
                                .docs
                                .get(&uri)
                                .and_then(|d| d.path.clone())
                                .or_else(|| uri_to_file_path(&uri));
                            if let Some(ref p) = path {
                                ws.path_to_uri.insert(p.clone(), uri.clone());
                            }
                            if let Some(doc) = ws.docs.get_mut(&uri) {
                                doc.text = change.text;
                                doc.version = Some(new_ver);
                            } else {
                                ws.docs.insert(
                                    uri.clone(),
                                    DocState {
                                        text: change.text,
                                        version: Some(new_ver),
                                        path: path.clone(),
                                        symbols: SymbolTable::default(),
                                        deps: HashSet::new(),
                                        namespaces: HashMap::new(),
                                        imports: HashMap::new(),
                                        definitions: HashMap::new(),
                                    },
                                );
                            }
                            recheck_affected(&connection, &mut ws, &uri, path.as_deref())?;
                        }
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(n)) => n,
                    Err(_) => continue,
                };

                let notif = match cast_notif::<DidSaveTextDocument>(notif) {
                    Ok(params) => {
                        let uri = params.text_document.uri;
                        if let Some(saved_text) = params.text {
                            if let Some(doc) = ws.docs.get_mut(&uri) {
                                doc.text = saved_text;
                            }
                        }
                        let path = ws
                            .docs
                            .get(&uri)
                            .and_then(|d| d.path.clone())
                            .or_else(|| uri_to_file_path(&uri));
                        if ws.docs.contains_key(&uri) {
                            recheck_affected(&connection, &mut ws, &uri, path.as_deref())?;
                        }
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(n)) => n,
                    Err(_) => continue,
                };

                let notif = match cast_notif::<DidCloseTextDocument>(notif) {
                    Ok(params) => {
                        let uri = params.text_document.uri;
                        let closed_path = ws
                            .docs
                            .remove(&uri)
                            .and_then(|d| {
                                for dep in d.deps {
                                    if let Some(set) = ws.reverse_deps.get_mut(&dep) {
                                        set.remove(&uri);
                                    }
                                }
                                d.path
                            })
                            .or_else(|| uri_to_file_path(&uri));
                        if let Some(ref p) = closed_path {
                            if ws.path_to_uri.get(p) == Some(&uri) {
                                ws.path_to_uri.remove(p);
                            }
                        }
                        let mut dirty_targets: HashSet<Uri> = HashSet::new();
                        dirty_targets.insert(uri.clone());
                        if let Some(prev_owned) = ws.diag_owners.remove(&uri) {
                            dirty_targets.extend(prev_owned.into_keys());
                        }
                        // Re-check any open importers that depended on the closed document so they
                        // immediately reflect disk state (including file deletion).
                        if let Some(ref p) = closed_path {
                            let affected = collect_transitive_importers(&ws, p);
                            for imp_uri in affected {
                                if ws.docs.contains_key(&imp_uri) {
                                    let changed = check_single_doc(&mut ws, &imp_uri);
                                    dirty_targets.extend(changed);
                                }
                            }
                        }
                        publish_dirty_targets(&connection, &mut ws, &dirty_targets)?;
                        continue;
                    }
                    Err(ExtractError::MethodMismatch(n)) => n,
                    Err(_) => continue,
                };

                let _notif = match cast_notif::<DidChangeWatchedFiles>(notif) {
                    Ok(params) => {
                        let mut to_recheck: Vec<Uri> = Vec::new();
                        let mut seen_recheck: HashSet<Uri> = HashSet::new();
                        for change in params.changes {
                            // Open editor buffers always take precedence over external disk changes.
                            if ws.docs.contains_key(&change.uri) {
                                continue;
                            }
                            let Some(path) = uri_to_file_path(&change.uri) else {
                                continue;
                            };
                            if ws.path_to_uri.contains_key(&path) {
                                continue;
                            }
                            for imp_uri in collect_transitive_importers(&ws, &path) {
                                if ws.docs.contains_key(&imp_uri)
                                    && seen_recheck.insert(imp_uri.clone())
                                {
                                    to_recheck.push(imp_uri);
                                }
                            }
                            let is_project_meta = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .is_some_and(|n| matches!(n, "ochre.toml" | "ochre.lock"))
                                || path
                                    .components()
                                    .any(|c| c.as_os_str() == ".ochre");
                            if is_project_meta {
                                for doc_uri in ws.docs.keys() {
                                    if seen_recheck.insert(doc_uri.clone()) {
                                        to_recheck.push(doc_uri.clone());
                                    }
                                }
                            }
                        }
                        if !to_recheck.is_empty() {
                            let mut dirty_targets: HashSet<Uri> = HashSet::new();
                            for imp_uri in to_recheck {
                                dirty_targets.extend(check_single_doc(&mut ws, &imp_uri));
                            }
                            publish_dirty_targets(&connection, &mut ws, &dirty_targets)?;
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

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~' | b':');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    // Lexical normalization first so `..` segments are resolved before ancestor lookup.
    let mut lex = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                lex.pop();
            }
            other => lex.push(other.as_os_str()),
        }
    }
    // Canonicalize the deepest existing ancestor so missing/deleted files under symlinked
    // directories produce the exact same key before creation, while present, and after deletion.
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = lex.as_path();
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        if let Some(parent) = cur.parent() {
            if let Ok(canon_parent) = std::fs::canonicalize(parent) {
                let mut out = canon_parent;
                for seg in tail.into_iter().rev() {
                    out.push(seg);
                }
                return out;
            }
            cur = parent;
        } else {
            break;
        }
    }
    lex
}

fn uri_to_file_path(uri: &Uri) -> Option<PathBuf> {
    let raw = uri.as_str();
    let rest = raw
        .strip_prefix("file://localhost")
        .or_else(|| raw.strip_prefix("file://"))?;
    let decoded = percent_decode(rest);
    #[cfg(windows)]
    let decoded = {
        let b = decoded.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
            decoded[1..].to_string()
        } else {
            decoded
        }
    };
    Some(normalize_path(Path::new(&decoded)))
}

fn file_path_to_uri(path: &Path) -> Option<Uri> {
    let norm = normalize_path(path);
    let path_str = norm.to_string_lossy().replace('\\', "/");
    let encoded = percent_encode_path(&path_str);
    let s = if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    };
    s.parse::<Uri>().ok()
}

fn collect_transitive_importers(ws: &WorkspaceState, dep_path: &Path) -> Vec<Uri> {
    let mut result = Vec::new();
    let mut seen_uris: HashSet<Uri> = HashSet::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let norm = normalize_path(dep_path);
    seen_paths.insert(norm.clone());
    queue.push_back(norm);

    while let Some(p) = queue.pop_front() {
        if let Some(importers) = ws.reverse_deps.get(&p) {
            for imp_uri in importers {
                if seen_uris.insert(imp_uri.clone()) {
                    result.push(imp_uri.clone());
                    if let Some(imp_path) = ws.docs.get(imp_uri).and_then(|d| d.path.clone()) {
                        if seen_paths.insert(imp_path.clone()) {
                            queue.push_back(imp_path);
                        }
                    }
                }
            }
        }
    }
    result
}

fn recheck_affected(
    connection: &Connection,
    ws: &mut WorkspaceState,
    changed_uri: &Uri,
    changed_path: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut dirty_targets = check_single_doc(ws, changed_uri);
    if let Some(p) = changed_path {
        let importers = collect_transitive_importers(ws, p);
        for imp_uri in importers {
            if &imp_uri != changed_uri && ws.docs.contains_key(&imp_uri) {
                let more = check_single_doc(ws, &imp_uri);
                dirty_targets.extend(more);
            }
        }
    }
    publish_dirty_targets(connection, ws, &dirty_targets)
}

fn load_imported_module(
    ws: &WorkspaceState,
    file: &Path,
    import_span: Span,
    visited: &mut HashSet<PathBuf>,
    recorded_deps: &mut HashSet<PathBuf>,
    sources: &mut SourceMap,
    file_uris: &mut HashMap<u32, Uri>,
    out_items: &mut Vec<Item>,
    parse_diags: &mut Vec<Diagnostic>,
) {
    let norm = normalize_path(file);
    recorded_deps.insert(norm.clone());
    if !visited.insert(norm.clone()) {
        return;
    }

    // Open editor buffers take precedence over stale disk contents (including unsaved new files).
    let (src, target_uri) = if let Some(open_uri) = ws.path_to_uri.get(&norm) {
        if let Some(doc) = ws.docs.get(open_uri) {
            (doc.text.clone(), Some(open_uri.clone()))
        } else {
            return;
        }
    } else {
        match std::fs::read_to_string(&norm) {
            Ok(disk_src) => (disk_src, file_path_to_uri(&norm)),
            Err(_) => {
                parse_diags.push(Diagnostic::error(
                    format!("could not read imported file `{}`", file.display()),
                    import_span,
                ));
                return;
            }
        }
    };

    let file_id = sources.add_file(norm.display().to_string(), src.clone());
    if let Some(u) = target_uri {
        file_uris.insert(file_id, u);
    }
    let (prog, mut diags) = parse_with_file(&src, file_id);
    parse_diags.append(&mut diags);

    let base_dir = norm.parent().unwrap_or_else(|| Path::new("."));
    let mut local_items = Vec::new();
    for item in prog.items {
        match item {
            Item::Import { path, span, .. } => {
                load_imported_module(
                    ws,
                    &match resolve_module(ws, base_dir, &path, recorded_deps) {
                        Ok(file) => file,
                        Err(message) => {
                            parse_diags.push(Diagnostic::error(message, span));
                            continue;
                        }
                    },
                    span,
                    visited,
                    recorded_deps,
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

fn resolve_module(
    ws: &WorkspaceState,
    base: &Path,
    name: &str,
    deps: &mut HashSet<PathBuf>,
) -> Result<PathBuf, String> {
    ochre_project::resolve_with(base, name, false, |file| {
        let path = normalize_path(file);
        let open = ws.path_to_uri.contains_key(&path);
        deps.insert(path);
        open || file.is_file()
    })
}

fn check_single_doc(ws: &mut WorkspaceState, uri: &Uri) -> HashSet<Uri> {
    let Some(text) = ws.docs.get(uri).map(|d| d.text.clone()) else {
        return HashSet::new();
    };
    let root_path = ws
        .docs
        .get(uri)
        .and_then(|d| d.path.clone())
        .or_else(|| uri_to_file_path(uri));

    let mut sources = SourceMap::new();
    let mut file_uris: HashMap<u32, Uri> = HashMap::new();
    let (full_prog, mut diags, recorded_deps, namespaces, imports, raw_defs) =
        if let Some(path) = root_path
            .as_ref()
            .filter(|p| ochre_project::modules::edition(p))
        {
            let mut modules = ochre_project::modules::Modules::default();
            let result = modules.load(path, text.clone(), &mut sources, false, &|p| {
                ws.path_to_uri
                    .get(&normalize_path(p))
                    .and_then(|u| ws.docs.get(u))
                    .map(|d| d.text.clone())
            });
            for (id, p) in modules.files.iter().enumerate() {
                if let Some(u) = file_path_to_uri(p) {
                    file_uris.insert(id as u32, u);
                }
            }
            file_uris.insert(0, uri.clone());
            (
                Program {
                    items: modules.items,
                },
                result.err().into_iter().collect::<Vec<_>>(),
                modules.watched,
                modules.root_namespaces,
                modules.root_imports,
                modules.definitions,
            )
        } else {
            let root_id = sources.add_file(uri.as_str().to_string(), text.clone());
            file_uris.insert(root_id, uri.clone());
            let (root_prog, mut diags) = parse_with_file(&text, root_id);

            let mut merged_items = Vec::new();
            let mut visited = HashSet::new();
            let mut recorded_deps = HashSet::new();
            if let Some(ref p) = root_path {
                visited.insert(p.clone());
            }

            let mut local_items = Vec::new();
            for item in root_prog.items {
                match item {
                    Item::Import { path, span, .. } => {
                        if let Some(ref rp) = root_path {
                            let base = rp.parent().unwrap_or_else(|| Path::new("."));
                            load_imported_module(
                                ws,
                                &match resolve_module(ws, base, &path, &mut recorded_deps) {
                                    Ok(file) => file,
                                    Err(message) => {
                                        diags.push(Diagnostic::error(message, span));
                                        continue;
                                    }
                                },
                                span,
                                &mut visited,
                                &mut recorded_deps,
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
            let mut raw_defs = HashMap::new();
            for item in &merged_items {
                match item {
                    Item::Fn(f) if f.test_label.is_none() => {
                        raw_defs.insert(f.name.clone(), f.name_span);
                    }
                    Item::Struct(s) => {
                        raw_defs.insert(s.name.clone(), s.name_span);
                    }
                    Item::Enum(e) => {
                        raw_defs.insert(e.name.clone(), e.name_span);
                    }
                    _ => {}
                }
            }
            let full_prog = Program {
                items: merged_items,
            };

            (
                full_prog,
                diags,
                recorded_deps,
                HashMap::new(),
                HashMap::new(),
                raw_defs,
            )
        };
    let (symbols, type_diags) = if diags.is_empty() {
        analyze(&full_prog)
    } else {
        (SymbolTable::default(), Vec::new())
    };
    diags.extend(type_diags);

    let mut definitions = HashMap::new();
    for (name, span) in raw_defs {
        if let Some(target_uri) = file_uris.get(&span.file_id).cloned() {
            let src_text = sources
                .get(span.file_id)
                .map(|f| f.source.as_str())
                .unwrap_or("");
            let range = Range::new(
                offset_to_position(src_text, span.start),
                offset_to_position(src_text, span.end),
            );
            definitions.insert(name, Location::new(target_uri, range));
        }
    }

    // Update reverse dependency graph for `uri`
    let old_deps = ws
        .docs
        .get_mut(uri)
        .map(|d| {
            d.symbols = symbols;
            d.namespaces = namespaces;
            d.imports = imports;
            d.definitions = definitions;
            std::mem::replace(&mut d.deps, recorded_deps.clone())
        })
        .unwrap_or_default();
    for removed in old_deps.difference(&recorded_deps) {
        if let Some(set) = ws.reverse_deps.get_mut(removed) {
            set.remove(uri);
        }
    }
    for added in &recorded_deps {
        ws.reverse_deps
            .entry(added.clone())
            .or_default()
            .insert(uri.clone());
    }

    // Group diagnostics emitted while checking `uri` by originating file URI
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

        let related_information = if d.related.is_empty() {
            None
        } else {
            let mut infos = Vec::new();
            for (rel_span, rel_msg) in d.related {
                if let Some(rel_uri) = file_uris.get(&rel_span.file_id) {
                    let rel_src = sources
                        .get(rel_span.file_id)
                        .map(|f| f.source.as_str())
                        .unwrap_or("");
                    let rs = offset_to_position(rel_src, rel_span.start);
                    let re = offset_to_position(rel_src, rel_span.end.max(rel_span.start));
                    infos.push(DiagnosticRelatedInformation {
                        location: Location {
                            uri: rel_uri.clone(),
                            range: Range::new(rs, re),
                        },
                        message: rel_msg,
                    });
                }
            }
            if infos.is_empty() { None } else { Some(infos) }
        };

        by_uri
            .entry(target_uri)
            .or_default()
            .push(lsp_types::Diagnostic {
                range: Range::new(start, end),
                severity: Some(severity),
                source: Some("ochre".to_string()),
                code: d.code.map(|code| lsp_types::NumberOrString::String(code.into())),
                message: match d.help {
                    Some(help) => format!("{}\nhelp: {help}", d.message),
                    None => d.message,
                },
                related_information,
                ..Default::default()
            });
    }

    let mut dirty_targets: HashSet<Uri> = by_uri.keys().cloned().collect();
    if let Some(prev_owned) = ws.diag_owners.insert(uri.clone(), by_uri) {
        dirty_targets.extend(prev_owned.into_keys());
    }
    dirty_targets
}

fn publish_dirty_targets(
    connection: &Connection,
    ws: &mut WorkspaceState,
    dirty_targets: &HashSet<Uri>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Deterministic publish order by URI string
    let ordered: BTreeMap<String, Uri> = dirty_targets
        .iter()
        .map(|u| (u.as_str().to_string(), u.clone()))
        .collect();

    for (_, target_uri) in ordered {
        let mut merged: Vec<lsp_types::Diagnostic> = Vec::new();
        let mut seen: HashSet<(u32, u32, u32, u32, String)> = HashSet::new();

        for owned in ws.diag_owners.values() {
            if let Some(diags) = owned.get(&target_uri) {
                for d in diags {
                    let key = (
                        d.range.start.line,
                        d.range.start.character,
                        d.range.end.line,
                        d.range.end.character,
                        d.message.clone(),
                    );
                    if seen.insert(key) {
                        merged.push(d.clone());
                    }
                }
            }
        }

        let had_published = ws.published_uris.contains(&target_uri);
        if merged.is_empty() {
            ws.published_uris.remove(&target_uri);
            if !had_published && !ws.docs.contains_key(&target_uri) {
                continue;
            }
        } else {
            ws.published_uris.insert(target_uri.clone());
        }

        let version = ws.docs.get(&target_uri).and_then(|d| d.version);
        let params = PublishDiagnosticsParams {
            uri: target_uri,
            diagnostics: merged,
            version,
        };
        let notif = Notification::new(PublishDiagnostics::METHOD.to_string(), params);
        connection.sender.send(Message::Notification(notif))?;
    }
    Ok(())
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

pub fn qualified_ident_at_offset(text: &str, offset: usize) -> Option<(Option<String>, String)> {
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
    let word = text[start..end].to_string();
    let ns = if start >= 2 && bytes[start - 1] == b'.' && is_ident_char(bytes[start - 2]) {
        let mut ns_start = start - 2;
        while ns_start > 0 && is_ident_char(bytes[ns_start - 1]) {
            ns_start -= 1;
        }
        Some(text[ns_start..start - 1].to_string())
    } else {
        None
    };
    Some((ns, word))
}

fn namespace_prefix_at_offset(text: &str, offset: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = offset.min(bytes.len());
    while i > 0 && is_ident_char(bytes[i - 1]) {
        i -= 1;
    }
    if i >= 2 && bytes[i - 1] == b'.' && is_ident_char(bytes[i - 2]) {
        let mut start = i - 2;
        while start > 0 && is_ident_char(bytes[start - 1]) {
            start -= 1;
        }
        return Some(text[start..i - 1].to_string());
    }
    None
}

fn resolve_symbol_lookup(doc: &DocState, ns: Option<&str>, word: &str) -> (String, String) {
    if let Some(alias) = ns {
        if let Some(target) = doc.namespaces.get(alias).and_then(|api| api.get(word)) {
            return (format!("{alias}.{word}"), target.clone());
        }
    }
    if let Some(target) = doc.imports.get(word) {
        return (word.to_string(), target.clone());
    }
    (word.to_string(), word.to_string())
}

pub fn hover_markdown(word: &str, symbols: &SymbolTable) -> Option<String> {
    hover_markdown_for(word, word, symbols)
}

pub fn hover_markdown_for(display: &str, lookup: &str, symbols: &SymbolTable) -> Option<String> {
    if let Some((params, ret)) = symbols.functions.get(lookup) {
        let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
        return Some(format!(
            "```ochre\nfn {display}({}) -> {ret}\n```",
            ps.join(", ")
        ));
    }
    if let Some(fields) = symbols.structs.get(lookup) {
        let body: Vec<String> = fields
            .iter()
            .map(|(n, t)| format!("    {n}: {t},"))
            .collect();
        return Some(format!(
            "```ochre\nstruct {display} {{\n{}\n}}\n```",
            body.join("\n")
        ));
    }
    if let Some(variants) = symbols.enums.get(lookup) {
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
        return Some(format!(
            "```ochre\nenum {display} {{\n{}\n}}\n```",
            body.join("\n")
        ));
    }
    None
}

fn is_mangled_internal(name: &str) -> bool {
    name.rsplit_once('#')
        .is_some_and(|(_, suffix)| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

fn build_namespace_completions(ns: &str, doc: &DocState) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let Some(api) = doc.namespaces.get(ns) else {
        return items;
    };
    let mut keys: Vec<_> = api.keys().collect();
    keys.sort();
    for export_name in keys {
        let target = &api[export_name];
        if let Some((params, ret)) = doc.symbols.functions.get(target) {
            let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
            items.push(CompletionItem {
                label: export_name.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(format!("fn({}) -> {ret}", ps.join(", "))),
                ..Default::default()
            });
        } else if doc.symbols.structs.contains_key(target) {
            items.push(CompletionItem {
                label: export_name.clone(),
                kind: Some(CompletionItemKind::STRUCT),
                ..Default::default()
            });
        } else if doc.symbols.enums.contains_key(target) {
            items.push(CompletionItem {
                label: export_name.clone(),
                kind: Some(CompletionItemKind::ENUM),
                ..Default::default()
            });
        }
    }
    items
}

fn build_doc_completions(doc: &DocState) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for &kw in KEYWORDS {
        items.push(CompletionItem {
            label: kw.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            ..Default::default()
        });
    }
    let mut ns_names: Vec<_> = doc.namespaces.keys().collect();
    ns_names.sort();
    for ns in ns_names {
        items.push(CompletionItem {
            label: ns.clone(),
            kind: Some(CompletionItemKind::MODULE),
            ..Default::default()
        });
    }
    for (name, (params, ret)) in &doc.symbols.functions {
        if is_mangled_internal(name) {
            continue;
        }
        let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
        items.push(CompletionItem {
            label: name.clone(),
            kind: Some(CompletionItemKind::FUNCTION),
            detail: Some(format!("fn({}) -> {ret}", ps.join(", "))),
            ..Default::default()
        });
    }
    for name in doc.symbols.structs.keys() {
        if is_mangled_internal(name) {
            continue;
        }
        items.push(CompletionItem {
            label: name.clone(),
            kind: Some(CompletionItemKind::STRUCT),
            ..Default::default()
        });
    }
    for name in doc.symbols.enums.keys() {
        if is_mangled_internal(name) {
            continue;
        }
        items.push(CompletionItem {
            label: name.clone(),
            kind: Some(CompletionItemKind::ENUM),
            ..Default::default()
        });
    }
    // Include selectively imported symbols under their local names
    for (local, target) in &doc.imports {
        if local == target || !is_mangled_internal(target) {
            continue;
        }
        if let Some((params, ret)) = doc.symbols.functions.get(target) {
            let ps: Vec<String> = params.iter().map(|t| t.to_string()).collect();
            items.push(CompletionItem {
                label: local.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(format!("fn({}) -> {ret}", ps.join(", "))),
                ..Default::default()
            });
        } else if doc.symbols.structs.contains_key(target) {
            items.push(CompletionItem {
                label: local.clone(),
                kind: Some(CompletionItemKind::STRUCT),
                ..Default::default()
            });
        } else if doc.symbols.enums.contains_key(target) {
            items.push(CompletionItem {
                label: local.clone(),
                kind: Some(CompletionItemKind::ENUM),
                ..Default::default()
            });
        }
    }
    items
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
    fn method_diagnostic_includes_code_and_help() {
        let mut ws = WorkspaceState::default();
        let path = std::env::temp_dir().join("ochre-method-typo.och");
        let uri = file_path_to_uri(&path).unwrap();
        ws.docs.insert(uri.clone(), DocState {
            text: r#"say("abc".start_with("a"))"#.into(),
            version: None,
            path: Some(path),
            symbols: SymbolTable::default(),
            deps: HashSet::new(),
            namespaces: HashMap::new(),
            imports: HashMap::new(),
            definitions: HashMap::new(),
        });
        check_single_doc(&mut ws, &uri);
        let diagnostic = &ws.diag_owners[&uri][&uri][0];
        assert_eq!(diagnostic.code, Some(lsp_types::NumberOrString::String("E0205".into())));
        assert!(diagnostic.message.contains("did you mean `starts_with`?"));
    }

    #[test]
    fn extensionless_import_tracks_unsaved_candidates() {
        let mut ws = WorkspaceState::default();
        let base = std::env::temp_dir().join("ochre-overlay-test");
        let mut deps = HashSet::new();
        let source = normalize_path(&base.join("team.och"));
        let exact = normalize_path(&base.join("team"));
        ws.path_to_uri.insert(source.clone(), file_path_to_uri(&source).unwrap());
        let selected = resolve_module(&ws, &base, "team", &mut deps).unwrap();
        assert_eq!(normalize_path(&selected), source);
        assert!(deps.contains(&exact) && deps.contains(&source));
        ws.path_to_uri.insert(exact.clone(), file_path_to_uri(&exact).unwrap());
        let selected = resolve_module(&ws, &base, "team", &mut deps).unwrap();
        assert_eq!(normalize_path(&selected), exact);
    }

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
