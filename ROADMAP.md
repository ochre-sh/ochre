# Ochre roadmap · A programming language for humans and agents

**A language that forges fast.**

A person should be able to use Ochre before they know its syntax. An agent should be able to learn the installed language, modify a project, and show evidence that the result works. The person should be able to read the code, challenge the result, and take over at any point.

**Status** — Alpha.8 is the release baseline. Alpha.9 is in release candidate validation. Checked items describe work on the development branch. Unchecked items, command examples and language extensions are proposals. Release gates determine the sequence. There are no promised dates or measured speedups here.

## How to judge the direction

A shop owner asks an agent to apply a 15% discount above $500 and reject negative totals. The agent looks up the project's money type, finds callers, and asks how to round fractional cents. The owner reviews these cases before implementation.

| Input | Expected behavior | Reason |
| --- | --- | --- |
| $400.00 | $400.00 | Below the threshold |
| $500.00 | $500.00 | The threshold is exclusive |
| $500.01 | $425.01 | First eligible cent, assuming nearest-cent rounding |
| $1,000.00 | $850.00 | Discount applies |
| −$1.00 | Reject | Invalid amount |

The agent makes a small change, checks affected targets, and returns the examples, test results, public interface changes and any new permissions. The owner can change the threshold and rerun the same cases. A developer can inspect the ordinary source files and reproduce every result offline with installed dependencies.

Keep this workflow possible without a model provider, account, hosted editor or a second syntax for agents. Preserve readable top-level scripts, inference, immutable defaults, copy-on-write values, explicit failure and colorless concurrency. Keep advanced annotations optional where inference is reliable.

## Alpha.9 · Agent foundations

**Goal** — Give an unfamiliar agent the tools to write, diagnose and verify a small program using the installed compiler.

1. **Make compiler feedback predictable.** Start with the [check protocol](docs/check-json.md).
   - [x] Add opt-in `ochre check --json` for files and projects. Keep normal output and exit behavior.
   - [x] Return source spans, help, related locations, stable category codes and specific IDs for common binding mistakes.
   - [x] Suggest unambiguous corrections for fields, methods and type names. Forward diagnostic IDs and help to the editor and explain common argument mistakes.
   - [x] Collapse identical type diagnostics, preserve distinct locations and show module-qualified type names without internal numeric suffixes.
   - [x] Collect syntax and independent type diagnostics together when parsing recovers and module linking succeeds.
   - [ ] Assign dedicated IDs to remaining diagnostics. Expose expected and actual types, safe edit ranges, applicability and matching guide topics. Test schema compatibility and parity with editor diagnostics.
2. **Teach the installed language offline.**
   - [x] Add prefix and suffix checks and removal, first-match splitting, Unicode slicing and string joining to the VM and `ochre guide strings`.
   - [x] Implement [`ochre guide`](docs/guide.md) with basics, types, errors, collections, JSON, concurrency, packages, targets and standard library topics. Add search and JSON. Generate signatures from compiler definitions and test every runnable example against the development compiler.
   - [x] Support guide aliases, typo suggestions and runnable lessons on division and set membership.
   - [x] Index built-in methods with checked examples and add operator and dictionary discovery.
   - [x] Add [`ochre context`](docs/inspect.md#collect-context-for-one-symbol) with bounded source excerpts, direct lexical matches, diagnostics and omission reporting.
   - [ ] Recheck the embedded guide against the packaged release candidate and publish matching web examples.
   - [x] Implement [`ochre show SYMBOL` and `ochre map`](docs/inspect.md) for definitions, signatures, comments, examples, reachable modules, exports, imports and tests. Reuse the compiler symbol table and Edition 2026 linker used by the LSP. Support text and JSON.
   - [x] Return partial maps with diagnostics when syntax, imports or type errors block normal inspection.
3. **Make completion reproducible.**
   - [x] Add `ochre check --target vm|native|wasm` using backend capability data. Point to unsupported operations and alternatives before building. Generate a matching compatibility table.
   - [x] Add `ochre verify` and `ochre verify --json` for formatting checks, project and dependency validation, syntax, types, tests, examples and selected targets. Report duration, pass, failure, skip and unsupported states per check. Make required failures return nonzero. Never present skipped work as verified. Keep ordinary verification free of source rewrites.
4. **Deliver the Agent Kit.**
   - [x] Embed a [versioned skill](docs/agent-kit.md) and `ochre agent init` with previews and opt-in writes. Preserve user instructions. Support AGENTS.md and adapters for Codex, Claude Code, Cursor, GitHub Copilot and OpenCode. Keep the CLI useful to any tool.
   - [x] Provide an onboarding prompt, diagnostic catalog, machine-readable API reference, compatibility examples and a CI recipe.
   - [ ] Publish the kit and keep the skill, website, installed guides and CLI protocol synchronized.
5. **Measure the baseline.**
   - [x] Start [OchreBench](benchmarks/README.md) with a CLI calculator, JSON importer, typo repair, multi-file refactor and invoice feature. Record failed attempts as well as successful runs. Record a first VM, compiler and native baseline.
   - [x] Run a [blinded agent pilot](benchmarks/trials/pilot-01/README.md) with fixed budgets and held-out cases.
   - [x] Compare agents [with and without the Agent Kit](benchmarks/trials/pilot-02/README.md) on five harder tasks.
   - [x] Run a [repository maintenance comparison](benchmarks/trials/pilot-03/README.md) using Ochre Stash and Ochrebin with and without kit instructions.
   - [x] Compare [bug diagnosis from symptom reports](benchmarks/trials/pilot-04/README.md) with and without kit instructions.
   - [x] Rerun the [same diagnosis tasks](benchmarks/trials/pilot-05/README.md) after adding string operations and diagnostic hints.
   - [x] Compare [compiler recovery, ambiguous requirements and a five-module feature](benchmarks/trials/pilot-06/README.md) with and without kit instructions.
   - [x] [Repeat the parcel comparison](benchmarks/trials/pilot-07/README.md) after improving partial maps, diagnostics and offline discovery.
   - [ ] Expand the timing corpus and profile bottlenecks before optimizing.

**Release gate** — In a clean project with no web access and dependencies available, a human and an unfamiliar agent can each find an API, complete a small program, repair a supplied error, run verification and identify an unsupported target. Run the workspace suite, representative application fixtures, platform smoke checks and documentation examples against the same candidate. Record the compiler revision, release assets and outstanding limitations.

## Alpha.10 · Project intelligence

**Goal** — Make existing projects inexpensive to understand and safe to change.

- [ ] Index signatures, symbols, callers, references, imports and test dependencies. Support `ochre callers`, `ochre references` and `ochre impact`. Surface incomplete analysis when a call cannot be resolved.
- [ ] Use the project index to refine `ochre context` with resolved caller identities, indirect tests and contracts.
- [ ] Provide `ochre fix --preview`, `--safe` and `--json`. Validate file revisions and non-overlapping edits, recheck the result and keep ambiguous conversions or behavior changes for human review.
- [ ] Add structured test events, public API comparisons, versioned migrations with dry runs and an incremental dependency graph. Keep native, browser and VM support visible.

**Release gate** — Compare index results with hand-checked multi-package fixtures. Demonstrate a cross-file refactor, show affected tests and public API differences, and reject stale edits. Applying a safe fix twice should make no further changes.

## Alpha.11 · Trust and verification

**Goal** — Let someone review behavior without having to read every line.

- [ ] Prototype named executable examples using the invoice cases above. Explore an editable structured format that generates the same tests. Let humans approve expected behavior independently of the implementation.
- [ ] Experiment with preconditions, postconditions and constrained values. For example, `requires amount >= 0` and `ensures result >= 0` express separate obligations. Define overflow, rounding, error and release-mode semantics before adopting syntax.
- [ ] Add seeded property tests, shrinking and replay. Investigate bounded model checking for small concurrent protocols. Distinguish example results, sampled cases, runtime guards, bounded exploration and formal proofs.
- [ ] Infer transitive file, network, process and environment access. Expose `ochre permissions` with provenance and unknowns, including package code. Explore explicit function capability boundaries.
- [ ] Prototype `ochre run --sandbox` with enforceable runtime or OS restrictions and scoped read/write roots. Refuse unsupported policies. A static capability report alone cannot guarantee isolation.
- [ ] Build `ochre review --since main`. Show public API changes, tests run, examples, new permissions, unchecked behavior and source links. Separate compiler facts from optional model commentary.

**Release gate** — A reviewer catches a deliberately wrong discount boundary and a newly introduced file write. Replay a minimized failure and demonstrate denied operations on supported sandbox targets.

## Alpha.12 · Fast iteration and execution

**Goal** — Reduce time from edit to trustworthy feedback while preserving behavior.

- [ ] Cache parsed files, typed results, bytecode, test indexes and build artifacts. Key reuse on compiler version, effective configuration, target, dependencies and source inputs. Distinguish body changes from signature changes. Track dependencies that require broader invalidation.
- [ ] Add `ochre verify --changed`, `--watch` and `--all`. Widen test selection on uncertainty. Compare incremental results against clean verification in CI.
- [ ] Prototype an optional local `ochre daemon` shared by CLI and LSP. Preserve standalone operation, bound memory, isolate workspaces and recover from stale or interrupted builds.
- [ ] Profile bytecode dispatch, runtime values, calls, string allocation, collections, copy-on-write snapshots, reference counting, JSON and task scheduling. Evaluate specialized instructions, constant folding, register-based execution and allocation reductions against measured bottlenecks.
- [ ] Expand native coverage in stages. Start with strings and interpolation, then structs, enums and matching, collections, Option and Result, modules and packages, closures, file operations and JSON, networking and concurrency. Require differential tests against the VM for each supported feature.
- [ ] Keep Cranelift as the starting backend. Evaluate fast, release and size build profiles. Consider another backend only when application benchmarks justify maintenance costs.
- [ ] Publish a performance dashboard with startup, compilation, runtime, browser first run, peak memory and regression history.

**Release gate** — Incremental and clean results agree after edits, renames, deletions and dependency changes. Publish wins, regressions and unsupported workloads on pinned hardware.

## Beta · Useful applications

Build complete reference applications alongside the libraries. Use an importer to drive typed JSON, field-path errors, streaming input and safe saves. Use an invoice API to exercise persistence, validation and deployment. Use a concurrent batch worker to test cancellation and failure propagation.

| Priority | Deliver or strengthen |
| --- | --- |
| P0 | Typed JSON encoding and decoding, HTTP clients and servers, files and paths, configuration, CLI arguments, dates and time, SQLite |
| P1 | PostgreSQL, streaming and WebSockets, logging and observability, fixtures and mocks, CSV, structured data, process execution |
| P2 | Optional AI provider integrations, MCP libraries, background jobs and deployment tooling |
| P3 | Native graphical interfaces and mobile experiments once application fundamentals are reliable |

Explore typed request and response handlers with inspectable validation, serialization, error mapping, OpenAPI export and test scaffolding. Keep these capabilities in libraries where possible. Ship official project templates, predictable package resolution and lockfiles, migration guidance, supported platform guarantees and a stability policy.

**Release gate** — Each reference application can be built, tested, upgraded, debugged and deployed from a clean checkout on its declared targets. Publish the support matrix and known limitations.

## Architecture and ownership

Keep one analysis path for the terminal, editor, browser and agent integrations. Extend the existing diagnostics, syntax, types, project, VM, codegen, LSP and WASM crates before introducing new boundaries. Explore a shared typed intermediate representation to reduce backend drift.

| Candidate module or crate | Responsibility |
| --- | --- |
| `ochre-analysis` | Shared project and semantic queries |
| `ochre-protocol` | Versioned machine-readable reports and compatibility fixtures |
| `ochre-guide` | Generated API examples and offline reference |
| `ochre-verify` | Check orchestration and evidence |
| `ochre-ir` | Typed lowering shared by backends |
| `ochre-incremental` | Dependency tracking, invalidation and caches |
| `ochre-permissions` | Capability analysis and enforcement interfaces |
| `ochre-bench` | Reproducible measurements and regression detection |

Extract a crate when multiple consumers need the boundary. Keep source files and Git as the project record. Avoid mandatory ownership annotations, an embedded model dependency, agent-only syntax, premature metaprogramming and a wholesale backend rewrite.

## OchreBench and performance targets

Measure four outcomes independently. A fast binary can still take hours to produce correctly.

| Outcome | Initial experiment or target |
| --- | --- |
| Human learning | Observe five newcomers greeting a user, fixing a field typo and transforming a list. Aim for four completing all three within ten minutes without coaching. |
| Agent onboarding | Essential guide under 2,000 tokens, common API lookup under 250 tokens, first successful program in under 60 seconds, no external docs for core tasks |
| Agent task completion | Aim for 90% first-attempt success on introductory tasks, 95% eventual success on supported tasks and no silent target incompatibilities |
| Relative agent efficiency | Explore 50% fewer tokens per successful task and twice as fast verified completion against each named baseline, holding correctness constant |
| Compiler iteration | On a fixed medium project aim for startup under 20 ms, warm single-function checks under 10 ms, warm project checks under 100 ms, incremental verification under 250 ms, cached test discovery under 20 ms and warm symbol lookup under 5 ms |
| Runtime | Compare startup, throughput, memory, output correctness and artifact size independently for VM, native and browser workloads |

All numbers are hypotheses. Define the reference hardware, corpus, tokenizer and measurement boundaries before setting regression thresholds.

Expand the task suite to cover a calculator CLI, CSV transformation, REST API, type repair, multi-file refactor, database feature, failing-test repair, specification implementation, concurrent processor and version migration. Compare Ochre, Blood, Python, Go, Rust, TypeScript and Zig on equivalent requirements.

- Pin toolchain, agent, model, context and time budgets. Allow each language its official tools. Use fresh sessions, repeated trials, randomized order and independent hidden tests. Include incorrect solutions, timeouts and unsupported cases in the report.
- Record tokens, cost, tool calls, compiler errors, first and final success, retries, elapsed time and remaining incorrect behavior. Include failed-attempt cost when reporting cost per success.
- Check equivalent outputs before timing. Separate cold and warm runs. Use alternating runs on a quiet machine, publish medians, spread, peak memory, raw data and reproduction commands. Include JSON, text processing, retained snapshots, task fan-in and complete applications alongside microbenchmarks.
- Publish losses and uncertainty. Make comparative speed claims only after reproducible results.

## Website and long-term product direction

Keep **A language that forges fast.** Give people two starting paths. Humans get the interactive tour, playground, install guide and project tutorials. Agents get a copyable setup prompt, checked examples, skill, versioned API and protocol reference.

- Keep `/llms.txt` and `/llms-full.txt` generated from release documentation.
- Plan `/agents`, `/agents/quickstart`, `/agents/skills`, `/agents/protocol`, `/agents/examples`, `/skill.md` and `/agent.json`.
- Separate `/benchmarks/agents`, `/benchmarks/compiler` and `/benchmarks/runtime`.
- Explore playground views for source, behavior, tests and permissions.

**Ochre** remains the standalone open-source toolchain. **Ochre Agent Kit** packages guidance and integrations. **Ochre Studio** is a longer-term visual workspace where people can describe an application, approve examples, inspect changes and permissions, verify, deploy and continue editing through source or conversation.

## Research references

[Blood](https://blood-lang.org/), its [agent skill](https://github.com/anomalyco/blood/blob/HEAD/skills/blood/SKILL.md) and its [benchmark methodology](https://github.com/anomalyco/blood-benchmarks/blob/HEAD/METHODOLOGY.md) informed this direction. Revisit the comparison against pinned releases. Keep Ochre's decisions grounded in its own users and measurements.
