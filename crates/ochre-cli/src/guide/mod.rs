mod methods;
mod topics;

use clap::Args;
use ochre_syntax::ast::Program;
use ochre_types::TypeChecker;
use serde::Serialize;
use serde_json::json;
use std::process::ExitCode;
use topics::{Topic, TOPICS};

#[derive(Args)]
pub struct Guide {
    /// Topic, std, or built-in name. Omit for a quick start and topic index.
    topic: Vec<String>,
    /// Find topics and built-ins by a case-insensitive substring
    #[arg(long, value_name = "TEXT", conflicts_with = "topic")]
    search: Option<String>,
    /// Emit a versioned JSON document on stdout
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Function {
    name: String,
    parameters: Vec<String>,
    returns: String,
    note: Option<&'static str>,
}

// The symbol table records wildcards for calls with extra rules in check_builtin_call.
fn note(name: &str) -> Option<&'static str> {
    Some(match name {
        "say" | "println" => "Print a value followed by a newline.",
        "print" => "Print a value without a newline.",
        "str" => "Convert a value to text.",
        "type_of" => "Return the runtime type name.",
        "assert" => "Fail if the condition is false.",
        "args" => "Get the arguments passed to the script.",
        "env" => "Look up an environment variable by name.",
        "clock" => "Get seconds since the Unix epoch.",
        "sleep" => "Pause the current task for a number of milliseconds.",
        "channel" => "Create a channel. Its element type is inferred from use.",
        "close" => "Close a channel to further sends.",
        "input" => "Display a prompt and read input.",
        "read_line" => "Read a line from standard input. EOF yields Ok(None).",
        "read_file" => "Read a text file by path.",
        "read_lines" => "Read a text file as a list of lines.",
        "write_file" => "Write text to a path, replacing existing contents.",
        "append_file" => "Append text to a file by path.",
        "json_parse" => "Parse JSON text. Use as_* to check the decoded value.",
        "json_stringify" => "Encode a value as JSON text.",
        "as_list" | "as_map" => "Check the container. Extract each nested value separately.",
        "as_bool" | "as_str" | "as_int" | "as_float" => {
            "Check and extract a dynamic value. Handle the Result."
        }
        "parse_int" | "parse_float" => "Parse numeric text. Invalid input returns Err.",
        "is_finite" => "Return false for infinity and NaN.",
        "keys" => "Return the map keys as strings.",
        "starts_with" => "Check whether text begins with a prefix.",
        "ends_with" => "Check whether text ends with a suffix.",
        "strip_prefix" => "Remove one matching prefix or return None.",
        "strip_suffix" => "Remove one matching suffix or return None.",
        "split_once" => "Split at the first separator, returning one part if absent. An empty separator matches at the start.",
        "slice" => "Select Unicode scalars from start inclusive to end exclusive. Bounds clamp to the text and reversed ranges are empty.",
        "join_strings" => "Join a list of strings with a separator. Also available as parts.join(separator).",
        "split" => "Split text on a separator. An empty separator selects Unicode scalars.",
        "trim" => "Remove surrounding whitespace.",
        "len" => "Accepts a string, list or map.",
        "contains" => "Search a string, list or map keys.",
        "push" => "The value must match the list element type.",
        "map" => "The callback maps each element to a new value. For key-value maps see `ochre guide maps`.",
        "filter" => "The predicate takes one element and returns Bool.",
        "reduce" => "Pass a list, initial accumulator and (accumulator, element) callback.",
        "send" => "The message must match the channel's element type.",
        "recv" => "Returns an optional channel element.",
        "join" => "Returns the task's result.",
        "http_serve" => "Pass a port and a request-map to response-map handler.",
        "int" => "Accepts Int, Float, Str or Bool.",
        "float" => "Accepts Int, Float or Str.",
        "eprintln" => "The argument is optional.",
        "exit" => "Use an exit code from 0 to 255.",
        _ => return None,
    })
}

fn builtins() -> Vec<Function> {
    let mut checker = TypeChecker::new();
    // Some shadowable built-ins are installed only during program registration.
    checker.check_program(&Program { items: Vec::new() });
    let mut functions: Vec<_> = checker
        .symbol_table()
        .functions
        .into_iter()
        .map(|(name, (params, ret))| Function {
            note: note(&name),
            name,
            parameters: params.iter().map(ToString::to_string).collect(),
            returns: ret.to_string(),
        })
        .collect();
    functions.sort_by(|a, b| a.name.cmp(&b.name));
    functions
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
const STD: &str =
    "Built-in functions and methods. _ is a type placeholder. <dynamic> needs checked extraction.";

// Resolve common vocabulary without shadowing exact built-ins such as map.
const ALIASES: &[(&str, &str)] = &[
    ("division", "arithmetic"),
    ("integer division", "arithmetic"),
    ("round up", "arithmetic"),
    ("divide", "arithmetic"),
    ("rounding", "arithmetic"),
    ("modulo", "arithmetic"),
    ("remainder", "arithmetic"),
    ("/", "arithmetic"),
    ("%", "arithmetic"),
    ("struct", "types"),
    ("structs", "types"),
    ("struct defaults", "types"),
    ("default fields", "types"),
    ("default values", "types"),
    ("field defaults", "types"),
    ("defaults", "types"),
    ("records", "types"),
    ("set", "sets"),
    ("membership", "sets"),
    ("deduplication", "sets"),
    ("hashset", "sets"),
    ("map syntax", "collections"),
    ("maps", "collections"),
    ("dict", "collections"),
    ("operator", "operators"),
    ("dictionary", "collections"),
    ("lists", "collections"),
    ("option", "errors"),
    ("result", "errors"),
    ("string", "strings"),
];

impl Guide {
    pub fn run(self) -> ExitCode {
        let search = self.search.is_some();
        let query = self
            .search
            .unwrap_or_else(|| self.topic.join(" "))
            .trim()
            .to_lowercase();
        let index = query.is_empty() || (!search && query == "list");
        let search = search && !index;
        let all_functions = !search && query == "std";
        let normalized = query
            .replace(['_', '-'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let alias = ALIASES
            .iter()
            .find(|(word, _)| *word == normalized)
            .map(|(_, topic)| *topic);
        let topics: Vec<&Topic> = TOPICS
            .iter()
            .filter(|t| {
                if search {
                    alias == Some(t.name)
                        || [t.name, t.summary, t.detail, t.example]
                            .iter()
                            .any(|s| s.to_lowercase().contains(&query))
                        || t.functions.iter().any(|name| name.contains(&query))
                } else {
                    index || t.name == query || alias == Some(t.name)
                }
            })
            .collect();
        let detail = !index && !search && !topics.is_empty();
        let mut functions = builtins();
        functions.retain(|f| {
            if search {
                f.name.contains(&query) || f.note.is_some_and(|n| n.to_lowercase().contains(&query))
            } else if detail {
                topics[0].functions.contains(&f.name.as_str())
            } else {
                all_functions || f.name == query
            }
        });

        let catalog = methods::catalog();
        let methods: Vec<_> = catalog
            .iter()
            .filter(|m| {
                let qualified = format!("{}.{}", m.receiver.to_lowercase(), m.name);
                if search {
                    qualified.contains(&query) || m.note.to_lowercase().contains(&query)
                } else if detail {
                    match topics[0].name {
                        "strings" => m.receiver == "Str",
                        "collections" => m.receiver != "Str",
                        _ => false,
                    }
                } else {
                    all_functions
                        || query == "methods"
                        || query == m.name
                        || query == qualified
                        || query == format!(".{}", m.name)
                }
            })
            .collect();

        if topics.is_empty() && functions.is_empty() && methods.is_empty() {
            let suggestion = ochre_types::spelling_hint(
                &query,
                TOPICS
                    .iter()
                    .map(|t| t.name)
                    .chain(catalog.iter().map(|m| m.name))
                    .chain(ALIASES.iter().map(|(word, _)| *word))
                    .chain(ochre_vm::stdlib::BUILTIN_NAMES.iter().copied()),
            );
            let mut message = format!(
                "No guide entry for {query:?}. Run ochre guide list or ochre guide --search TEXT."
            );
            if let Some(name) = suggestion {
                message.push_str(&format!(" Did you mean `ochre guide {name}`?"));
            }
            if self.json {
                println!(
                    "{}",
                    json!({"schema_version":1,"compiler_version":VERSION,"ok":false,"error":{"code":"not_found","message":message,"suggestion":suggestion}})
                );
            } else {
                eprintln!("{message}");
            }
            return ExitCode::FAILURE;
        }

        if self.json {
            let mut entries: Vec<_> = topics
                .iter()
                .map(|t| {
                    if detail {
                        let mut entry = json!(t);
                        if t.name == "targets" {
                            entry["compatibility"] = json!(crate::targets::table());
                        }
                        entry
                    } else {
                        json!({"name":t.name,"summary":t.summary})
                    }
                })
                .collect();
            if index {
                entries.push(json!({"name":"std","summary":STD}));
            }
            println!(
                "{}",
                json!({
                    "schema_version":1, "compiler_version":VERSION, "ok":true,
                    "topics":entries, "functions":functions, "methods":methods
                })
            );
        } else {
            println!("Ochre {VERSION} · Offline guide");
            if index {
                println!("\nSave this in main.och and run ochre run main.och\n\n    say(\"Hello, Ochre!\")\n");
            }
            for t in topics {
                if detail {
                    println!("\n{}\n\n{}\n", t.summary, t.detail);
                    if t.name == "targets" {
                        println!("{}\n", crate::targets::table());
                    }
                    if let Some(module) = &t.module {
                        println!("{}\n{}\n\nsrc/main.och", module.path, module.source);
                    }
                    println!("{}\n\nOutput\n{}", t.example, t.stdout);
                } else {
                    println!("  {:<14} {}", t.name, t.summary);
                }
            }
            if index {
                println!("  {:<14} {}\n\nTry ochre guide basics, ochre guide json_parse or ochre guide --search file.", "std", STD);
            }
            if !methods.is_empty() {
                println!("\nMethods (ochre guide methods)");
                for m in methods {
                    println!("  {}.{}  {}\n    {}", m.receiver, m.name, m.example, m.note);
                }
            }
            if !functions.is_empty() {
                println!("\n{STD}");
                for f in functions {
                    println!(
                        "  {}({}) -> {}  {}",
                        f.name,
                        f.parameters.join(", "),
                        f.returns,
                        f.note.unwrap_or("")
                    );
                }
            }
        }
        ExitCode::SUCCESS
    }
}
