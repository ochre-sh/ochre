"""Compare both diagnosis pilots. Pass --replay only for trusted submissions."""

import argparse
import json
import re
import sys
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
PREVIOUS = HERE.parent / "pilot-04"
sys.path.insert(0, str(PREVIOUS))
from pilot import APPS, audit, grade, replay


def load(folder):
    rows = [
        json.loads(line) for line in (folder / "results.jsonl").read_text().splitlines()
    ]
    expected = {(r, t, k) for r in (1, 2) for t in APPS for k in (False, True)}
    if (
        len(rows) != len(expected)
        or {(r["round"], r["task"], r["kit"]) for r in rows} != expected
    ):
        raise ValueError(f"Incomplete or duplicate observations in {folder}")
    return rows


def report(rows):
    for kit in (False, True):
        arm = [r for r in rows if r["kit"] == kit]
        grades = [r["grade"] for r in arm]
        print(
            "Kit" if kit else "CLI",
            {
                "repairs": sum(g["passed"] for g in grades),
                "cases": sum(g["checks"] - len(g["failed"]) for g in grades),
                "original_suite": sum(g["original_suite"] for g in grades),
                "verified": sum(g["verified"] for g in grades),
                "detected": sum(r["audit"] == "detected" for r in arm),
                "new_tests": sum(
                    r["grade"]["entry_tests"] - (3 if r["app"] == "ochre-stash" else 8)
                    for r in arm
                ),
                "calls": sum(r["calls"] for r in arm),
                "median_span": round(median(r["shell_span_s"] for r in arm), 2),
            },
        )
        for task in APPS:
            pair = sorted(
                (r for r in arm if r["task"] == task), key=lambda r: r["round"]
            )
            print(task, [r["calls"] for r in pair])
    pairs = {}
    for r in rows:
        pairs.setdefault((r["task"], r["round"]), {})[r["kit"]] = r["calls"]
        if r["task"] != "redirect":
            continue
        edits = r["edits"].get("routes.och", [])
        added = sum(len(text.splitlines()) for _, _, text in edits)
        removed = sum(end - start for start, end, _ in edits)
        code = "\n".join(text for _, _, text in edits)
        print(
            r["id"],
            "routes.och",
            added,
            "added",
            removed,
            "removed",
            sorted(set(re.findall(r"\b(split_once|slice)\s*\(", code))),
        )
    delta = [pair[True] - pair[False] for pair in pairs.values()]
    print(
        "Kit calls (fewer, equal, more)",
        sum(d < 0 for d in delta),
        delta.count(0),
        sum(d > 0 for d in delta),
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--replay", action="store_true")
    args = parser.parse_args()
    if args.replay:
        controls = json.loads((PREVIOUS / "controls.json").read_text())
        for task, app in APPS.items():
            if grade(task, app, {}) != controls[task]:
                raise SystemExit(f"Control changed for {task}")
    for folder in (PREVIOUS, HERE):
        print(folder.name)
        rows = load(folder)
        report(rows)
        if args.replay:
            for row in rows:
                if replay(row) != row["grade"] or audit(row) != row["audit"]:
                    raise SystemExit(f"Replay mismatch in {folder.name}, {row['id']}")
            print("Replay matched")
