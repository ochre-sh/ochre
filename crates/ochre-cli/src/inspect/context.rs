//! A bounded source excerpt. Caller matching is lexical, not a call graph.
use super::{doc_lines, source, Index, Symbol, VERSION};
use clap::Args;
use ochre_syntax::{
    lexer::Lexer,
    token::{StrPart, TokenKind},
};
use serde_json::json;
use std::{collections::HashSet, path::PathBuf, process::ExitCode};

#[derive(Args)]
pub struct Context {
    symbol: String,
    /// Entry file or project directory
    path: Option<PathBuf>,
    /// Maximum estimated tokens for the context text (four UTF-8 bytes per token)
    #[arg(long, default_value_t=2000, value_parser=clap::value_parser!(u32).range(1..))]
    budget: u32,
    #[arg(long)]
    json: bool,
}

#[derive(Default)]
struct Uses {
    names: HashSet<String>,
    calls: HashSet<String>,
}

impl Uses {
    fn scan(&mut self, text: &str) {
        let (tokens, _) = Lexer::new(text).tokenize();
        for (i, token) in tokens.iter().enumerate() {
            match &token.kind {
                TokenKind::Ident(name) => {
                    self.names.insert(name.clone());
                    if matches!(tokens.get(i + 1).map(|t| &t.kind), Some(TokenKind::LParen))
                        && !matches!(
                            i.checked_sub(1).map(|n| &tokens[n].kind),
                            Some(TokenKind::Fn)
                        )
                    {
                        self.calls.insert(name.clone());
                    }
                }
                TokenKind::InterpolatedStr(parts) => {
                    for part in parts {
                        if let StrPart::Expr { source, .. } = part {
                            self.scan(source);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

struct Excerpt {
    limit: usize,
    text: String,
    omitted: Vec<String>,
}

impl Excerpt {
    fn add(&mut self, label: String, body: &str, fallback: Option<&str>) {
        let mut append = |value: &str| {
            let chunk = format!("{label}\n{value}\n\n");
            if self.text.len() + chunk.len() > self.limit {
                return false;
            }
            self.text.push_str(&chunk);
            true
        };
        if !append(body) {
            if fallback.is_some_and(append) {
                self.omitted.push(format!("{label} (body)"));
            } else {
                self.omitted.push(label);
            }
        }
    }
}

impl Index {
    fn excerpt(&self, target: &Symbol, limit: usize) -> Excerpt {
        let mut result = Excerpt {
            limit,
            text: String::new(),
            omitted: vec![],
        };
        let file = |s: &Symbol| &self.modules[s.span.file_id as usize].file;
        let label = |role: &str, s: &Symbol| format!("{role} {} {}:{}", s.id, file(s), s.line);
        let body = source(&self.sources, target.span);
        result.add(label("declaration", target), body, Some(&target.signature));
        let docs = doc_lines(
            &self.sources.get(target.span.file_id).unwrap().source,
            target.span.start,
        );
        if !docs.is_empty() {
            result.add("documentation".into(), &docs.join("\n"), None);
        }
        for d in &self.diagnostics {
            let loc = &d["location"];
            if loc["file"] != self.sources.get(target.span.file_id).unwrap().name {
                continue;
            }
            let mut msg = d["message"].as_str().unwrap_or_default().to_owned();
            if let Some(help) = d["help"].as_str() {
                msg.push_str(&format!("\nhelp: {help}"));
            }
            result.add(
                format!(
                    "diagnostic {} {}:{}",
                    d["code"].as_str().unwrap_or_default(),
                    file(target),
                    loc["line"]
                ),
                &msg,
                None,
            );
        }
        let mut uses = Uses::default();
        uses.scan(body);
        let short = target.name.rsplit('.').next().unwrap();
        let mut related = Vec::new();
        for module in &self.modules {
            for symbol in &module.symbols {
                if std::ptr::eq(symbol, target) {
                    continue;
                }
                let visible = |a: &Symbol, b: &Symbol| {
                    a.span.file_id == b.span.file_id
                        || self.modules[a.span.file_id as usize]
                            .imports
                            .iter()
                            .any(|i| i.target == *file(b))
                };
                let name = symbol.name.rsplit('.').next().unwrap();
                if visible(target, symbol)
                    && matches!(symbol.kind, "struct" | "enum")
                    && (uses.names.contains(name)
                        || target
                            .name
                            .split_once('.')
                            .is_some_and(|(owner, _)| owner == name))
                {
                    related.push((0, "type", symbol));
                } else if visible(target, symbol)
                    && uses.calls.contains(name)
                    && matches!(symbol.kind, "fn" | "method")
                {
                    related.push((2, "dependency", symbol));
                } else if visible(symbol, target) {
                    let mut other = Uses::default();
                    other.scan(source(&self.sources, symbol.span));
                    if other.calls.contains(short)
                        || (matches!(target.kind, "struct" | "enum" | "binding")
                            && other.names.contains(short))
                    {
                        if symbol.kind == "test" {
                            related.push((1, "test", symbol));
                        } else {
                            related.push((3, "possible caller", symbol));
                        }
                    }
                }
            }
        }
        related.sort_by_key(|(rank, _, _)| *rank);
        for (_, role, s) in related {
            result.add(
                label(role, s),
                source(&self.sources, s.span),
                Some(&s.signature),
            );
        }
        result
    }
}

impl Context {
    pub fn run(self) -> ExitCode {
        let index = match Index::load(self.path, self.json, true) {
            Ok(i) => i,
            Err(code) => return code,
        };
        let symbol = match index.select(&self.symbol, self.json) {
            Ok(s) => s,
            Err(code) => return code,
        };
        let excerpt = index.excerpt(symbol, (self.budget as usize).saturating_mul(4));
        let partial = !index.diagnostics.is_empty();
        let used = excerpt.text.len().div_ceil(4);
        if self.json {
            println!(
                "{}",
                json!({"schema_version":1,"compiler_version":VERSION,"ok":!partial,"partial":partial,
              "symbol":symbol.id,"file":index.modules[symbol.span.file_id as usize].file,"line":symbol.line,
              "budget":self.budget,"estimated_tokens":used,"context":excerpt.text,"omitted":excerpt.omitted,
              "diagnostic_count":index.diagnostics.len()})
            );
        } else {
            print!("{}", excerpt.text);
            eprintln!(
                "{used}/{} estimated tokens, {} omitted",
                self.budget,
                excerpt.omitted.len()
            );
            for name in excerpt.omitted {
                eprintln!("omitted {name}");
            }
            if partial {
                eprintln!("Partial project. Run ochre check for all diagnostics.");
            }
        }
        if partial {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}
