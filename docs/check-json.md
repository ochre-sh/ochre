# Machine-readable checks · Schema 1

This is an alpha.9 development feature. The workspace still reports its alpha.8 package version. Use `ochre build-info` to identify the source revision and `ochre check --help` to discover support for `--json`.

From a checkout, run a check without installing the development build globally.

```sh
cargo run --quiet -p ochre-cli -- check --json examples/hello.och
```

With a development binary on your path, use `ochre check --json main.och` for a file or `ochre check --json` in a project. Omitting the flag keeps the normal terminal output. Both modes resolve the same entry and imports, parse and type-check without executing the program. Package resolution follows the existing check command's policy.

## Reading a result

For a valid invocation, read one JSON object from standard output even when the command fails. Exit 0 means success and an empty diagnostics array. Exit 1 means a failed check. Invalid CLI arguments, help and version requests use the CLI parser's normal output outside this protocol. Treat a missing or invalid report as a tool failure.

```json
{"schema_version":1,"compiler_version":"0.1.0-alpha.8","ok":true,"diagnostics":[]}
```

For a file named `main.och` containing `say(missing)`, the report looks like this, formatted for reading.

```json
{
  "schema_version": 1,
  "compiler_version": "0.1.0-alpha.8",
  "ok": false,
  "diagnostics": [
    {
      "code": "E0202",
      "severity": "error",
      "message": "undefined identifier `missing`",
      "label": "not found in this scope",
      "help": null,
      "location": {
        "file": "main.och",
        "line": 1,
        "column": 5,
        "start_byte": 4,
        "end_byte": 11
      },
      "related": []
    }
  ]
}
```

- Use the schema version to select a decoder. Ignore unfamiliar fields and display unknown codes with their message. A breaking change requires a new schema version.
- Branch on `code` and `ok`. Wording, order and the number of diagnostics may change. Loading can stop at the first failed module. Recheck after each repair.
- Severity is `error` or `warning`. Labels and help are nullable display text. Help is advisory and carries no automatic edit guarantee.
- Locations can be null when no source span is available. Resolve relative file names against the invocation directory. Imported files may have absolute paths.
- Byte offsets index the original UTF-8 file, zero-based with an exclusive end. Empty spans are valid at EOF. Lines and columns start at one. A column counts Unicode scalar values, including a tab as one. Convert separately for editors using UTF-16.
- Each related entry has a message and its own nullable location, for example the original definition behind a duplicate declaration.

## Diagnostic IDs

| Code | Meaning |
| --- | --- |
| E0001 | Project discovery or entry resolution failed |
| E0002 | Source file could not be read as UTF-8 text |
| E0101 | Lexical error |
| E0102 | Parsing error |
| E0103 | Import or module loading error |
| E0200 | Other semantic or type-checking error |
| E0201 | Initializer incompatible with the binding's declared type |
| E0202 | Unknown identifier in an expression |
| E0203 | Assignment to an undefined variable |
| E0204 | Unknown struct field |
| E0205 | Unknown method on a built-in value or struct |
| E0206 | Unknown named type in an annotation |
| E0207 | Argument type mismatch in a typed call or incompatible list elements for string joining |
| E0301 | Native object compilation rejected the program |
| E0302 | The single-file browser playground cannot load imports |
| E0303 | Operation unavailable in the browser runtime |

When parsing can recover and imports still link, `check` reports syntax errors first and then type errors from recovered declarations in the same invocation. `map` and `context` use the same recovery mode. Missing declarations can hide other errors or cause follow-on messages. Fix syntax and recheck before relying on inferred types. An unresolved import can still block type analysis. Target compilation never runs on a recovered program.

The type checker reports identical diagnostics once, preserving the first occurrence. The span, including its file, and all diagnostic details must match. Identical messages at separate locations remain separate. Imported types appear with their module name, such as `model.Parcel`, without the compiler's numeric suffix. Use the diagnostic file and byte offsets to identify the source.

Keep published IDs tied to their meanings. Broad categories can gain more specific codes as coverage grows. Consumers should handle unfamiliar codes without falling back to parsing messages.

Run `cargo test -p ochre-cli --test check_json` to exercise this contract.
