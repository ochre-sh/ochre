# OchreBench v1

OchreBench grades small programming tasks and measures the installed toolchain separately. The [first Linux report](baseline-linux.json) contains **40 passing reference checks** and five rejected starters. These are controls for the grader. The [first blinded pilot](trials/pilot-01/README.md) records ten separate agent submissions. The [paired Agent Kit pilot](trials/pilot-02/README.md) compares twenty fresh sessions on five harder tasks. The [repository pilot](trials/pilot-03/README.md) measures feature work and regression tests in two existing applications. The [diagnosis pilot](trials/pilot-04/README.md) uses symptom reports for four pre-existing bugs. The [diagnosis rerun](trials/pilot-05/README.md) compares fresh sessions on those reports after the string and diagnostic changes. The [parcel pilot](trials/pilot-06/README.md) tests compiler recovery, policy choices and a change spanning five modules. The [parcel rerun](trials/pilot-07/README.md) repeats the same tickets with the improved CLI.

## Run from the CLI

A development build includes the runner and fixtures. Run it from any directory with Python 3.10+ and a system C linker available. It benchmarks the executable you invoke. For a checkout, build as shown below and substitute `./target/release/ochre` for `ochre`.

```sh
ochre bench
ochre bench --json > before.json
ochre bench --compare before.json
ochre bench --compare before.json --json > after.json
```

The default summary shows reference checks, starter rejections and median timings. Use `--rounds 5` to change the number of measured runs or `--timeout 30` to allow 30 seconds per process. The standalone Python baseline accepts these same options.

Comparison accepts a successful schema 1 JSON report, including reports from the original Python runner. The percentage is the change in elapsed time relative to the saved median. A negative value means faster. The JSON report adds `comparison.phases` with `baseline_ms`, `delta_ms` and `delta_percent` for each phase. Hardware, platform and compiler target mismatches trigger warnings. Timing changes alone never fail the command.

Use the same build profile and a quiet machine. A debug CLI measures debug performance. Keep the old report in a separate file so shell redirection cannot truncate it before comparison.

## Reproduce the baseline

From the repository root, use Python 3.10+, Rust and a working system C linker. The runner uses the Python standard library. Set `OCHRE` to override the default release binary.

```sh
cargo build --locked --release -p ochre-cli
python3 -B -m unittest discover -s benchmarks
python3 benchmarks/ochrebench.py baseline --rounds 7 --json > /tmp/ochrebench.json
```

The baseline exits nonzero if any starter passes, any reference fails, a starter times out or the profile fails. CI runs correctness tests against the debug compiler. It enforces no speed thresholds.

| Task | What the grader checks | Checks including compilation |
| --- | --- | ---: |
| calculator | Signed arithmetic, invalid numbers, unknown operations and arity | 10 |
| json-import | Field extraction, Unicode, extra fields, invalid shapes and types | 13 |
| typo | Repair a struct field access and preserve greetings for different names | 4 |
| refactor | Move pricing across files and delegate both callers to the replacement rule | 5 |
| invoice | Preserve subtotal, apply discounts before tax and round half cents up | 8 |

## Run a trial

Create a fresh directory for each trial. Give the participant only that directory, the selected toolchain and the instructions in TASK.md. Keep the grader and reference solutions outside the participant workspace.

```sh
python3 benchmarks/ochrebench.py prepare typo /tmp/ochre-trial-01
# After the participant submits their changes
python3 benchmarks/ochrebench.py grade typo /tmp/ochre-trial-01 \
  --agent model-and-config --trial 01 --log /tmp/ochre-trials.jsonl
python3 benchmarks/ochrebench.py summary /tmp/ochre-trials.jsonl
```

**Run trusted submissions only.** Grading executes submitted code with the runner's permissions. A temporary directory and timeout provide no security isolation. For external submissions use a disposable sandbox without secrets or network access and limit resources.

The runner copies regular top-level `.och` files and checks main.och for VM compatibility. It compares exact stdout including the final newline and requires exit zero. Library probes run separately from the submitted functions. The refactor check replaces pricing.och in the temporary copy to catch duplicated logic. The timeout defaults to ten seconds per process. Failures exit 1 after recording the attempt.

Reuse the same agent, trial ID and task for retries. Log a fresh ID for independent repetitions. Use one log per compiler and agent configuration. Optional `--tokens`, `--cost-usd`, `--seconds` and `--tool-calls` describe **only that attempt**. Supply these from the agent session. The runner measures grading time separately. The summary counts first and final passes in log order and divides all attempt costs, including failures, by final successes. Missing metrics and zero-success denominators produce null.

The cases are public. Use new held-out inputs, fresh sessions, randomized task order and identical budgets before comparing agents. Record the model revision, tokenizer, tool access, environment and retry policy alongside each log. The harness does not call model providers.

## Initial timing results

The release CLI at revision `314cb54` ran on an Intel Core i5-8350U under x86-64 Linux with Rust 1.94.1 and GCC 13.3.0. Both backends printed 46368 for [fib(24)](fib.och). The native executable was 17,552 bytes.

| Phase | Median ms | Min–max ms | Peak RSS KiB |
| --- | ---: | ---: | ---: |
| CLI startup with --version | 6.33 | 5.28–7.97 | 3,724 |
| Syntax and type check | 7.08 | 5.78–8.95 | 4,812 |
| VM run from source | 240.27 | 225.96–280.17 | 5,240 |
| Native build including linking | 139.92 | 134.90–146.65 | 10,896 |
| Run existing native executable | 5.58 | 4.98–6.31 | 1,764 |

Each measurement includes fresh process startup and output capture. The runner records the first round separately, then alternates forward and reverse phase order for seven rounds. OS caches are uncontrolled. Each execution must produce the expected output. Linux GNU time measures peak resident memory in a separate run when available.

This tiny recursive workload is sensitive to launch overhead. VM timing includes compilation, and native execution excludes the build. These results cannot establish a general speedup or predict agent productivity.
