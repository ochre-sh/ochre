---
name: ochre
description: Write, inspect, debug and verify Ochre language programs in .och files and projects with ochre.toml. Use for Ochre compiler diagnostics and target compatibility questions.
metadata:
  version: "1.0.0"
---

## Working with Ochre

Follow the project's existing instructions. Check `ochre build-info` and use
`ochre guide --json` to discover what the installed compiler teaches.
For a standalone script, pass its path to map, show, check and verify.
In a project, run from the directory containing `ochre.toml`.

- Locate declarations with `ochre map --json`, then inspect one using
  `ochre show SYMBOL --json`. Use a lookup ID from the map for ambiguous names.
- Look up signatures with `ochre guide std --json`. Use `ochre guide errors`
  for Result and Option handling, or `ochre guide --search TEXT` for other topics.
- Add a small regression test for behavior changes. For example, given
  `fn double(n: Int) => n * 2`, use a named test like this.

```ochre
test "double a positive number" {
    assert(double(3) == 6)
}
```

- Run `ochre check --json` and use diagnostic codes, source locations and help
  to repair errors. Check the intended backend with `--target vm`,
  `--target native` or `--target wasm`. See `ochre guide targets` for limits.
- Inspect formatting with `ochre fmt --check FILE`. Use `ochre fmt --write FILE`
  only on files you intend to change.
- Run `ochre verify --json` for the default VM or pass the requested targets.
  Tests execute project code, including top-level statements. Use
  `ochre verify --no-tests --json` when execution is inappropriate.
  Report failed, unsupported and skipped checks explicitly. A passing static
  check alone cannot establish runtime behavior.
