"""Read the recorded outcomes without executing participant code."""

import json
from pathlib import Path
from statistics import median

rows = [
    json.loads(line)
    for line in Path(__file__).with_name("results.jsonl").read_text().splitlines()
]
for kit in (False, True):
    arm = [row for row in rows if row["kit"] == kit]
    print("Kit" if kit else "CLI")
    for task in ("recovery", "ambiguity", "feature", "all"):
        group = [r for r in arm if task == "all" or r["task"] == task]
        grades = [r["grade"] for r in group]
        print(
            task,
            {
                "passes": sum(g["passed"] for g in grades),
                "scenarios": sum(g["checks"] - len(g["failed"]) for g in grades),
                "verified": sum(g["verified"] for g in grades),
                "added_tests": sum(max(g["project_tests"] - 1, 0) for g in grades),
                "calls": sum(r["calls"] for r in group),
                "median_span": round(median(r["shell_span_s"] for r in group), 2),
            },
        )
