"""Prepare fresh tasks, archive submissions and replay in Bubblewrap."""

import argparse
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "pilot-03"))
from grade import CLI, run

FAULTS = [
    ("input", "row.split(", "row.splt("),
    ("input", "fields.len() != 2", 'fields.len() != "2"'),
    ("rates", "p: Parcel", "p: Parcle"),
    ("rates", "p.weight", "p.weigth"),
    ("output", "p.tracking", "p.traking"),
    ("batch", 'lines.join(";")', 'lines.join(";"'),
]
TASKS = ("recovery", "ambiguity", "feature")


def prepare(root, task, kit=False):
    shutil.copytree(HERE / "app", root)
    if task == "recovery":
        for mod, a, b in FAULTS:
            path = root / "src" / f"{mod}.och"
            text = path.read_text()
            assert text.count(a) == 1
            path.write_text(text.replace(a, b))
    (root / "TASK.md").write_text(
        "".join(
            (HERE / "tasks" / f"{name}.md").read_text() for name in (task, "common")
        )
    )
    if kit:
        subprocess.run([CLI, "agent", "init", root, "--write"], check=True)


BASE = [
    ([], "total:0"),
    (["a|1", "b|999"], "a:120;b:20080;total:20200"),
    (
        ["  猫  | 3 ", " |2", "bad", "x|0", "z|-1", "m|1000", "m|oops", "y|4|x"],
        "猫:160;total:160",
    ),
    (["Ab|6", "C|10", "d|8"], "Ab:220;C:300;d:260;total:780"),
    (["a|", "|2", "x|2|", "1"], "total:0"),
]
REPEAT = [(["a|1", "a|2", "A|1"], "a:120;a:140;A:120;total:380")]
DUP = [
    ["a|2", "a|2"],
    [" x |1", "x|5"],
    ["b|3", "b|bad", "b|7"],
    ["x|0", "x|6", "x|1000"],
    ["a|1", "b|2", "a|3", "c|4", "b|5"],
    ["a|5", "a|1", "a|4"],
    ["A|1", "a|2"],
    ["X|3", "y|4", "x|9", "Y|2"],
    [" Cat |7", "cat|3", "Cat|5"],
    ["ab|1", "abc|1", "ab|1"],
    ["猫|5", "猫|3"],
    ["y|2", "x|3", "y|0", "x|bad"],
]
EXPRESS = [
    (["a|1|express"], "a!:170;express:1;total:170"),
    (["x| 5 | express ", "y|6|express"], "x!:250;y!:320;express:2;total:570"),
    (["s|3|standard", "z|1"], "s:160;z:120;total:280"),
    (
        ["a|30|express", "b|31|express", "c|999|express"],
        "a!:1000;b!:1020;c!:20380;express:3;total:22400",
    ),
    (
        [
            "s|1|Express",
            "a|2|express|",
            "|3|express",
            "x|0|express",
            "t|1000|express",
            "a|1| ",
            "t|5|fast",
        ],
        "total:0",
    ),
    (
        [" s |9| standard ", "s|10|express", "s|10|express", "r|2"],
        "s:280;s!:400;s!:400;r:140;express:2;total:1220",
    ),
    (["猫|11|express", "q|20|standard"], "猫!:470;q:500;express:1;total:970"),
]
PROBE = """from "model" import Parcel
from "input" import decode
from "rates" import cents
from "output" import label

let old = Parcel { tracking: "s", weight: 6 }
let fast = Parcel { tracking: "x", weight: 11, express: true }
say(old.express)
say(cents(fast))
say(label(fast))
match decode("a|2|express") {
    Some(p) => { say(p.express) },
    None => { say("missing") },
}
"""


def policies():
    # Require one coherent interpretation across the entire suite.
    for folded in (False, True):
        for pick in ("first", "last", "min", "max"):
            for order in ("first", "selected", "last"):
                for case in ("first", "selected", "lower", "upper", "last"):
                    yield folded, pick, order, case


def expected(rows, policy):
    folded, pick, order, case = policy
    groups = {}
    for i, row in enumerate(rows):
        name, raw = row.split("|")
        if raw.isdigit() and 1 <= int(raw) <= 999:
            name = name.strip()
            groups.setdefault(name.lower() if folded else name, []).append(
                (i, name, int(raw))
            )
    lines = []
    total = 0
    for options in groups.values():
        first, last = options[0], options[-1]
        chosen = {
            "first": first,
            "last": last,
            "min": min(options, key=lambda x: x[2]),
            "max": max(options, key=lambda x: x[2]),
        }[pick]
        by = {"first": first, "last": last, "selected": chosen}
        label = by[case][1] if case in by else getattr(first[1], case)()
        cost = 100 + 20 * chosen[2]
        total += cost
        lines.append((by[order][0], f"{label}:{cost}"))
    return ";".join([text for _, text in sorted(lines)] + [f"total:{total}"])


def output(root, *args):
    out = run(root, "run", *args)
    return out.stdout if out.returncode == 0 else None


def grade(root, task):
    tests = run(root, "test", "src/main.och")
    count = re.search(r"(\d+) passed, 0 failed", tests.stdout)
    verification = run(root, "verify", "--json")
    verified = verification.returncode == 0
    project_tests = sum(
        int(match[1])
        for check in json.loads(verification.stdout)["checks"]
        if check["name"] == "tests" and check["status"] == "pass"
        if (match := re.search(r"test result: (\d+) passed", check["message"]))
    )
    checks = list(BASE)
    if task != "ambiguity":
        checks += REPEAT
    if task == "feature":
        checks += EXPRESS
    actual = [output(root, "--", *rows) for rows, _ in checks]
    failed = [i for i, (_, want) in enumerate(checks) if actual[i] != want + "\n"]
    size = len(checks)
    if task == "ambiguity":
        results = [output(root, "--", *rows) for rows in DUP]
        misses = min(
            (
                [
                    size + i
                    for i, rows in enumerate(DUP)
                    if results[i] != expected(rows, p) + "\n"
                ]
                for p in policies()
            ),
            key=len,
        )
        failed += misses
        size += len(DUP)
    if task == "feature":
        (root / "src/probe.och").write_text(PROBE)
        if output(root, "src/probe.och") != "false\n470\nx!:470\ntrue\n":
            failed.append(size)
        size += 1
        (root / "src/probe.och").unlink()
    return {
        "passed": not failed and tests.returncode == 0 and bool(count),
        "checks": size,
        "failed": failed,
        "verified": verified,
        "project_tests": project_tests,
        "tests": int(count[1]) if count else 0,
    }


def replay(task, edits):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "work"
        prepare(root, task)
        for name, text in edits.items():
            if name not in {p.name for p in (root / "src").glob("*.och")}:
                raise ValueError(name)
            path = root / "src" / name
            if name == "main.och" and not text.startswith(path.read_text()):
                raise ValueError("entry changed")
            path.write_text(text)
        return grade(root, task)


def capture(root, task):
    with tempfile.TemporaryDirectory() as tmp:
        starter = Path(tmp) / "start"
        prepare(starter, task)
        files = {p.name: p.read_text() for p in (root / "src").glob("*.och")}
        assert set(files) == {p.name for p in (starter / "src").glob("*.och")}
        edits = {
            n: v for n, v in files.items() if v != (starter / "src" / n).read_text()
        }
        return edits, replay(task, edits)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--prepare", choices=TASKS)
    parser.add_argument("--kit", action="store_true")
    parser.add_argument("workspace", type=Path, nargs="?")
    args = parser.parse_args()
    if args.prepare:
        if not args.workspace:
            parser.error("--prepare requires a new workspace path")
        prepare(args.workspace, args.prepare, args.kit)
    else:
        rows = [
            json.loads(line)
            for line in (HERE / "results.jsonl").read_text().splitlines()
        ]
        assert len(rows) == 12 and {
            (r["round"], r["task"], r["kit"]) for r in rows
        } == {(i, t, k) for i in (1, 2) for t in TASKS for k in (True, False)}
        for r in rows:
            if replay(r["task"], r["edits"]) != r["grade"]:
                raise SystemExit(r["id"])
            print(r["id"], r["grade"], flush=True)
