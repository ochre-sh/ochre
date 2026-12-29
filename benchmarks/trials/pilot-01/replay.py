"""Replay the reviewed submissions against the installed release compiler."""
import json
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import ochrebench as bench


def main():
    cases = json.loads((HERE / "cases.json").read_text(encoding="utf8"))
    seen = set()
    for line in (HERE / "attempts.jsonl").read_text(encoding="utf8").splitlines():
        row = json.loads(line)
        task = row["task"]
        key = (row["trial"], task)
        if key in seen:
            raise SystemExit(f"Duplicate submission {key}")
        seen.add(key)
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name, source in row["source"].items():
                if name not in ("main.och", "pricing.och"):
                    raise SystemExit(f"Unexpected filename {name}")
                (root / name).write_text(source, encoding="utf8")
            public = bench.grade(task, root, 10)
            with patch.object(bench, "cases", cases.__getitem__):
                extra = bench.grade(task, root, 10)
        for result, recorded in [(public, row), (extra, row["extra"])]:
            if not result["passed"] or len(result["checks"]) != len(recorded["checks"]):
                raise SystemExit(f"Grade changed for {key}: {result}")
        print(*key, "passed")
    if seen != {(trial, task) for trial in ("1", "2") for task in bench.TASKS}:
        raise SystemExit("Incomplete trial log")


if __name__ == "__main__":
    main()
