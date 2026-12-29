# OchreBench pilot 01

Ten fresh GPT-6 coding agent sessions completed five small Ochre tasks twice. All ten submissions passed both grading suites on their first submission. The agents could run local checks before submitting. A first submission can therefore include several edits and compiler runs.

| Task | First submissions passed | Shell invocations, rounds 1 / 2 | Additional distinct inputs per round |
| --- | ---: | ---: | ---: |
| CLI calculator | 2/2 | 7 / 7 | 16 |
| JSON importer | 2/2 | 5 / 7 | 10 |
| Typo repair | 2/2 | 3 / 3 | 5 |
| Multi-file refactor | 2/2 | 5 / 6 | 3 |
| Invoice feature | 2/2 | 5 / 4 | 20 |

Each round ran 40 public checks and 61 second-suite checks. The latter repeated five compilation checks, one pricing input (73) and one pricing replacement check. This leaves 54 additional distinct inputs per round. The same inputs were used in both rounds. There were no retries or timeouts.

## Protocol

- Release build of commit `c20528c`, x86-64 Linux. The package version was still alpha.8. No compiler or guide changes between rounds.
- Two shuffled rounds, up to three concurrent participants. Each session started without the parent conversation. The task order in [attempts.jsonl](attempts.jsonl) is launch order within each round.
- Each participant was instructed to use only a provided Bubblewrap shell wrapper. That shell had an isolated network, read-only system tools, the release CLI and an individual writable copy of TASK.md and the starter. No repository, grading feedback, reference solutions or other submissions were mounted. Participants could use the CLI guide. They were told to avoid inspecting the binary or running the embedded benchmark.
- The grader knew the task and model. Participants knew they were being evaluated. Blinding relied on participants following the wrapper restriction and did not protect against prior exposure to a public problem. The release binary itself contains the public benchmark.
- Budget per session was five minutes and ten shell invocations, communicated in the prompt. Invocation counts are self-reported and include batched shell commands. The mean was 5.2. No telemetry was available for per-session elapsed time, tokens or cost. The recorded milliseconds measure grading subprocesses only.
- The independent inputs were written during round one before inspecting submissions, then checked against the reference solutions. The second suite used the same grader with [these cases](cases.json) in place of its public cases. Each tuple contains CLI arguments, an optional Ochre probe and expected output before the newline. These cases are now public. Rotate them before another blind comparison.

## Findings

Both refactor participants searched for legacy relative imports, and both invoice participants wanted integer division guidance. At the tested revision, `ochre guide --search legacy` and `ochre guide --search "integer division"` returned no matches. The typo diagnostic identified the offending field but supplied no suggested correction. Both JSON importers successfully checked the dynamic object shape.

A post-trial probe found an ambiguity in the calculator task. Both submissions rejected a space-padded operand in `add " 2" 3`. The reference printed 5 because `parse_int` trims whitespace. Define the acceptable input grammar and align the reference before scoring this edge case. It did not affect this pilot.

The tasks are small, and all sessions used the same model family. The result gives no estimate of cross-language advantage, performance on larger projects or benefit from the Agent Kit. A useful follow-up would pair harder tasks with and without the installed skill under the same budgets.

## Audit

Each line in the log contains the public grade, extra grade, submitted source files and trial metadata. From the repository root, summarize public results and replay both suites against the current release build.

```sh
python3 benchmarks/ochrebench.py summary benchmarks/trials/pilot-01/attempts.jsonl
python3 -B benchmarks/trials/pilot-01/replay.py
```

Replay executes the archived Ochre code locally. Review the log before running it. Do not use it with untrusted submissions.
