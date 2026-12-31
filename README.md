# Ochre

> **Website & Live Playground:** https://ochrelang.org · **Packages:** https://packages.ochrelang.org · **Published:** `v0.1.0-alpha.9`

**Ochre** is an experimental, statically typed language for people and coding agents. Write a program yourself, pair with an agent or [delegate a task](https://ochrelang.org/docs/learn/alpha-9#delegate-the-task) and check the result. Run it in the bytecode VM, try it in the browser, or compile a supported subset to native code.

Install **alpha.9** using the commands below or build from source with `cargo build --release --locked -p ochre-cli`. Check the installed revision with `ochre build-info`.

Alpha.9 includes the [Ochre Agent Kit](docs/agent-kit.md), [offline guide](docs/guide.md), [JSON diagnostics](docs/check-json.md), [verification](docs/verify.md) and [project inspection with `ochre map`, `ochre show` and `ochre context`](docs/inspect.md). Run [OchreBench](benchmarks/README.md) with `ochre bench` or follow the [roadmap for humans and agents](ROADMAP.md).

See the [alpha.8 syntax and migration guide](ALPHA8.md) and [package guide](ALPHA8.md#edition-2026-packages-in-alpha8) for edition 2026 imports and the public registry workflow.

## Your first script

Save this as `hello.och` and run `ochre hello.och`. Top-level statements run in order. You can add a `main` function later.

```ochre
let name = "Ama"
say("Hello, {name}!")
```

The output is `Hello, Ama!`. Change the name, then try [doubling a list of prices](examples/first_steps.och). The compiler infers the callback parameter type from the list.

Run the [team roster example](examples/alpha8.och), read the [syntax guide](ALPHA8.md), or use `ochre build-info` to inspect your installed CLI revision and target.

---

## Why Ochre?

- **No `null`, no silent crashes**: Built-in `Option` (`T?`), `Result` (`T!E`), `?` error propagation, `??` fallback coalescing, and exhaustive `match`.
- **Safe memory without lifetime friction**: Immutable by default (`let` vs `var`) with thread-safe Copy-on-Write (`Arc`) value semantics — no borrow-checker wall, no GC pause spikes.
- **Colorless concurrency**: Spawn parallel tasks (`spawn { ... }`, `join`) and communicate over typed channels (`channel`, `send`, `recv`) with zero `async`/`await` function coloring.
- **Native speed when you need it**: Run scripts instantly on the Rust bytecode VM (`ochre app.och`) or compile to standalone native machine code via Cranelift (`ochre build app.och`).
- **One binary, batteries included**: Compiler, VM, native AOT builder, formatter (`ochre fmt`), test runner (`ochre test`), project scaffolder (`ochre init`), REPL (`ochre repl`), and Language Server (`ochre lsp`).

---

## Quick Taste

```ochre
struct User {
    name: String,
    age: Int,
}

enum Role {
    Admin,
    Member(Int),
}

impl User {
    fn greet(self, role: Role) -> String {
        let badge = match role {
            Role.Admin => "admin",
            Role.Member(lvl) => "member(lv.{lvl})",
        }
        return "Hello, {self.name} [{badge}]!"
    }
}

fn divide(a: Float, b: Float) -> Float!String {
    if b == 0.0 { return Err("division by zero") }
    return Ok(a / b)
}

fn main() {
    let ada = User { name: "Ada", age: 28 }
    say(ada.greet(Role.Member(3)))

    // TypeScript-style closures + higher-order functions
    let nums = [1, 2, 3, 4, 5]
    let doubled = map(nums, (n: Int) => n * 2)
    say("doubled = {doubled}")

    // Error handling with `??`
    let q = divide(10.0, 2.0) ?? 0.0
    say("10 / 2 = {q}")
}
```

---

## Benchmark: VM vs. Cranelift Native AOT (`fib(35)`)

Measured on [examples/bench_fib.och](examples/bench_fib.och) (`fib(35) = 9,227,465`):

| Mode | Command | Runtime | Speedup |
| :--- | :--- | :--- | :--- |
| **Bytecode VM** | `ochre examples/bench_fib.och` | `61.62s` | `1x` |
| **Cranelift Native AOT** | `ochre build examples/bench_fib.och -o fib && ./fib` | **`0.37s`** | **~166x faster** |

---

## Install

### Option 1: One-line installer (SHA-256 verified)

Both installers verify downloaded archives against `SHA256SUMS.txt` (failing closed if verification fails or checksums are unavailable) and support version pinning via `OCHRE_VERSION` (default: `latest`).

**Linux & macOS:**
```bash
curl -fsSL https://raw.githubusercontent.com/ochre-sh/ochre/main/install.sh | sh

# Or pin a specific release version:
curl -fsSL https://raw.githubusercontent.com/ochre-sh/ochre/main/install.sh | OCHRE_VERSION=v0.1.0-alpha.9 sh
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/ochre-sh/ochre/main/install.ps1 | iex

# Or pin a specific release version:
$env:OCHRE_VERSION="v0.1.0-alpha.9"; irm https://raw.githubusercontent.com/ochre-sh/ochre/main/install.ps1 | iex
```

### Option 2: Build from source (requires Rust)

```bash
cargo install --git https://github.com/ochre-sh/ochre ochre-cli
```

---

## CLI Commands

```bash
ochre examples/hello.och                 # Run an Ochre file directly
ochre run app.och -- arg1 arg2           # Run with script arguments (read via `args()`)
ochre app.och arg1 arg2                  # Shorthand with script arguments
ochre build examples/bench_fib.och -o fib # Compile to a native binary (requires `cc`)
ochre test examples/json_and_tests.och   # Run built-in `fn test_*()` suite
ochre fmt -w examples/hello.och          # Format code in place (use `--check` in CI)
ochre check examples/structs_and_match.och # Type-check without executing
ochre disasm examples/hello.och          # Inspect compiled VM bytecode
ochre init my-app                        # Scaffold `ochre.toml` + `src/main.och` (refuses overwrites)
ochre repl                               # Start interactive REPL
ochre lsp                                # Start Language Server over stdio
ochre upgrade                            # Upgrade to the latest release
```

---

## Language & Runtime Semantics (Current Alpha)

- **Deep immutability & Copy-on-Write (`let` vs `var`):** `let` bindings are deeply immutable — attempting to reassign or mutate nested list/map/struct elements (`xs[0] = 9`, `rows[0][1] = 7`, `p.x = 2`) is rejected at compile time. Use `var` to mutate; Copy-on-Write (`Arc`) guarantees aliased snapshots remain isolated.
- **Dynamic JSON & Checked Extraction (`json_parse`, `as_*`):** `json_parse(raw: String)` returns a dynamically typed JSON value wrapped in `Result`. Dynamic values cannot be implicitly assigned to concrete types — use the explicit checked extractors (`as_int`, `as_float`, `as_str`, `as_bool`, `as_list`, `as_map`) to validate and extract concrete values. Finite IEEE 754 `Float` values (including `-0.0`) round-trip bit-exactly through `json_stringify` / `json_parse`; non-finite floats (`NaN`, `Infinity`) serialize to JSON `null`, integers in `i64` range retain `Int`, and wider JSON integers fall back to `Float`.
- **HTTP Server (`http_serve`):** Requires a 1-argument handler `(req: Map<String, String>) -> Map<String, ...>`. Response `"status"` accepts an `Int` (`200..=599`) or numeric `String` (`"200"`..`"599"`); missing status defaults to `200`. Invalid/informational (`1xx`) status values or handler errors are logged server-side and return a clean `500 Internal Server Error` without exposing internal runtime details. `204 No Content` and `304 Not Modified` omit body and `Content-Length`; `205 Reset Content` emits `Content-Length: 0` with no body; `HEAD` preserves representation headers with no body.
- **Test Runner (`ochre test`):** Runs each parameterless `fn test_*()` (returning `Void` or `T!E`) in an isolated fresh VM after module initialization. Returned/propagated `Err`, assertion/runtime failures, explicit `exit(...)` calls, unjoined spawned tasks, unsupported signatures, and zero-test suites all fail with a nonzero process exit status.
- **Cranelift Native AOT (`ochre build`):** Currently targets the core native subset (`Int`, `Float`, `Bool`, `String` literals, functions, recursion, `if`/`else`, `while`, `for ..`, short-circuit `&&`/`||`, `print`/`println`/`eprintln`, `is_finite`, `exit`, `--emit-obj`). Structs, enums, lists, maps, closures, channels, and `http_serve` currently execute on the bytecode VM (`ochre run`). Linking a native executable requires a system C compiler (`cc`) and links dynamically against system `libc` and `libm` (`-lm`).

---

## Roadmap

- [x] **Phase 1**: Lexer, Pratt Parser, Type Checker, `ariadne` Diagnostics, Copy-on-Write VM, CLI & REPL
- [x] **Phase 2**: Colorless `spawn`/Channels, JSON stdlib, Concurrent HTTP/1.1 Server, `ochre fmt`, `ochre test`, `ochre init`
- [x] **Phase 3**: Multi-file `import`, `impl` methods, TypeScript-style closures, Cranelift Native AOT (`ochre build`), `ochre lsp` + VS Code / Zed syntax extensions
- [x] **Phase 4a**: WebAssembly Playground (`ochre-wasm`)
- [ ] **Phase 4b**: Full native AOT coverage for structs/lists/closures, generics, and `ochre.toml` package registry

---

## License

MIT — see [LICENSE](LICENSE).
