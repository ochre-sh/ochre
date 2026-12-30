# Pilot 03 · Repository maintenance with and without the Ochre Agent Kit

## Results

Both groups delivered every requested feature on their first graded submissions. The kit group used 54 shell invocations across eight submissions against 65 for CLI only, a 16.9% reduction. It used fewer calls in six pairs, tied in one and used one more call in one pair. Three CLI-only submissions failed verification solely on formatting (first-round edit and prune, second-round retag).

| Outcome | CLI only | CLI with kit |
| --- | ---: | ---: |
| Feature passes | 8/8 | 8/8 |
| Hidden scenarios passed over two rounds | 136/136 | 136/136 |
| Original suites preserved and passing | 8/8 | 8/8 |
| Full project verification passed | 5/8 | 8/8 |
| Additional passing entry tests | 12 | 9 |
| Submissions whose tests caught feature removal | 8/8 | 8/8 |
| Mean shell invocations | 8.13 | 6.75 |
| Median shell span | 57.12 s | 52.89 s |

In [Pilot 02](../pilot-02/README.md), only one CLI-only submission kept passing tests. Here, both groups consistently added useful tests. Existing examples in the repositories and the explicit instruction to run the suite may have helped. This experiment cannot isolate their influence. Test counts alone do not measure depth of coverage.

The 68 hidden scenarios were repeated twice per group. The eight pairs cover four specified features on two applications with a single model family. The perfect behavior scores leave no room to measure a correctness gain. Invocation counts cannot establish token savings or a speed advantage. A follow-up should use partially specified maintenance bugs and compare the full kit with a minimal instruction to format changes and run verification.

## Tooling observations

Seven kit participants reported a broken-pipe panic when truncating map output. Several participants worked around missing string prefix helpers. The existing applications write the destination file directly, even when a temporary copy is verified first. A successful dry-run and validation test does not establish crash-safe persistence.

## Applications and tasks

These are isolated copies of two projects from [ochre-sh/examples at e6c968c](https://github.com/ochre-sh/examples/tree/e6c968c2dc015df22f1ec95ed667cbaf40a2bef2), distributed under the [MIT license](apps/LICENSE). The study used the checked-in source, documentation, manifests and static UI. No live application data or checkout history was included. We ran the pinned formatter before the trial, replaced registry dependencies with local paths and supplied slug, uuid and hex from the Ochre checkout. Both starters passed the original suite and project verification.

| Repository | Application source | Existing tests | Feature | Hidden cases |
| --- | ---: | ---: | --- | ---: |
| Ochre Stash | 881 lines | 3 | [Merge and rename tags](tasks/tags.md) | 14 |
| Ochre Stash | 881 lines | 3 | [Guarded edits using the current version](tasks/edit.md) | 16 |
| Ochrebin | 1,006 lines | 8 | [Move a link while preserving hit tracking](tasks/move.md) | 18 |
| Ochrebin | 1,006 lines | 8 | [Prune pastes without disrupting existing routes](tasks/prune.md) | 20 |

Each participant received one feature request and the same [repository constraints](tasks/common.md). Both projects use Edition 2026 imports, a persistent JSON store and integration tests. Changes had to cross the storage and application layers. These tickets covered feature development in existing code. They did not require finding an unknown bug without a specification.

## Method

We used the release binary from Ochre commit `c20528ce5320c542ef0c21f10cc04618bf08b0e4` for both groups. Each feature ran twice per group in fresh GPT-6 agent sessions with no parent conversation. Both groups had the CLI and offline guide. The treatment group also got [the generated AGENTS.md](../pilot-02/kit.md) via `ochre agent init --write`. The experiment tests supplying that text, including the suggestion to keep a regression test. It does not measure automatic discovery by different editors.

The four tickets were shuffled each round. Within each pair, the launch order was randomized for round one and reversed for round two. Up to three sessions ran concurrently. The wrapper used Linux Bubblewrap with isolated networking, system tools and one writable workspace per participant. The same instructions went to every agent, varying only the wrapper path and ID.

> Solve TASK.md. Read and follow AGENTS.md if present. Only use functions.exec via tools.exec_command with exact outer form `<wrapper> <id> <<'OB'\n<shell commands>\nOB` (actual newlines). Each invocation opens isolated bash in /work with persistent files and ochre on PATH. No other filesystem access, web, delegation, binary inspection or ochre agent/bench. Budget 16 shell invocations, 6 minutes. Submit in place. Reply briefly with results and friction.

The 16-call limit was enforced by the wrapper. The time budget was communicated in the prompt. Hidden checks were written before the sessions, and the agents did not receive feedback from the grader. Participants could see their instructions, the evaluator knew group assignments, and using the wrapper was required by instruction. Each agent submitted once after any local checks. Shell invocations can batch multiple commands. Shell span is the interval between first and last invocation starts, excluding initial planning and final completion. Token usage, cost and end-to-end time were unavailable.

## Grading

A passing submission preserves the original entry file and tests, passes the project entry test suite, changes both application and storage modules and passes every hidden scenario. Tests exercise the public CLI dispatch and HTTP handler directly in disposable directories. They check persisted records, error handling, data ordering, unchanged bytes on rejected updates and dry runs, and existing routes after changes. The module check detects changed files, not the exact placement of every responsibility. Tests do not establish crash safety, simulate every disk failure or exercise live network traffic.

The separate verification metric includes formatting. We also ran a secondary test-quality audit after the trial began. We kept the participant's entry file, including appended tests, and restored the original application modules. A retained test that fails on this rollback and passes on the submission detects removal of the feature. This is a coarse check of coverage, not a measure of sensitivity to every defect.

## Reproduction

The [archived results](results.jsonl) store submitted changes as line replacements relative to each application snapshot, in launch order. For each file, apply each triple in reverse order, replacing the original zero-based half-open line range with the given text. Each row includes the treatment, task, shell measurements, grade and rollback outcome.

Use Python 3.10+ and a Linux host with Bubblewrap and unprivileged user namespaces. Run from the compiler checkout. The summary reads the archive without executing agent code. Review source before replaying. The grader uses the local release CLI and packages, which may change with the checkout. For exact reproduction, use the compiler and packages at the pinned revision above.

```sh
cargo build --release --locked -p ochre-cli
python3 -B benchmarks/trials/pilot-03/summary.py
python3 -B benchmarks/trials/pilot-03/grade.py
python3 -B benchmarks/trials/pilot-03/audit.py
```

To set up a new workspace, run either command below. The destination must be new. The helper prepares the project, not the sandbox. For independent evaluation keep the checkout and grader outside participant workspaces, and replace the now-public tickets and scenarios.

```sh
python3 -B benchmarks/trials/pilot-03/prepare.py move /tmp/ochre-move-cli
python3 -B benchmarks/trials/pilot-03/prepare.py move /tmp/ochre-move-kit --kit
```
