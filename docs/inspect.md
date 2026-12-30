# Project inspection · Alpha.9 development

Use `ochre map` to find a declaration, then `ochre show` to read it. Both commands load the entry and its imports, resolve modules and type-check in memory. They never run top-level code, start a server, run a test or fetch a missing package. Install dependencies separately if the local package store is incomplete.

## Try it from the compiler checkout

```sh
cargo run --locked -p ochre-cli -- map examples/closures_and_methods.och
cargo run --locked -p ochre-cli -- show Vec2.scale examples/closures_and_methods.och
cargo run --locked -p ochre-cli -- show square examples/closures_and_methods.och --signature --json
```

The entry imports `math_lib.och`. The map includes both files. Looking up `square` returns its declaration in the imported file. The checked method signature for `Vec2.scale` includes the receiver and return type.

```text
fn Vec2.scale(self: Vec2, k: Int) -> Vec2
```

## Commands

| Command | Result |
| --- | --- |
| `ochre map [PATH]` | Files, import declarations and resolved paths, signatures, line numbers and lookup IDs |
| `ochre map --exports [PATH]` | The same module graph with only explicitly exported declarations |
| `ochre show SYMBOL [PATH]` | Signature, location, adjacent documentation and source definition |
| `ochre show SYMBOL --signature [PATH]` | Signature and location without the body or docs |
| `ochre map --json`, `ochre show SYMBOL --json` | A single schema 1 JSON document on stdout |

Omit PATH to use the entry from the nearest `ochre.toml`. Give a directory to look for a project from there, or give a file to choose a different root. A map covers reachable files only. Point at a separate test file to inspect tests outside the normal import graph. For built-in functions such as `json_parse`, use [ochre guide](guide.md).

## Collect context for one symbol

```sh
ochre context cents benchmarks/trials/pilot-06/app --budget 2000
ochre context cents benchmarks/trials/pilot-06/app --budget 500 --json
```

Use the same symbol names, namespace aliases and IDs as `show`. The default budget is 2,000 estimated tokens. The CLI starts with the declaration, adjacent documentation and diagnostics for its file. It then considers directly named types, tests, dependencies and possible callers. Each source excerpt includes a map ID, file and line. Where a full definition will not fit, the CLI tries its signature before moving on. A very small budget can produce an empty excerpt.

The estimate is UTF-8 bytes divided by four, rounded up. It applies to stdout in text mode and the decoded `context` field in JSON mode. JSON metadata and omission notices are outside the budget. This is a deterministic estimate, independent of model tokenizers. Text mode sends the estimate and omissions to stderr. JSON includes `budget`, `estimated_tokens`, `omitted`, `symbol`, `file`, `line`, `partial` and the project-wide `diagnostic_count`.

Context uses lexical matches within the same file and direct imports. It ignores comments and literal text and checks interpolated expressions. A same-named method can be a false match. Calls through function values, indirect tests and files outside the import graph can be missed. Use the result for navigation. For a broken project, expect exit 1 and inspect `partial` before using the excerpt. If a lookup fails, use the map to resolve the name.

## Inspect a broken project

Run `ochre map --json` even if the last build failed. A valid map has `ok: true`, `partial: false` and an empty `diagnostics` array. On syntax, import or type errors the command exits 1. Read the JSON before deciding whether to stop.

When `partial` is true, inspect the available `modules` alongside the [diagnostics](check-json.md). The map uses source annotations and omits inferred return types. A missing arrow can mean the result is unknown. Broken declarations or imports may be absent. If linking failed, names from other files have no confirmed entry aliases. The command follows recoverable imports offline and respects `--exports`.

In text mode, declarations go to stdout and the partial-map warning and errors go to stderr. Repair the reported errors, regenerate the map and use the new IDs with `ochre show`. A partial index cannot establish that a program will compile. Project discovery failures can return diagnostics alone.

## Names and documentation

In an Edition 2026 project, put the following in `src/team.och`.

```ochre
/// Number of seats on the team.
/// Example: say(staff.size())
export fn size() => 3
```

Import it in `src/main.och`.

```ochre
import "team" as staff
say(staff.size())
```

Run `ochre show staff.size`. The compiler infers `Int`, and the output shows the original expression body. With a selective import such as `from "team" import size`, use `ochre show size`. Methods use the type and method name, for example `ochre show Vec2.scale`. Quote labels containing spaces, as in `ochre show "can square"`.

The guide reads consecutive `//` or `///` lines immediately above the declaration. A blank line separates unrelated comments. Each line beginning with `Example:` supplies one example string. Inspection displays these examples without evaluating them.

Lookup is case sensitive. Exact map IDs take precedence, then names visible from the entry, then unique declaration names across the graph. A unique private declaration is inspectable by its short name. That does not make it importable. A namespace lookup only exposes the namespace's exports. Legacy merged imports remain available by their unqualified names.

When multiple declarations match, the command lists candidate IDs and source locations. Pass the ID back verbatim with the same entry, for example `ochre show '1:fn:size'`. Treat IDs as opaque and regenerate the map after edits. File numbering can change with import order.

## JSON contract

Both commands return `schema_version`, `compiler_version` and `ok`. Exit 0 indicates success. Check the schema version before decoding and tolerate extra fields.

- **Map** returns `modules` in discovery order, starting with the entry. Each module has an absolute `file`, an `imports` array of `declaration` and `target` pairs, and a source-ordered `symbols` array. Repeated imports share one destination module.
- **Symbol** contains `id`, `name`, `kind`, `signature`, `exported`, `accessible_as` and one-based `line`. Kinds are `fn`, `struct`, `enum`, `method`, `binding` and `test`. Binding summaries include explicit annotations and omit initializer values. Tests include named blocks and top-level `test_*` functions. Discovery makes no assertion about whether a test passes.
- **Visibility** uses `exported` for the explicit export marker. `accessible_as` gives entry-relative lookup names, including aliases. A method lookup names its type, even when the actual call uses an instance.
- **Show** returns `file`, `symbol`, `definition`, `docs` and `examples`. The last three fields are absent with `--signature`.
- **Failure** exits 1. Unknown and ambiguous lookups return `error.code` (`not_found` or `ambiguous`), a message and a candidates array. Entry, loading and type errors use [check diagnostics](check-json.md). The map can include a partial index. Show requires a valid project.

Run `cargo test --locked -p ochre-cli --test inspect` for the executable contract.
