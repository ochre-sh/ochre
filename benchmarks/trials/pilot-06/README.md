# Pilot 06 · Shipping changes across modules

All 12 first submissions passed every scenario and full project verification. The kit group used 26 shell calls against 36 for CLI only, a 27.8% reduction. Four matched pairs used fewer calls with the kit and two tied. The CLI-only group added more passing tests.

| Outcome across two rounds | CLI only | CLI with kit |
| --- | ---: | ---: |
| Passing submissions | 6/6 | 6/6 |
| Hidden scenarios | 74/74 | 74/74 |
| Full verification | 6/6 | 6/6 |
| Added passing project tests | 16 | 10 |
| Replies stating both policy choices | 2/2 | 2/2 |
| Mean shell calls per submission | 6.00 | 4.33 |

| Ticket | CLI calls by round | Kit calls by round | Checks per submission |
| --- | ---: | ---: | ---: |
| [Recover a broken build](tasks/recovery.md) | 4 + 4 | 4 + 4 | 6 |
| [Handle scanner retries](tasks/ambiguity.md) | 6 + 6 | 4 + 4 | 17 |
| [Add express service](tasks/feature.md) | 9 + 7 | 5 + 5 | 14 |

## What the agents did

**Recovery.** Every agent restored compilation and preserved typed decoding. Six injected faults across four modules covered a missing parenthesis, a misspelled method, an invalid comparison, an imported type typo and two field typos. Each fault also failed a separate static check when injected alone. The CLI tests exercised empty input, Unicode, whitespace, invalid rows, bounds, repeated shipments and totals.

Both kit agents reported that the syntax error blocked `ochre map`. We reproduced this on the starter. Both `map --json` and `check --json` returned E0102 alone. Repairing just the parenthesis exposed helpful suggestions for `split` and `tracking`. It also exposed duplicate E0206 reports for `Parcle`, no suggestion for the imported `Parcel`, and the internal name `model.Parcel#3` in a field error. A useful next step is to show unaffected declarations during syntax errors and resolve imported names in hints.

**Ambiguity.** All four agents chose the first valid weight for a trimmed, case-sensitive ID and preserved first-valid order. Each stated those choices in its final response. We manually recorded these responses separately from execution. The grader required consistent behavior across the whole suite. It allowed case-sensitive or folded keys, first, last, minimum or maximum valid weights, and multiple label and ordering conventions. This covers a finite set of interpretations. The agents converged on one policy, so this task gave little evidence about handling competing priorities.

**Feature.** Every agent changed the model, input, rates, output and batch modules. The independent probe checked old and express constructors, direct pricing and labeling, and decoding. The remaining cases checked CLI behavior including the surcharge cap, block rounding, service validation, repeats and counts. Both CLI-only agents put an extra direct-construction test in the output module. Project test counts include those two tests and exclude the original test. Test counts alone cannot establish coverage.

## Design and limits

We ran 12 fresh GPT-6 sessions on the [six-module application](app/src) with the same release CLI as [Pilot 05](../pilot-05/README.md), revision `1279380bb34f24c37bb5b90794ba538066470d22`. The [previous prompt](../pilot-03/README.md#method), isolation wrapper and [kit instructions](../pilot-02/kit.md) were unchanged apart from paths and session IDs. Agents received the relevant ticket and [common instructions](tasks/common.md). The kit group also received the generated AGENTS.md. Participants knew their instructions and had no parent history, grading feedback or access to the hidden scenarios. The evaluator knew assignments.

We shuffled tasks per round, randomized which group started each pair in round one and reversed that order in round two. Up to three sessions ran concurrently. Bubblewrap isolated the workspace and network. Each session had a wrapper-enforced 16-call limit and six minutes in the prompt. Calls could batch commands. Two overlapping gaps over five minutes in sessions j and k make timing unreliable. The archive retains call offsets. We draw no speed, cost or token conclusions.

Each group saw 37 scenarios twice. Before launch, the recovery, ambiguity and feature starters respectively failed 6, 8 and 7 cases. Positive controls passed the behavior checks. We graded a single submission per session. Passing required the original entry source prefix, passing entry tests and all hidden scenarios. Verification was scored separately. The small application exercised more modules than the earlier repairs. Its size and tasks differ from Pilot 05, so the call counts are comparable within this pilot only.

## Inspect and replay

Read [the archived submissions](results.jsonl) and metrics without executing agent code.

```sh
python3 -B benchmarks/trials/pilot-06/summary.py
```

For trusted submissions, use Linux with Bubblewrap and user namespaces. Build the pinned release CLI above or set OCHRE to its absolute path. Replay reconstructs edited files in clean project copies. It checks execution and verification results. The transcript observations and wrapper measurements are separate.

```sh
cargo build --release --locked -p ochre-cli
python3 -B benchmarks/trials/pilot-06/trial.py
python3 -B benchmarks/trials/pilot-06/trial.py --prepare recovery /tmp/parcel-example --kit
```

Use `ambiguity` or `feature` for the other tickets. Omit `--kit` for CLI only. Preparation creates files without isolating the session. Use new hidden cases if participants can access this archive.
