# Ochre

> **Status: `v0.1.0-alpha` (Developer Preview)** — Fast, safe, ergonomic general-purpose scripting & backend language written in Rust.

**Ochre** (`.och`) combines the clean ergonomics of TypeScript and Go with Rust-grade safety, colorless concurrency, and pure-Rust Cranelift native compilation — all inside a single binary.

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
import "./math_lib.och"

struct User {
    name: Str,
    age: Int,
}

enum Role {
    Admin,
    Member(Int),
}

impl User {
    fn greet(self, role: Role) -> Str {
        let badge = match role {
            Role.Admin => "admin",
            Role.Member(lvl) => "member(lv.{lvl})",
        }
        return "Hello, {self.name} [{badge}]!"
    }
}

fn divide(a: Float, b: Float) -> Float!Str {
    if b == 0.0 { return Err("division by zero") }
    return Ok(a / b)
}

fn main() {
    let ada = User { name: "Ada", age: 28 }
    println(ada.greet(Role.Member(3)))

    // TypeScript-style closures + higher-order functions
    let nums = [1, 2, 3, 4, 5]
    let doubled = map(nums, (n: Int) => n * 2)
    println("doubled = {doubled}")

    // Error handling with `??`
    let q = divide(10.0, 2.0) ?? 0.0
    println("10 / 2 = {q}")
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

### Option 1: One-line installer

**Linux & macOS:**
```bash
curl -fsSL https://raw.githubusercontent.com/ochre-sh/ochre/main/install.sh | sh
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/ochre-sh/ochre/main/install.ps1 | iex
```

### Option 2: Build from source (requires Rust)

```bash
cargo install --git https://github.com/ochre-sh/ochre ochre-cli
```

---

## CLI Commands

```bash
ochre examples/hello.och                 # Run an Ochre file directly
ochre build examples/bench_fib.och -o fib # Compile to a standalone native binary
ochre test examples/json_and_tests.och   # Run built-in `fn test_*()` suite
ochre fmt -w examples/hello.och          # Format code in place
ochre check examples/structs_and_match.och # Type-check without executing
ochre init my-app                        # Scaffold `ochre.toml` + `src/main.och`
ochre repl                               # Start interactive REPL
ochre lsp                                # Start Language Server over stdio
ochre upgrade                            # Upgrade to the latest release
```

---

## Roadmap

- [x] **Phase 1**: Lexer, Pratt Parser, Type Checker, `ariadne` Diagnostics, Copy-on-Write VM, CLI & REPL
- [x] **Phase 2**: Colorless `spawn`/Channels, JSON stdlib, Concurrent HTTP/1.1 Server, `ochre fmt`, `ochre test`, `ochre init`
- [x] **Phase 3**: Multi-file `import`, `impl` methods, TypeScript-style closures, Cranelift Native AOT (`ochre build`), `ochre lsp` + VS Code syntax extension
- [ ] **Phase 4**: WebAssembly Playground (`ochre-wasm`), full native AOT coverage for structs/lists/closures, generics, and `ochre.toml` package registry

---

## License

MIT — see [LICENSE](LICENSE).
