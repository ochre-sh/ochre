"""Summarize both arms of the paired pilot without executing any Ochre code."""

import json
from pathlib import Path
from statistics import mean, median

rows = [
    json.loads(line)
    for line in Path(__file__)
    .with_name("results.jsonl")
    .read_text(encoding="utf8")
    .splitlines()
]
groups = {}
for kit in (False, True):
    arm = [row for row in rows if row["kit"] == kit]
    groups[kit] = {(row["round"], row["task"]): row for row in arm}
    if len(arm) != 10 or len(groups[kit]) != len(arm):
        raise ValueError("Expected two trials for each task")
    print(
        "Kit" if kit else "CLI only",
        {
            "passed": sum(r["grade"]["pass"] for r in arm),
            "cases_passed": sum(
                r["grade"]["checks"] - len(r["grade"]["failed"]) for r in arm
            ),
            "formatted": sum(r["quality"]["formatted"] for r in arm),
            "retained_passing_tests": sum(r["quality"]["tests"] == "pass" for r in arm),
            "mean_calls": mean(r["calls"] for r in arm),
            "median_shell_span_s": round(median(r["shell_span_s"] for r in arm), 2),
        },
    )
if groups[True].keys() != groups[False].keys():
    raise ValueError("Unmatched arms")
for key in sorted(groups[True]):
    control, kit = [groups[k][key] for k in (False, True)]
    print(*key, "calls (CLI, kit)", control["calls"], kit["calls"])
