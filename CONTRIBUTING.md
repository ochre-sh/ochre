# Contributing to Ochre

Thanks for your interest in **Ochre**! We welcome bug reports, language design discussions, stdlib additions, and compiler improvements.

## Architecture Overview

Ochre is organized as a modular Cargo workspace:

| Crate | Responsibility |
| :--- | :--- |
| `crates/ochre-diagnostics` | Source spans and `ariadne`-powered error reporting |
| `crates/ochre-syntax` | Lexer, recursive-descent + Pratt parser, AST, and `ochre fmt` formatter |
| `crates/ochre-types` | Static type checker, local inference, exhaustiveness checking, and symbol table |
| `crates/ochre-vm` | Bytecode compiler, Copy-on-Write (`Arc`) stack VM, concurrency, JSON, and HTTP server |
| `crates/ochre-codegen` | Pure-Rust Cranelift native AOT compiler (`ochre build`) |
| `crates/ochre-lsp` | Language Server Protocol implementation (`ochre lsp`) |
| `crates/ochre-wasm` | WebAssembly bindings for the browser playground (`run_ochre`, `format_ochre`) |
| `crates/ochre-cli` | Unified `ochre` CLI binary (`run`, `build`, `check`, `fmt`, `test`, `init`, `disasm`, `lsp`, `repl`, `upgrade`) |

## Development Workflow

```bash
# Run the full test suite
cargo test --workspace

# Install your local build globally
cargo install --path crates/ochre-cli

# Run an example
ochre examples/hello.och
ochre test examples/json_and_tests.och
```

## Submitting a Pull Request

1. Fork the repository and create a feature branch.
2. Add tests covering your change (`cargo test --workspace` must pass with zero warnings).
3. Open a Pull Request describing what your change does and why.
