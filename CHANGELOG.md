# Changelog

All notable changes to Ochre are documented in this file.

The current official release is **v0.1.0-alpha.7**. Changes under **Unreleased** exist on the development branch only and have not been published as an official release.

## [Unreleased]

### Alpha.8 development build

- New projects use edition 2026 with private declarations, explicit exports and selective or namespaced imports. Registry packages support multi-file archives, transitive resolution, locked downloads, publishing and withdrawal.

- The CLI now reports `0.1.0-alpha.8`. Remote single-file modules resolve semantic versions, verify SHA-256 and reuse `ochre.lock`. Run `ochre deps --update` to refresh pins.

### Language

- Unknown assignments suggest a nearby variable or a declaration. Missing imports point at the import statement.
- `read_lines` and `append_file` return recoverable results. The development browser runtime keeps temporary files for one run.
- Imports can omit `.och`. Literal files still take precedence. Declare local paths under `[dependencies]`, import them with `@name`, and inspect them with `ochre deps`. Without a filename, `ochre run` and `ochre check` use the nearest package entry. See the [project walkthrough](ALPHA8.md#use-a-local-package).

- Added the `String` spelling of `Str`, typed literal defaults on struct fields and zero-based `for index, value in items` loops. Legacy user types named `String` retain their meaning.

- The [alpha.8 preview](ALPHA8.md) adds `say(value)`, expression functions, single-parameter callback shorthand, leading-dot chains and typed string, list and map methods. Previous output functions, function bodies and callback forms remain valid.
- Named `test "description" { ... }` blocks share the existing CLI test runner. Equality assertion failures include both values. Parser diagnostics use source spellings and the checker offers spelling suggestions.
- New projects greet users with `say`. Concurrent project initialization claims the manifest before creating the source directory to avoid a cleanup race.

- Use `User { name, age: 28 }` when the local binding has the same name as the field. The explicit `name: name` form remains valid. Duplicate and unknown field diagnostics highlight field names. Rust consumers of the syntax crate now receive `FieldInit` records in struct literals.

### Fixed (Development — Pending Independent Verification)

- **Test runner task lifecycle & cooperative cancellation** (refs #14, #15):
  - Introduced a shared `Arc<ExecContext>` inherited by all spawned descendant tasks across arbitrary nesting depths.
  - Added race-safe task registration/cancellation, condvar-backed cancellation-aware `recv`, `sleep`, and `join`, and VM loop/call/higher-order-callback safepoints.
  - `ochre test` now detects both direct and nested unjoined tasks (including children of explicitly joined parents), cooperatively cancels and reaps them within a 2-second grace period, preserves primary test failure diagnostics when cleanup also runs, and aborts remaining tests with a nonzero status if an uninterruptible worker cannot be stopped safely.
  - General-purpose `ochre run` `spawn`/`join` semantics remain unchanged.
- **LSP external dependency refresh**:
  - Handled `workspace/didChangeWatchedFiles` in `ochre-lsp` so external file creation, modification, deletion, and recreation refresh all affected direct and transitive open importers while preserving open-document overlay precedence, diagnostic ownership, and version ordering.
  - Improved `normalize_path` ancestor canonicalization so missing and recreated dependencies under symlinked directories resolve to identical dependency keys.

### Changed (Intentional Semantic Change — Development)

- **Duplicate struct initializer fields**:
  - `ochre-types` now rejects repeated field names in struct initializers (e.g. `Point { x: 1, x: 2 }`) at compile time with a secondary diagnostic span pointing to the first initialization, instead of silently using the last supplied value. Valid initializers and lexical variable shadowing remain unchanged.

### Infrastructure

- Added manual GitHub Actions workflow (`.github/workflows/dev-artifacts.yml`) to build and publish commit-stamped Linux x86-64 and WASM experimental development snapshots (with SHA-256 checksums, provenance metadata, and release-mode test logs) to a rolling `dev-snapshot` prerelease (`prerelease: true`, `make_latest: false`), leaving `install.sh` and `ochre upgrade` strictly pinned to official releases.

## [0.1.0-alpha.7] - 2026-12-10

- Published official correctness and reliability release resolving compiler issues #1–#12 and website issues #4–#5.
