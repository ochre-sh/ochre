# Changelog

All notable changes to Ochre are documented in this file.

The current official release is **v0.1.0-alpha.8**. Changes under **Unreleased** exist on the development branch only and have not been published as an official release.

## [Unreleased]

### Alpha.9 release candidate

- Explore projects offline with `ochre map`, `ochre show` and `ochre context`. Partial maps retain reachable declarations when analysis fails. Context uses lexical caller matches and a configurable estimate of the token budget.
- Diagnose recoverable syntax and type errors together with `ochre check --json`. Use `ochre verify` and target checks for the VM, native compiler and browser.
- Discover runnable lessons, functions and built-in methods with `ochre guide`. Generate project instructions with `ochre agent init` and run local benchmark controls with `ochre bench`.
- Split text once, slice Unicode scalars, check and remove prefixes and suffixes, and join lists of strings. See [string examples](docs/guide.md#working-with-strings). The native backend still supports a subset of the language.
- Handle closed output pipes without a CLI panic and show readable module names, spelling suggestions and diagnostic codes in editor feedback.

### Fixed

- **Void return semantics** (refs #18):
  - Explicit `-> Void` expression-bodied functions, methods, and closures now reject non-`Void`, non-diverging expressions at compile time (e.g. `fn f() -> Void => 4`).
  - Block-bodied `Void` functions, methods, and closures continue to allow discarded function/method call statements (including as the final statement) while rejecting pure non-`Void` tail expressions (`fn f() -> Void { 4 }`).
  - VM and WASM bytecode compilation now discards tail results and explicitly returns `Void` for `Void`-returning functions, methods, and closures, ensuring VM, WASM, and native AOT agree.
### Packages & Cache

- **Package cache verification and repair**: Added read-only `ochre cache verify` and `ochre cache repair` (with `--offline` support) to detect and recover missing or corrupted cached packages for the exact versions and SHA-256 digests pinned in `ochre.lock` without modifying `ochre.toml` or `ochre.lock`.
- **Safe archive extraction & concurrency hardening**:
  - Staged package extraction into uniquely named temporary directories and validated package manifests before atomic promotion into `.ochre/store/<digest>/`.
  - Replaced PID-only temporary file suffixes with unique process+sequence names and serialized `ochre add`/`remove`/`deps`/`cache repair` under `.ochre/install.lock`.
  - Hardened archive path validation consistently across `ochre publish` and extraction (rejecting control characters, trailing spaces/dots, Windows reserved names, case-insensitive path collisions, and decoded archives exceeding 16 MiB).
  - Improved HTTP download failure messages to include HTTP status codes and exit status, and clarified `ochre publish --dry-run` diagnostics for local path dependencies.
### Edition 2026 Modules

- **Namespace-qualified types, constructors, enum variants, and match patterns**: Added support for `module.Type` annotations (including inside `List<...>`, `Map<...>`, `Option` `?`, `Result` `!`, function signatures, struct fields, and enum payloads), `module.Struct { ... }` constructors, and `module.Enum.Variant` expressions and `match` patterns alongside selective `from "..." import ...` imports.
- **Readable nominal type diagnostics**: Edition 2026 module types now display human-readable `module.Type` names in type diagnostics and runtime formatting instead of internal `#id` suffixes while preserving strict nominal identity across modules.
### Language & Semantics

- **Nested struct literals in control-flow headers**: Struct literals are now allowed inside balanced, unambiguous sub-expressions (`(...)`, `f(...)`, `[...]`, `#{...}`, `Some(...)`, `Ok(...)`, `Err(...)`) within `if`, `while`, `for`, and `match` headers (e.g. `match wrap(Item { n: 1 }) { ... }`).
- **Empty delimiter string splitting** *(intentional compatibility change)*: Both `s.split("")` and `split(s, "")` now split a string into its Unicode scalar values without leading or trailing empty strings (`"abc".split("") == ["a", "b", "c"]`, `"".split("") == []`).
- **Deterministic Float collection ordering**: Codified IEEE 754 total ordering (`total_cmp`) for `List<Float>` `.sort()`, `.min()`, and `.max()` (distinguishing `-0.0 < +0.0`, infinities, and NaNs) while keeping ordinary `<`/`==` comparisons IEEE 754 standard.
### CLI & Language Server

- **Manifest entrypoint arguments (`ochre run -- args`)**: `ochre run -- <args...>` now forwards all arguments after `--` to the nearest `ochre.toml` project entrypoint (preserving `ochre run <file> -- <args...>` and `ochre run <file> <args...>`).
- **LSP cross-package hover, go-to-definition, and namespace completion**:
  - Added `textDocument/definition` support across local modules and cached packages.
  - Updated `textDocument/hover` to resolve namespace-qualified (`mod.func`, `pkg.Type`) and selectively imported symbols.
  - Added `.`-triggered namespace completion (`mod.` suggests only exported functions, structs, and enums) and filtered internal mangled names from root completions.
  - Added `workspace/didChangeWatchedFiles` refresh when `ochre.toml`, `ochre.lock`, or `.ochre/` package cache files change.

## [0.1.0-alpha.8] - 2026-12-16

### Packages & Edition 2026

- **Edition 2026 module system**: New projects scaffolded with `ochre init` use `edition = "2026"` with private-by-default declarations, explicit `export`, namespaced imports (`import "team"`, `import "team" as staff`), and selective imports (`from "team" import size`). Projects without an edition retain legacy merged-import compatibility.
- **Ochre Packages registry & CLI workflow**: Added multi-file deterministic package archives with optional `include` assets, backtracking SemVer transitive dependency resolution, SHA-256 verification, and `ochre.lock` pinning alongside legacy lockfiles. Added `ochre add`, `ochre remove`, `ochre deps` (`--update`), `ochre login`, `ochre publish` (`--dry-run`), and `ochre yank`.
- **Official `slug` 1.0.0 package**: Introduced the first official package (`slug`) on `https://packages.ochrelang.org` for URL slug generation and validation.
- **Local & legacy remote dependencies**: Support local path dependencies under `[dependencies]` imported via `@name`, extensionless imports (with literal files taking precedence), automatic package entry detection in `ochre run`/`ochre check`, and legacy single-file HTTPS registry dependencies.

### Language & Ergonomics

- **Output & strings**: Added shadowable `say(value)` with `println` semantics across VM, WASM, and native builds, the `String` alias for `Str` (preserving legacy user-declared `String` types), and checked Unicode string methods (`trim`, `lower`, `upper`, `replace`, `split`, `contains`, `is_empty`, `len`).
- **Functions, callbacks & chains**: Added expression-bodied functions (`fn double(n: Int) => n * 2`) with inferred return types, bare single-parameter callback shorthand (`n => n * 2`), and leading-dot method chains preserved by `ochre fmt`.
- **Collections & loops**: Added typed list operations (`map`, `filter`, `reduce`, `any`, `all`, `find`, `first`, `last`, `min`, `max`, `sum`, `sort`, `reverse`, `unique`, `push`, `contains`, `is_empty`, `len`), map query methods, and zero-based indexed loops (`for index, value in items`).
- **Structs**: Added field shorthand (`User { name, age: 28 }`) and typed literal field defaults with independent copy-on-write collection instances. Rust consumers of `ochre-syntax` now receive `FieldInit` records in struct literals.
- **File I/O**: Added `read_lines` and `append_file` returning recoverable `Result` values, with isolated per-run in-memory files in the WASM playground runtime.
- **Testing & diagnostics**: Added named `test "description" { ... }` blocks alongside `fn test_*()`, equality assertion diagnostics showing both operands without double evaluation, source-spelling parser diagnostics, and actionable typo/declaration suggestions for unknown names and assignments.

### Fixed

- **Test runner task lifecycle & cooperative cancellation** (refs #14, #15):
  - Introduced a shared `Arc<ExecContext>` inherited by all spawned descendant tasks across arbitrary nesting depths.
  - Added race-safe task registration/cancellation, condvar-backed cancellation-aware `recv`, `sleep`, and `join`, and VM loop/call/higher-order-callback safepoints.
  - `ochre test` now detects both direct and nested unjoined tasks (including children of explicitly joined parents), cooperatively cancels and reaps them within a 2-second grace period, preserves primary test failure diagnostics when cleanup also runs, and aborts remaining tests with a nonzero status if an uninterruptible worker cannot be stopped safely.
  - General-purpose `ochre run` `spawn`/`join` semantics remain unchanged.
- **LSP external dependency refresh**:
  - Handled `workspace/didChangeWatchedFiles` in `ochre-lsp` so external file creation, modification, deletion, and recreation refresh all affected direct and transitive open importers while preserving open-document overlay precedence, diagnostic ownership, and version ordering.
  - Improved `normalize_path` ancestor canonicalization so missing and recreated dependencies under symlinked directories resolve to identical dependency keys.
  - Watched both extensionless and literal import candidates and honored unsaved module overlays.
- **Project & package reliability**:
  - Claimed `ochre.toml` before creating `src/` in `ochre init` to avoid concurrent cleanup races.
  - Fixed manifest lookup for explicit bare filenames, validated module boundaries and cached release metadata before linking, and surfaced edition migration guidance before resolving registry imports.

### Changed

- **Duplicate struct initializer fields**: `ochre-types` now rejects repeated field names in struct initializers (e.g. `Point { x: 1, x: 2 }`) at compile time with a secondary diagnostic span pointing to the first initialization, instead of silently using the last supplied value. Valid initializers and lexical variable shadowing remain unchanged.
- **Project scaffolding**: `ochre init` now scaffolds edition 2026 projects greeting users with `say`.

### Tooling & Infrastructure

- Added `ochre build-info` to report machine-readable source revision and target metadata.
- Added manual GitHub Actions workflow (`.github/workflows/dev-artifacts.yml`) to build and publish commit-stamped Linux x86-64 and WASM experimental development snapshots (with SHA-256 checksums, provenance metadata, and release-mode test logs) to a rolling `dev-snapshot` prerelease (`prerelease: true`, `make_latest: false`), leaving `install.sh` and `ochre upgrade` strictly pinned to official releases.

## [0.1.0-alpha.7] - 2026-12-10

- Published official correctness and reliability release resolving compiler issues #1–#12 and website issues #4–#5.
