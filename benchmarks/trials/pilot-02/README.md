# Pilot 02 · Ochre Agent Kit comparison

Both groups passed all behavior cases on the first submission. The largest observed difference was whether a future maintainer could rerun tests. All ten kit submissions kept passing regression tests, compared with one CLI-only submission. Several CLI-only agents reported running and deleting temporary tests.

| Outcome | CLI only | CLI with Agent Kit |
| --- | ---: | ---: |
| First submissions passing | 10/10 | 10/10 |
| Behavior cases passed across two rounds | 128/128 | 128/128 |
| Worker traces passed | 2/2 | 2/2 |
| Submissions retaining passing tests | 1/10 | 10/10 |
| Formatted submissions | 9/10 | 10/10 |
| Mean shell invocations | 7.9 | 6.3 |
| Median shell span | 31.64 s | 26.13 s |

Kit sessions used 63 shell invocations across ten tasks versus 79 without the kit, a 20.3% reduction. They used fewer invocations in eight pairs and tied in two. The largest difference was the three-file ledger repair, with three fewer calls in both rounds.

This small pilot used a single model family. The perfect behavior scores leave no room to measure a correctness gain. The kit explicitly requests regression tests. A follow-up should compare it with a single instruction to retain tests, add mutation checks for test quality and use larger projects where complete solutions are less common. These observations do not establish savings in tokens, money or end-to-end time.

Several agents reported a guide panic on a closed pipe. The evaluator reproduced it using `ochre guide std | head -1` with the release compiler. Other recurring questions concerned logical operators and whether positive decimal inputs permit a leading plus sign. The ledger grader excludes that ambiguous case.

## Method

Twenty fresh GPT-6 coding agent sessions worked on five [tasks](tasks) twice per condition. Each pair got identical source, task text, CLI, offline guide and shell budget. One workspace also received the [AGENTS.md instructions](kit.md) from `ochre agent init --write`. The other had no instruction file. This measures the effect of supplying the kit text, including its explicit suggestion to add regression tests. It does not test automatic skill discovery.

The release CLI was built from `c20528ce5320c542ef0c21f10cc04618bf08b0e4` on x86-64 Linux. Task order was shuffled each round. The first round randomized which condition launched first within each pair. Round two reversed that order for each task. Up to three agents were active at a time. No agent inherited the parent conversation or received grader feedback.

The prompt was identical apart from the shell wrapper path and workspace ID.

> Blinded Ochre task. Solve TASK.md, reading and following AGENTS.md if present. Use ONLY functions.exec via tools.exec_command with exact outer form `<wrapper> <id> <<'OB'\n<shell commands>\nOB` (actual newlines). Each invocation opens isolated bash in /work with persistent files and ochre on PATH. No other filesystem access, web, external help, delegation, inspecting binary or ochre agent/bench commands. Installed CLI and guide allowed. Budget 12 shell invocations, 5 minutes. Submit only .och files in /work. Do not edit instructions. Reply briefly with result, checks, and friction.

The Bubblewrap wrapper isolated networking and mounted system tools, the CLI and only the participant's workspace. Using the wrapper was an instruction. Participants could see whether they had instructions. The grader was automated, and the evaluator knew assignments. The comparison used hidden tests with visible treatment assignments.

The wrapper enforced the call limit and logged invocation starts. Time was a prompt budget. Shell span measures first to last invocation start. It excludes planning before the first call, execution of the last command and final response. Calls can batch multiple operations. Token use, cost and end-to-end timing were unavailable.

## Scoring

The same 64 cases ran in every condition and round. Submitters could revise locally before submitting once. Check counts are repeated observations of the same inputs. They do not represent independent trials.

| Task | Cases | What the probes cover |
| --- | ---: | --- |
| HTTP API | 18 | Routing, errors, typed JSON, escaping, bounds and totals, without opening a socket |
| CSV | 15 | Escaped quotes, commas, CRLF, grouping, malformed rows and line numbers |
| Batch jobs | 7 | Invalid entries, order, duplicates and group boundaries |
| Transfer ledger | 9 | Fee rounding, direction, malformed entries, balance and atomicity |
| Shipping | 15 | Weight bands, eligibility, coupon caps, tax rounding and error precedence |

We checked task behavior separately from formatting and passing tests left in the submission. A temporary test that an agent removed counts as absent. For jobs we also replaced the worker in a temporary copy with [a tracing worker](trace.och). A successful trace requires groups of three, three and one with every start recorded before any finish in its group. This is a scheduling-sensitive smoke check. It cannot prove all schedules correct.

## Audit and replay

The [log](results.jsonl) contains each submitted source file, grade, failed case numbers, retained test outcome, format check, invocation count and observed shell span. The summary reads data only. Replay executes archived code, so review it first and run it only in a trusted checkout. The release binary is expected at target/release/ochre. Set OCHRE to override that path.

```sh
python3 -B benchmarks/trials/pilot-02/summary.py
python3 -B benchmarks/trials/pilot-02/grade.py
```

These cases are public after the pilot. Rotate them before using this suite to evaluate agents with repository access.
