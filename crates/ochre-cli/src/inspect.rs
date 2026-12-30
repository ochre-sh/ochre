//! Project inspection uses the same linked program and symbol table as the compiler.
mod context;
use crate::{check_output::encode, load_for_analysis, resolve_entry, CheckOutput};
use clap::Args;
pub use context::Context;
use ochre_diagnostics::{SourceMap, Span};
use ochre_project::{modules::Modules, Project};
use ochre_syntax::ast::{FnDef, Item, Program, StmtKind};
use ochre_types::{display_nominal_name, SymbolTable};
use serde::Serialize;
use serde_json::json;
use std::{collections::HashMap, path::PathBuf, process::ExitCode};

#[derive(Args)]
pub struct Map {
    /// Entry file or project directory (default: nearest ochre.toml)
    path: Option<PathBuf>,
    /// Only show declarations marked export
    #[arg(long)]
    exports: bool,
    /// Emit one versioned JSON document
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct Show {
    symbol: String,
    /// Entry file or project directory (default: nearest ochre.toml)
    path: Option<PathBuf>,
    /// Omit documentation and source
    #[arg(long)]
    signature: bool,
    /// Emit one versioned JSON document
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Module {
    file: String,
    imports: Vec<Import>,
    symbols: Vec<Symbol>,
}

#[derive(Serialize)]
struct Import {
    declaration: String,
    target: String,
}

#[derive(Serialize)]
struct Symbol {
    id: String,
    kind: &'static str,
    name: String,
    signature: String,
    exported: bool,
    accessible_as: Vec<String>,
    line: usize,
    #[serde(skip)]
    span: Span,
}

struct Index {
    sources: SourceMap,
    modules: Vec<Module>,
    diagnostics: Vec<serde_json::Value>,
}

fn local(name: &str) -> &str {
    display_nominal_name(name)
        .rsplit('.')
        .next()
        .unwrap_or(name)
}

fn source(sources: &SourceMap, span: Span) -> &str {
    &sources.get(span.file_id).unwrap().source[span.start..span.end]
}

fn doc_lines(text: &str, start: usize) -> Vec<&str> {
    let prefix = &text[..start];
    let Some((before, indent)) = prefix.rsplit_once('\n') else {
        return vec![];
    };
    if !indent.trim().is_empty() {
        return vec![];
    }
    let mut lines: Vec<_> = before
        .lines()
        .rev()
        .map_while(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//"))
                .map(str::trim)
        })
        .collect();
    lines.reverse();
    lines
}

fn function_signature(f: &FnDef, owner: Option<&str>, name: &str, table: &SymbolTable) -> String {
    let (types, result) = match owner {
        Some(target) => &table.methods[&(target.to_owned(), f.name.clone())],
        None => &table.functions[&f.name],
    };
    let args = f
        .params
        .iter()
        .zip(types)
        .map(|(p, t)| format!("{}: {t}", p.name))
        .collect::<Vec<_>>()
        .join(", ");
    format!("fn {name}({args}) -> {result}")
}

fn names_at_entry(graph: &Modules) -> HashMap<&str, Vec<String>> {
    let mut names: HashMap<&str, Vec<String>> = HashMap::new();
    for (alias, exports) in &graph.root_namespaces {
        for (name, linked) in exports {
            names
                .entry(linked)
                .or_default()
                .push(format!("{alias}.{name}"));
        }
    }
    for (name, linked) in &graph.root_imports {
        names.entry(linked).or_default().push(name.clone());
    }
    for aliases in names.values_mut() {
        aliases.sort();
    }
    names
}

struct Declarations<'a> {
    sources: &'a SourceMap,
    table: Option<&'a SymbolTable>,
    names: HashMap<&'a str, Vec<String>>,
}

impl Declarations<'_> {
    fn symbol(
        &self,
        span: Span,
        linked: &str,
        kind: &'static str,
        signature: String,
        exported: bool,
    ) -> Symbol {
        let name = local(linked).to_owned();
        // Legacy imports merge unqualified names directly into the entry scope.
        let accessible_as = self.names.get(linked).cloned().unwrap_or_else(|| {
            if linked.contains('#') || (self.table.is_none() && span.file_id != 0) {
                vec![]
            } else {
                vec![name.clone()]
            }
        });
        Symbol {
            id: format!("{}:{kind}:{name}", span.file_id),
            kind,
            name,
            signature,
            exported,
            accessible_as,
            span,
            line: 0,
        }
    }

    fn signature(&self, f: &FnDef, owner: Option<&str>, name: &str) -> String {
        if let Some(table) = self.table {
            return function_signature(f, owner, name, table);
        }
        let params = f
            .params
            .iter()
            .map(|p| source(self.sources, p.span))
            .collect::<Vec<_>>()
            .join(", ");
        let result = f
            .return_type
            .as_ref()
            .map(|t| format!(" -> {}", source(self.sources, t.span)))
            .unwrap_or_default();
        format!("fn {name}({params}){result}")
    }

    fn function(&self, f: &FnDef, owner: Option<&str>) -> Symbol {
        if let Some(label) = &f.test_label {
            // A test label can also be the name of a test_* function.
            return Symbol {
                id: format!("{}:label:{label}", f.span.file_id),
                kind: "test",
                name: label.clone(),
                signature: format!("test {label:?}"),
                exported: false,
                accessible_as: vec![],
                line: 0,
                span: f.span,
            };
        }
        if let Some(target) = owner {
            let name = format!("{}.{}", local(target), f.name);
            let signature = self.signature(f, owner, &name);
            let mut method = self.symbol(f.span, target, "method", signature, false);
            method.id = format!("{}:method:{name}", f.span.file_id);
            method.name = name;
            for alias in &mut method.accessible_as {
                alias.push('.');
                alias.push_str(&f.name);
            }
            return method;
        }
        let name = local(&f.name);
        let kind = if name.starts_with("test_") {
            "test"
        } else {
            "fn"
        };
        let signature = self.signature(f, None, name);
        self.symbol(f.span, &f.name, kind, signature, f.exported)
    }

    fn visit(&self, item: &Item, modules: &mut [Module]) {
        let mut push = |s: Symbol| modules[s.span.file_id as usize].symbols.push(s);
        match item {
            Item::Fn(f) => push(self.function(f, None)),
            Item::Impl(block) => {
                for f in &block.methods {
                    push(self.function(f, Some(&block.target)));
                }
            }
            Item::Struct(s) => {
                let fields = s
                    .fields
                    .iter()
                    .map(|f| source(self.sources, f.span))
                    .collect::<Vec<_>>()
                    .join(", ");
                let signature = format!("struct {} {{ {fields} }}", local(&s.name));
                push(self.symbol(s.span, &s.name, "struct", signature, s.exported));
            }
            Item::Enum(e) => {
                let variants = e
                    .variants
                    .iter()
                    .map(|v| source(self.sources, v.span))
                    .collect::<Vec<_>>()
                    .join(", ");
                let signature = format!("enum {} {{ {variants} }}", local(&e.name));
                push(self.symbol(e.span, &e.name, "enum", signature, e.exported));
            }
            Item::Stmt(stmt) => {
                if let StmtKind::Let {
                    name, mutable, ty, ..
                } = &stmt.kind
                {
                    let keyword = if *mutable { "var" } else { "let" };
                    let annotation = ty
                        .as_ref()
                        .map(|t| format!(": {}", source(self.sources, t.span)))
                        .unwrap_or_default();
                    let signature = format!("{keyword} {}{annotation}", local(name));
                    push(self.symbol(stmt.span, name, "binding", signature, false));
                }
            }
            Item::Import { .. } => {} // Imports were resolved during loading.
        }
    }
}

impl Index {
    fn load(path: Option<PathBuf>, json: bool, recover: bool) -> Result<Self, ExitCode> {
        let output = if json {
            CheckOutput::Json
        } else {
            CheckOutput::Text
        };
        let entry = match path {
            Some(dir) if dir.is_dir() => Project::find(&dir).and_then(|p| p.entry()),
            path => resolve_entry(path),
        }
        .map_err(|err| output.failure("E0001", err))?;
        // Inspection never runs user code or downloads missing dependencies.
        let captured = std::cell::RefCell::new(Vec::new());
        let loader = if recover {
            CheckOutput::Capture(&captured)
        } else {
            output
        };
        let (sources, graph, table, diagnostics) =
            match load_for_analysis(&entry, loader, false, recover) {
                Ok((_, sources, mut graph)) => {
                    let program = Program {
                        items: std::mem::take(&mut graph.items),
                    };
                    let (table, type_errors) = ochre_types::analyze(&program);
                    let mut errors = graph.parse_errors.take().unwrap_or_default();
                    let independent = crate::independent_errors(type_errors, &errors);
                    errors.extend(independent);
                    if !recover && !errors.is_empty() {
                        return Err(output.errors(&sources, &errors, "E0200"));
                    }
                    graph.items = program.items;
                    let diagnostics = encode(&sources, &errors, "E0200");
                    (
                        sources,
                        graph,
                        errors.is_empty().then_some(table),
                        diagnostics,
                    )
                }
                Err(code) if !recover => return Err(code),
                Err(_) => {
                    let mut sources = SourceMap::new();
                    let mut graph = Modules::default();
                    let errors = graph.outline(&entry, &mut sources);
                    // The strict loader may report the same parse error using a
                    // relative path. Prefer the outline's complete parser output.
                    let mut diagnostics = encode(&sources, &errors, "E0103");
                    let has_parse_errors = errors
                        .iter()
                        .any(|d| matches!(d.code, Some("E0101" | "E0102")));
                    let mut original = captured.into_inner();
                    original.retain(|d| {
                        !(has_parse_errors && matches!(d["code"].as_str(), Some("E0101" | "E0102")))
                            && !diagnostics.contains(d)
                    });
                    original.append(&mut diagnostics);
                    let diagnostics = original;
                    (sources, graph, None, diagnostics)
                }
            };
        let mut modules: Vec<_> = graph
            .files
            .iter()
            .map(|file| Module {
                file: file.display().to_string(),
                imports: vec![],
                symbols: vec![],
            })
            .collect();
        for (span, target) in &graph.imports {
            modules[span.file_id as usize].imports.push(Import {
                declaration: source(&sources, *span).to_owned(),
                target: target.display().to_string(),
            });
        }

        let declarations = Declarations {
            sources: &sources,
            table: table.as_ref(),
            names: names_at_entry(&graph),
        };
        for item in &graph.items {
            declarations.visit(item, &mut modules);
        }
        for (id, module) in modules.iter_mut().enumerate() {
            // The linker preserves declaration order within each file.
            let text = &sources.get(id as u32).unwrap().source;
            let (mut offset, mut line) = (0, 1);
            for symbol in &mut module.symbols {
                line += text.as_bytes()[offset..symbol.span.start]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count();
                offset = symbol.span.start;
                symbol.line = line;
            }
        }
        Ok(Self {
            sources,
            modules,
            diagnostics,
        })
    }

    fn select(&self, query: &str, json: bool) -> Result<&Symbol, ExitCode> {
        let matches = self.lookup(query);
        let [symbol] = matches.as_slice() else {
            let (code, message) = if matches.is_empty() {
                (
                    "not_found",
                    format!(
                        "No declaration for {:?}. Run ochre map to list symbols.",
                        query
                    ),
                )
            } else {
                (
                    "ambiguous",
                    format!("Multiple declarations for {:?}. Choose a map ID.", query),
                )
            };
            if json {
                let candidates: Vec<_> = matches
                    .iter()
                    .map(|s| {
                        json!({
                            "id":s.id, "file": self.modules[s.span.file_id as usize].file,
                            "line":s.line, "signature":s.signature, "accessible_as":s.accessible_as,
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    json!({"schema_version":1,"compiler_version":VERSION,"ok":false,
                    "error":{"code":code,"message":message,"candidates":candidates}})
                );
            } else {
                eprintln!("{message}");
                for s in matches {
                    eprintln!(
                        "  {}  {}:{}",
                        s.id, self.modules[s.span.file_id as usize].file, s.line
                    );
                }
            }
            return Err(ExitCode::FAILURE);
        };
        Ok(symbol)
    }

    fn lookup(&self, query: &str) -> Vec<&Symbol> {
        let symbols = self.modules.iter().flat_map(|m| &m.symbols);
        if let Some(s) = symbols.clone().find(|s| s.id == query) {
            return vec![s];
        }
        let visible: Vec<_> = symbols
            .clone()
            .filter(|s| s.accessible_as.iter().any(|a| a == query))
            .collect();
        if !visible.is_empty() {
            return visible;
        }
        symbols.filter(|s| s.name == query).collect()
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

impl Map {
    pub fn run(self) -> ExitCode {
        let mut index = match Index::load(self.path, self.json, true) {
            Ok(i) => i,
            Err(code) => return code,
        };
        if self.exports {
            for module in &mut index.modules {
                module.symbols.retain(|s| s.exported);
            }
        }
        let partial = !index.diagnostics.is_empty();
        if self.json {
            println!(
                "{}",
                json!({"schema_version":1,"compiler_version":VERSION,"ok":!partial,
                "partial":partial,"diagnostics":index.diagnostics,"modules":index.modules})
            );
        } else {
            if partial {
                eprintln!("Partial map. Signatures are unchecked.");
                for d in &index.diagnostics {
                    let loc = &d["location"];
                    if let Some(file) = loc["file"].as_str() {
                        eprint!("{file}:{}:{} ", loc["line"], loc["column"]);
                    }
                    eprintln!(
                        "[{}] {}",
                        d["code"].as_str().unwrap_or_default(),
                        d["message"].as_str().unwrap_or_default()
                    );
                    if let Some(help) = d["help"].as_str() {
                        eprintln!("help: {help}");
                    }
                }
            }
            for (id, m) in index.modules.iter().enumerate() {
                println!("[{id}] {}", m.file);
                for import in &m.imports {
                    println!("  {} → {}", import.declaration, import.target);
                }
                for s in &m.symbols {
                    let prefix = if s.exported { "export " } else { "" };
                    println!("  {:>4}  {prefix}{}  [{}]", s.line, s.signature, s.id);
                }
            }
        }
        if partial {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

impl Show {
    pub fn run(self) -> ExitCode {
        let index = match Index::load(self.path, self.json, false) {
            Ok(i) => i,
            Err(code) => return code,
        };
        let symbol = match index.select(&self.symbol, self.json) {
            Ok(s) => s,
            Err(code) => return code,
        };
        let file = &index.modules[symbol.span.file_id as usize].file;
        let span = symbol.span;
        let docs = doc_lines(&index.sources.get(span.file_id).unwrap().source, span.start);
        let definition = source(&index.sources, span);
        if self.json {
            let mut report = json!({"schema_version":1,"compiler_version":VERSION,"ok":true,"file":file,"symbol":symbol});
            if !self.signature {
                report["definition"] = json!(definition);
                report["docs"] = json!(docs.join("\n"));
                report["examples"] = json!(docs
                    .iter()
                    .filter_map(|line| line.strip_prefix("Example:").map(str::trim))
                    .collect::<Vec<_>>());
            }
            println!("{report}");
        } else {
            println!("{}\n{file}:{}", symbol.signature, symbol.line);
            if !self.signature {
                for line in docs {
                    println!("{line}");
                }
                println!("\n{definition}");
            }
        }
        ExitCode::SUCCESS
    }
}
