import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import ochrebench as bench


class BenchTests(unittest.TestCase):
    def test_comparison_and_rendering(self):
        old = bench.load_baseline(bench.HERE / "baseline-linux.json")
        current = json.loads(json.dumps(old))
        current["processor"] = "other processor"
        current["profile"]["phases"]["vm"]["median_ms"] *= 0.75
        current["profile"]["phases"]["build"]["median_ms"] *= 1.5
        current["comparison"] = bench.compare(current, old)
        phases = current["comparison"]["phases"]
        self.assertEqual(phases["vm"]["delta_percent"], -25)
        self.assertEqual(phases["build"]["delta_percent"], 50)
        self.assertEqual(phases["check"]["delta_percent"], 0)
        self.assertTrue(current["comparison"]["warnings"])
        text = bench.render(current)
        self.assertIn("40/40", text)
        self.assertIn("5/5", text)
        self.assertIn("-25.0%", text)
        self.assertIn("+50.0%", text)
        self.assertNotIn("samples_ms", text)

    def test_invalid_comparisons(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "old.json"
            old = bench.load_baseline(bench.HERE / "baseline-linux.json")
            old["profile"]["phases"]["vm"]["median_ms"] = 0
            for raw in ("bad", "{}", json.dumps(old)):
                path.write_text(raw)
                with self.assertRaises(ValueError):
                    bench.load_baseline(path)

    def test_controls(self):
        for task in bench.TASKS:
            with self.subTest(task=task):
                failed = bench.grade(task, bench.HERE / "starters" / task, 10)
                self.assertFalse(failed["passed"])
                self.assertNotIn("timeout", [c["status"] for c in failed["checks"]])
                passed = bench.grade(task, bench.HERE / "references" / task, 10)
                self.assertTrue(passed["passed"], passed)

    def test_timeout_and_wrong_stdout(self):
        with tempfile.TemporaryDirectory() as root:
            cmd = [sys.executable, "-c", "import time; time.sleep(2)"]
            self.assertEqual(bench.execute(cmd, root, .05)["status"], "timeout")
            cmd = [sys.executable, "-c", "print(123)"]
            self.assertEqual(bench.execute(cmd, root, 5, "12")["status"], "incorrect")

    def test_refactor_requires_delegation(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            starter = bench.HERE / "starters/refactor/main.och"
            (root / "main.och").write_text('import "./pricing.och"\n' + starter.read_text())
            (root / "pricing.och").write_text("fn cost(units: Int) => units * 12\n")
            result = bench.grade("refactor", root, 10)
            self.assertFalse(result["passed"])
            self.assertEqual(result["checks"][-1]["case"], "replace-rule")

    def test_retry_log(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "work"
            log = Path(temp) / "attempts.jsonl"
            cmd = [sys.executable, str(bench.HERE / "ochrebench.py")]
            subprocess.run([*cmd, "prepare", "typo", root], check=True)
            grade = [*cmd, "grade", "typo", root, "--log", log, "--trial", "1",
                     "--agent", "control", "--tokens", "50"]
            self.assertEqual(subprocess.run(grade, capture_output=True).returncode, 1)
            fixed = bench.HERE / "references/typo/main.och"
            (root / "main.och").write_bytes(fixed.read_bytes())
            subprocess.run(grade, check=True, capture_output=True)
            report = json.loads(subprocess.check_output([*cmd, "summary", log]))
            self.assertEqual(report["first_pass"], 0)
            self.assertEqual(report["final_pass"], 1)
            self.assertEqual(report["tokens_per_success"], 100)
            self.assertIsNone(report["cost_usd_per_success"])


if __name__ == "__main__":
    unittest.main()
