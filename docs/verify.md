# Compatibility and verification

Use a development build of Ochre from this branch. The package version stays at alpha.8 until release.

```sh
ochre guide targets
ochre check main.och --target wasm --json
ochre verify
ochre verify --target vm,native,wasm --json
ochre verify main.och --no-tests
```

## Checking a target

Plain `ochre check` checks syntax, imports and types. Add one target to check the compiled program without executing it. Omit the filename to check the current project entry. Errors use the [check protocol](check-json.md).

| Target | What passes | Limits |
| --- | --- | --- |
| vm | Checked VM bytecode compiles | Runtime errors and host permissions remain possible |
| native | The host compiler produces object bytes in memory | No executable is linked or written. The system toolchain is untested |
| wasm | VM bytecode fits the single-file playground’s known host restrictions | Static scan of all compiled functions, including unused code. No browser execution |

Use `ochre guide targets` for the list of unavailable browser operations. Browser files are temporary within one run. Prefer the CLI VM for projects with imports or host services.

## Verifying a change

Run `ochre verify [PATH]` in CI with dependencies already installed. The default path is the current directory. A directory selects the nearest enclosing project. A file selects just that file and its imports for analysis.

- Project mode checks the manifest entry and resolves declared dependencies offline. Single-file mode resolves imports offline and skips project-wide validation.
- The formatter compares source in memory. Project scope covers the entry and `.och` files in `src/`, `tests/` and `examples/`. Discovery skips nested symlinks, `.ochre/` and `target/`.
- Syntax includes loading imports. Type and target checks cover the entry and its import graph. The default target is VM. Repeat `--target` or use a comma-separated list.
- After recoverable syntax errors, verification can still report independent type errors. The types step is skipped if recovery finds no errors to report. Syntax failures block target checks and test execution.
- Each project example is independently loaded and type-checked. Examples are never run as demonstrations.
- The VM test runner executes named tests and `test_*` functions in the entry and project source and test directories. **Test files can execute top-level code and have normal CLI permissions.** Use `--no-tests` for untrusted projects. Test output is captured in the report. Verification itself never reformats source.

## Consuming JSON

`--json` writes one object containing `schema_version` (1), `compiler_version`, `ok` and an ordered `checks` array. Each check has `name`, `status`, `duration_ms`, `message` and `diagnostics`. Examples and tests can have multiple entries. Target names are prefixed with `target:`.

Both `fail` and `unsupported` set `ok` to false and exit with status 1. A `skip` explains missing inputs, disabled tests or blocked checks. CI requiring test coverage should explicitly require a `tests` entry with status `pass` in addition to overall success.
