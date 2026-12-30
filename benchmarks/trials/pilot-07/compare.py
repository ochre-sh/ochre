"""Compare the parcel trials. Only use --replay with trusted submissions."""

import argparse
import json
import sys
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
PREVIOUS = HERE.parent / "pilot-06"
sys.path.insert(0, str(PREVIOUS))
from trial import TASKS, replay


def load(folder):
    rows = [
        json.loads(line) for line in (folder / "results.jsonl").read_text().splitlines()
    ]
    expected = {(n, t, k) for n in (1, 2) for t in TASKS for k in (False, True)}
    if (
        len(rows) != len(expected)
        or {(r["round"], r["task"], r["kit"]) for r in rows} != expected
    ):
        raise ValueError(f"Incomplete or duplicate trial in {folder}")
    for row in rows:
        if len(row["call_offsets_ms"]) != row["calls"] or not 1 <= row["calls"] <= 16:
            raise ValueError(f"Invalid shell count for {row['id']}")
    return rows


def report(rows):
    for kit in (False, True):
        arm = [r for r in rows if r["kit"] == kit]
        grades = [r["grade"] for r in arm]
        print(
            "Kit" if kit else "CLI",
            {
                "passed": sum(g["passed"] for g in grades),
                "scenarios": sum(g["checks"] - len(g["failed"]) for g in grades),
                "verified": sum(g["verified"] for g in grades),
                "new_tests": sum(max(g["project_tests"] - 1, 0) for g in grades),
                "calls": sum(r["calls"] for r in arm),
                "median_span": round(median(r["shell_span_s"] for r in arm), 2),
            },
        )
        for task in TASKS:
            pair = sorted(
                (r for r in arm if r["task"] == task), key=lambda r: r["round"]
            )
            print(task, [r["calls"] for r in pair])
    pairs = {}
    for r in rows:
        pairs.setdefault((r["round"], r["task"]), {})[r["kit"]] = r["calls"]
    delta = [p[True] - p[False] for p in pairs.values()]
    print(
        "Kit calls (fewer, same, more)",
        sum(d < 0 for d in delta),
        delta.count(0),
        sum(d > 0 for d in delta),
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--replay", action="store_true")
    args = parser.parse_args()
    for folder in (PREVIOUS, HERE):
        rows = load(folder)
        print(folder.name)
        report(rows)
        if args.replay:
            for r in rows:
                if replay(r["task"], r["edits"]) != r["grade"]:
                    raise SystemExit(f"Replay mismatch in {folder.name}, {r['id']}")
            print("All twelve grades reproduced")
