"""Secondary metric: do retained entry tests catch removal of the entire feature?"""

import json
import re
from pathlib import Path
from tempfile import TemporaryDirectory

from grade import HERE, prepare, run


def audit(row):
    edits = row["edits"].get("main.och")
    if not edits:
        return "absent"
    with TemporaryDirectory() as tmp:
        root = Path(tmp) / "app"
        prepare(root, row["app"])
        entry = root / "src/main.och"
        lines = entry.read_text().splitlines(True)
        for i, j, addition in reversed(edits):
            lines[i:j] = [addition]
        entry.write_text("".join(lines))
        if run(root, "check", "src/main.och").returncode:
            return "does not compile on starter"
        test = run(root, "test", "src/main.och")
        out = test.stdout + test.stderr
        counts = re.search(r"test result: (\d+) passed, (\d+) failed", out)
        if not counts:
            return "inconclusive"
        base = 3 if row["app"] == "ochre-stash" else 8
        if int(counts[1]) + int(counts[2]) <= base:
            return "absent"
        if not row["grade"]["original_suite"]:
            return "submission tests already failing"
        return "detected" if test.returncode and int(counts[2]) else "missed"


if __name__ == "__main__":
    for line in (HERE / "results.jsonl").read_text().splitlines():
        row = json.loads(line)
        print(row["id"], row["task"], audit(row))
