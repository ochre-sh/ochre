# Pilot 07 · Parcel tasks after compiler and guide changes

Every fresh submission passed all hidden checks and full verification. The kit group used 6.7% fewer shell invocations, down from 27.8% in Pilot 06. Five pairs tied. The two-call difference came entirely from the second express-shipping pair.

| Outcome | 06 CLI | 06 kit | 07 CLI | 07 kit |
| --- | ---: | ---: | ---: | ---: |
| First submissions passing | 6/6 | 6/6 | 6/6 | 6/6 |
| Hidden scenarios across two rounds | 74/74 | 74/74 | 74/74 | 74/74 |
| Full verification | 6/6 | 6/6 | 6/6 | 6/6 |
| Added passing project tests | 16 | 10 | 15 | 11 |
| Replies stating both policy choices | 2/2 | 2/2 | 2/2 | 2/2 |
| Shell calls | 36 | 26 | 30 | 28 |

| Calls by ticket | 06 CLI | 06 kit | 07 CLI | 07 kit |
| --- | ---: | ---: | ---: | ---: |
| Compiler recovery | 4 + 4 | 4 + 4 | 4 + 4 | 4 + 4 |
| Scanner retries | 6 + 6 | 4 + 4 | 4 + 4 | 4 + 4 |
| Express service | 9 + 7 | 5 + 5 | 7 + 7 | 7 + 5 |

Combined calls fell from 62 to 58. Scanner retries accounted for the entire reduction. The two fewer CLI-only feature calls were offset by two additional kit feature calls. Both groups already had perfect scores, so the experiment could only reveal a regression in correctness. The small number of pairs gives little evidence for a consistent kit advantage on these tasks.

## What agents encountered

Both kit recovery agents ran `ochre map --json` before editing. Neither CLI-only recovery agent did. In a separate control, the broken starter returned a partial index of all six modules with exit 1. Pilot 06 had returned only the error. The new map still reports the syntax error first. After repairing the missing parenthesis alone, we saw three diagnostics with suggestions for `Parcel`, `split` and `tracking`. The duplicate imported-type error was gone, and the field diagnostic named `model.Parcel`.

All four feature agents requested `guide arithmetic`. Both CLI-only feature sessions also tried `guide structs`, which found the types lesson, and `guide operators` and `guide min`, which found no entry. All four scanner sessions requested `Set` or `sets`. One also tried `Dict`, which missed. These observations come from the commands in the submitted shell batches. The archive records direct lesson and alias requests in `guide_lookups`, excluding the index, std, search, list and help. A request does not tell us how much of the output the agent read.

All four scanner agents explained the same policy in their replies. They used case-sensitive IDs after trimming, took the first valid weight and preserved first-valid order. The [grader](../pilot-06/trial.py) allowed multiple consistent policies, as in Pilot 06.

## Method

Twelve fresh GPT-6 sessions repeated the [Pilot 06 protocol](../pilot-06/README.md) with release CLI `47eec9af06c78a4440fe82eeb5a6a9a3dd9d8fc6`. Each of three tickets ran twice per condition. We shuffled ticket order per round, randomized the starting condition per pair and reversed that condition in round two. Up to three sessions ran concurrently. The [prompt](../pilot-03/README.md#method) kept the six-minute budget and the wrapper enforced 16 invocations. Each session used a separate Bubblewrap workspace with isolated networking. We recorded shell batches outside the workspace for guide and map observations.

Agents received no parent history, grading feedback or access to solutions. They could see their own instructions. The evaluator knew assignments. Both groups had the offline guide. Only the kit group received generated AGENTS.md, checked byte for byte against [the prior text](../pilot-02/kit.md). Untouched starters failed the same 6 recovery, 8 ambiguity and 7 feature cases as before. Each arm saw 37 distinct scenarios twice. Participants submitted once after local checks.

Shell calls can batch commands. Pilot 06 had two long overlapping gaps in its timing logs. We make no speed, cost or token claims. The two compiler revisions ran at different times, and the improvements shipped together. Only the kit comparison within each pilot was paired. The other [earlier pilots](../../README.md) used different tasks.

## Replay

The [archive](results.jsonl) contains changed source files, grades and invocation offsets. The first command summarizes both archives without executing submissions. Use the second only for trusted code with Linux Bubblewrap, user namespaces and the pinned release CLI built with `cargo build --release --locked -p ochre-cli`. It repeats the execution and verification checks for both pilots. Shell observations and participant replies cannot be recreated by replay.

```sh
python3 -B benchmarks/trials/pilot-07/compare.py
python3 -B benchmarks/trials/pilot-07/compare.py --replay
```
