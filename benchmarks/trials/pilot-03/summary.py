"""Read archived outcomes without executing the submissions."""

import json
from pathlib import Path
from statistics import mean, median

rows = [
    json.loads(line)
    for line in Path(__file__).with_name("results.jsonl").read_text().splitlines()
]
for kit in (False, True):
    arm = [r for r in rows if r["kit"] == kit]
    grades = [r["grade"] for r in arm]
    print(
        "Agent Kit" if kit else "CLI",
        {
            "submissions": len(arm),
            "feature_passes": sum(g["passed"] for g in grades),
            "cases_passed": sum(g["checks"] - len(g["failed"]) for g in grades),
            "suite_passes": sum(g["original_suite"] for g in grades),
            "verify_passes": sum(g["verified"] for g in grades),
            "new_tests": sum(
                max(
                    0,
                    r["grade"]["entry_tests"] - (3 if r["app"] == "ochre-stash" else 8),
                )
                for r in arm
            ),
            "caught_feature_removal": sum(r["audit"] == "detected" for r in arm),
            "mean_calls": mean(r["calls"] for r in arm),
            "median_shell_span_s": round(median(r["shell_span_s"] for r in arm), 2),
        },
    )
for row in rows:
    g = row["grade"]
    print(
        row["id"],
        row["task"],
        "kit" if row["kit"] else "cli",
        row["calls"],
        row["audit"],
        g["failed"],
    )
