# Offline guide · Alpha.9 development

The development CLI carries the lessons and standard library index inside the executable. You can run the guide outside a project with no internet connection. The published alpha.8 binary does not include this command.

From the repository root, try the development build without replacing your installed CLI.

```sh
cargo run --locked -p ochre-cli -- guide
cargo run --locked -p ochre-cli -- guide json
cargo run --locked -p ochre-cli -- guide json_parse --json
```

## Choose how much to read

| Command | Result |
| --- | --- |
| `ochre guide` or `ochre guide list` | A first script and the topic index |
| `ochre guide basics` | Bindings, functions and execution order |
| `ochre guide types` | Records, annotations and inference |
| `ochre guide errors` | Handling failure and choosing a fallback |
| `ochre guide strings` | Prefixes, suffixes, Unicode slicing, splitting and joining |
| `ochre guide operators` | Arithmetic, comparisons, logical operators and fallbacks |
| `ochre guide methods` | Built-in string, list and map methods with runnable expressions |
| `ochre guide min` or `ochre guide List.min` | The optional minimum for a list |
| `ochre guide arithmetic` | Integer division, remainder and rounding up |
| `ochre guide sets` | Track membership and ignore repeated IDs while preserving order |
| `ochre guide collections` | Lists, maps and higher-order operations |
| `ochre guide json` | Parsing and checking dynamic values |
| `ochre guide concurrency` | Tasks, channels and the CLI VM |
| `ochre guide packages` | An Edition 2026 project with two local modules |
| `ochre guide targets` | Differences between the VM, native compiler and browser |
| `ochre guide testing` | Named tests and assertions |
| `ochre guide std` | Built-in methods and an alphabetical function list |
| `ochre guide read_file` | The signature and usage note for one built-in |
| `ochre guide --search file` | Matching topic summaries and functions |

Search ignores case and matches substrings in lesson names, summaries, explanations, examples, related function names and built-in notes. Blank input returns the index.

Method entries have `receiver`, `name`, explicit argument count (`arity`), `example` and `note`. Read the `methods` array alongside `functions`, especially for names such as `join` that have both forms. Try `ochre guide --search List.min` or `ochre guide Dict` for dictionary syntax. A list minimum returns an optional value. For example, `[350, 300].min() ?? 0` evaluates to 300.

Use familiar terms for direct lookup or search. For example, `ochre guide division` opens arithmetic, `ochre guide struct defaults` opens types and `ochre guide Set` shows membership with a Boolean map. Aliases accept spaces, hyphens or underscores. Use `ochre guide maps` for key-value syntax and `ochre guide map` for the callback function. In JSON, the lesson keeps its canonical name.

An unknown entry still exits 1. If a unique one-edit correction exists, the message suggests a command and `error.suggestion` contains the suggested query. Otherwise that field is null.

The compiler supplies the type names for free functions. The guide uses `_` for a type placeholder and `<dynamic>` for a value that needs checked extraction. These are display conventions. The checker can impose additional requirements, such as matching a channel's message type. See each function's note and use [ochre check --json](check-json.md) for actual calls. Receiver methods and project-defined symbols are outside this index.

## Working with strings

Use `ochre run` for these examples. The browser shares the VM. Native compilation does not yet support these methods.

```ochre
let route = "/go/blue?next=a?b&format=json"
let parts = route.split_once("?")
say(parts[0].strip_prefix("/go/") ?? "unknown")
if parts.len() == 2 {
    say(parts[1])
}
say(parts.join("?"))
```

The second line of output is `next=a?b&format=json`. The last line restores the original route.

| Operation | Result |
| --- | --- |
| `text.starts_with(prefix)`, `text.ends_with(suffix)` | Case-sensitive Boolean test |
| `text.strip_prefix(prefix)`, `text.strip_suffix(suffix)` | Remove one match and return `Some(rest)`, or `None` if absent |
| `text.split_once(sep)` | A list with two parts, including empty parts, or just the original text if absent. An empty separator matches at the start. |
| `text.slice(start, end)` | Unicode scalars from start inclusive to end exclusive, counting from zero. Bounds clamp to the text. Reversed ranges return empty text. |
| `parts.join(sep)` | Combine a list of strings with the given separator. An empty list produces empty text. |

The same operations accept the receiver as the first function argument, as in `slice("A🦀é", 1, 2)`. For lists use `join_strings(parts, sep)` because `join(task)` waits for a task.

## Agent workflow

Start with `ochre guide --json` for the index. Ask for a single function when you know its name, or search and request one matching lesson. For example, `ochre guide json_parse --json` returns the following object, formatted here for readability.

```json
{
  "schema_version": 1,
  "compiler_version": "0.1.0-alpha.8",
  "ok": true,
  "topics": [],
  "functions": [
    {
      "name": "json_parse",
      "parameters": ["Str"],
      "returns": "<dynamic>!Str",
      "note": "Parse JSON text. Use as_* to check the decoded value."
    }
  ]
}
```

The package version stays at alpha.8 during early development. Use `ochre build-info` for the source revision.

- A successful invocation exits 0. With `--json`, stdout contains one schema 1 object. Index and search topics have `name` and `summary`.
- A lesson adds `detail`, `example`, expected `stdout` and a list of related function names. Full signatures appear in the top-level `functions` array. The example is source text. The guide never evaluates it.
- A lesson with a `module` field needs a fresh Edition 2026 project. Use `module.path` and `module.source` for the supporting file and place `example` in `src/main.och`. Other examples run as standalone scripts.
- An unknown entry or empty result exits 1. JSON clients receive `ok: false` with `error.code` set to `not_found` and a readable `error.message`. CLI usage errors follow the normal argument parser.
- Read the schema version before decoding and tolerate extra fields. The versioned report is independent of the compiler's package version.

## Maintaining the guide

Edit the [lessons](../crates/ochre-cli/src/guide/topics.rs) and [function notes](../crates/ochre-cli/src/guide/mod.rs). The CLI reads signatures from the checker after registering an empty program. Run `cargo test --locked -p ochre-cli --test guide` to check the index against the VM, type-check and run each example, compare stdout, and exercise the named test.
