"""OchreBench v1. Only execute trusted submissions, or use an isolated runner."""
import argparse
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

if "__file__" in globals():
    HERE = Path(__file__).resolve().parent
else:
    # ochre bench invokes this module via isolated Python -c.
    _bundle = tempfile.TemporaryDirectory()
    HERE = Path(_bundle.name)
    for name, contents in json.load(sys.stdin):
        dest = HERE / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(contents, encoding="utf8")
CLI = os.environ.get("OCHRE", str(HERE.parent / "target/release/ochre"))
CLI = str(Path(shutil.which(CLI) or CLI).resolve())
TASKS = ("calculator", "json-import", "typo", "refactor", "invoice")
SCHEMA = 1


def processor():
    if sys.platform == "linux" and Path("/proc/cpuinfo").exists():
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    return platform.processor()


def cases(task):
    # Each row is (arguments, optional library probe, expected stdout without final LF).
    if task == "calculator":
        for args, result in [
            (["add", "-3", "8"], "5"), (["sub", "2", "11"], "-9"),
            (["mul", "-7", "-6"], "42"), (["mul", "0", "5"], "0"),
            (["div", "1", "2"], "invalid"), (["sub", "5", "x"], "invalid"),
            (["add", "2.5", "3"], "invalid"), ([], "invalid"),
            (["add", "1", "2", "3"], "invalid"),
        ]:
            yield args, None, result
    elif task == "json-import":
        yield [], None, "invalid"
        yield ['{"name":"x","count":1}', "extra"], None, "invalid"
        for raw, result in [
            ('{"name":"Ada","count":3}', "Ada:3"),
            ('{"extra":true, "count":-2,"name":"Zoë"}', "Zoë:-2"),
            ('{"name":"","count":0}', ":0"),
            ('{"name":"Ada","count":"3"}', "invalid"),
            ('{"name":false,"count":2}', "invalid"),
            ('{"name":"Ada"}', "invalid"), ('{"count":1}', "invalid"),
            ("{", "invalid"), ("[]", "invalid"), ("42", "invalid"),
        ]:
            yield [raw], None, result
    elif task == "typo":
        for name in ("Amara", "李", ""):
            yield [], f'say(greet(User {{ display_name: "{name}" }}))', f"Hello, {name}!"
    elif task == "refactor":
        for n in (0, 1, 73):
            yield [], f"say(cost({n}))\nsay(pickup({n}))\nsay(delivery({n}))", (
                f"{12*n}\n{12*n}\n{12*n+5}")
    elif task == "invoice":
        for p, q, d in [(0, 4, 5), (10, 1, 0), (9, 1, 0), (199, 3, 15),
                        (123, 5, 100), (101, 2, 25), (505, 0, 0)]:
            total = p * q
            net = total - total * d // 100
            yield [], f"say(subtotal({p}, {q}))\nsay(invoice({p}, {q}, {d}))", (
                f"{total}\n{net + (net + 10) // 20}")


def execute(cmd, cwd, timeout, expected=None):
    start = time.perf_counter_ns()
    try:
        run = subprocess.run(cmd, cwd=cwd, capture_output=True, stdin=subprocess.DEVNULL,
                             timeout=timeout, encoding="utf8", errors="replace")
    except subprocess.TimeoutExpired:
        result = {"status": "timeout"}
    except OSError as e:
        result = {"status": "error", "message": str(e)}
    else:
        if run.returncode:
            message = re.sub(r"\x1b\[[0-9;]*m", "", run.stderr or run.stdout)
            result = {"status": "error", "exit": run.returncode,
                      "message": message.splitlines()[0][:500] if message else ""}
            if "--json" in cmd:
                try:
                    result["diagnostics"] = json.loads(run.stdout)["diagnostics"]
                except (ValueError, KeyError, TypeError):
                    pass
                else:
                    del result["message"]
        elif expected is not None and run.stdout != expected + "\n":
            result = {"status": "incorrect", "expected": expected + "\n",
                      "actual": run.stdout[:500]}
        else:
            result = {"status": "pass"}
    result["ms"] = round((time.perf_counter_ns() - start) / 1e6, 3)
    return result


def grade(task, source, timeout):
    checks = []
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        for file in source.glob("*.och"):
            if file.is_file() and not file.is_symlink():
                shutil.copyfile(file, root / file.name)
        check = execute([CLI, "check", "--target", "vm", "--json", "main.och"], root, timeout)
        checks.append({"case": "compile", **check})
        if check["status"] == "pass":
            for i, (args, probe, expected) in enumerate(cases(task), 1):
                entry = "main.och"
                if probe:
                    entry = "__bench.och"
                    (root / entry).write_text('import "./main.och"\n' + probe + "\n", encoding="utf8")
                result = execute([CLI, "run", entry, *args], root, timeout, expected)
                checks.append({"case": i, **result})
                if result["status"] == "timeout":
                    break
            # Substitute the rule to distinguish delegation from duplicated arithmetic.
            if task == "refactor" and all(c["status"] == "pass" for c in checks):
                (root / "pricing.och").write_text("fn cost(units: Int) => units + 40\n")
                result = execute([CLI, "run", "__bench.och"], root, timeout, "113\n113\n118")
                checks.append({"case": "replace-rule", **result})
    return {"task": task, "passed": all(c["status"] == "pass" for c in checks),
            "checks": checks}


def profile(rounds, timeout):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        binary = root / "fib"
        shutil.copyfile(HERE / "fib.och", root / "fib.och")
        commands = {
            "startup": ([CLI, "--version"], None),
            "check": ([CLI, "check", "fib.och"], None),
            "vm": ([CLI, "run", "fib.och"], "46368"),
            "build": ([CLI, "build", "fib.och", "-o", str(binary)], None),
            "native": ([str(binary)], "46368"),
        }
        samples = {key: [] for key in commands}
        for i in range(rounds + 1):
            order = list(commands)
            if i % 2:
                order.reverse()
            for key in order:
                cmd, expected = commands[key]
                run = execute(cmd, root, timeout, expected)
                if run["status"] != "pass":
                    return {"passed": False, "phase": key, "round": i, "failure": run,
                            "samples_ms": samples}
                samples[key].append(run["ms"])
        # A separate untimed run avoids charging the memory profiler to wall time.
        peak = {}
        if sys.platform == "linux" and Path("/usr/bin/time").is_file():
            for key, (cmd, expected) in commands.items():
                memory = root / "rss"
                run = execute(["/usr/bin/time", "-f", "%M", "-o", str(memory), *cmd],
                              root, timeout, expected)
                if run["status"] == "pass" and memory.read_text().strip().isdigit():
                    peak[key] = int(memory.read_text())
        return {"passed": True, "binary_bytes": binary.stat().st_size,
                "peak_rss_kib": peak,
                "phases": {key: {"first_ms": values[0], "samples_ms": values[1:],
                                 "median_ms": statistics.median(values[1:]),
                                 "min_ms": min(values[1:]), "max_ms": max(values[1:])}
                           for key, values in samples.items()}}


def summary(rows):
    groups = {}
    for row in rows:
        key = (row["agent"], row["trial"], row["task"])
        groups.setdefault(key, []).append(row)
    if not groups:
        raise ValueError("no attempts")
    if len({row["agent"] for row in rows}) != 1 or len({
            json.dumps(row["compiler"], sort_keys=True) for row in rows}) != 1:
        raise ValueError("use a separate log per agent configuration and compiler")
    wins = sum(group[-1]["passed"] for group in groups.values())
    report = {"agent": rows[0]["agent"], "compiler": rows[0]["compiler"],
              "trials": len(groups), "attempts": len(rows),
              "first_pass": sum(g[0]["passed"] for g in groups.values()),
              "final_pass": wins, "retries": len(rows) - len(groups)}
    for metric in ("tokens", "cost_usd", "seconds", "tool_calls"):
        values = [row[metric] for row in rows]
        report[metric + "_per_success"] = (
            sum(values) / wins if wins and None not in values else None)
    return report


PHASES = {"startup": "CLI startup", "check": "Type checking", "vm": "VM from source",
          "build": "Native build", "native": "Native executable"}
LABELS = {"calculator": "CLI calculator", "json-import": "JSON importer",
          "typo": "Typo repair", "refactor": "Multi-file refactor", "invoice": "Invoice feature"}


def load_baseline(path):
    try:
        old = json.loads(path.read_text(encoding="utf8"))
        if (old["schema_version"] != SCHEMA or old["passed"] is not True
                or old["profile"]["passed"] is not True):
            raise ValueError("expected a successful schema 1 baseline")
        for key in PHASES:
            value = old["profile"]["phases"][key]["median_ms"]
            if type(value) not in (float, int) or not math.isfinite(value) or value <= 0:
                raise ValueError(f"invalid {key} median")
        if not isinstance(old["compiler"]["revision"], str):
            raise ValueError("missing compiler revision")
        return old
    except (KeyError, TypeError, ValueError, OSError, OverflowError) as e:
        raise ValueError(f"cannot compare {path}: {e}. Save a baseline with --json.") from e


def compare(report, old):
    warnings = []
    for key in ("platform", "processor"):
        if old.get(key) != report[key]:
            warnings.append(f"{key} differs from baseline")
    if old["compiler"].get("target") != report["compiler"]["target"]:
        warnings.append("compiler target differs from baseline")
    changes = {}
    for key, phase in report["profile"].get("phases", {}).items():
        before = old["profile"]["phases"][key]["median_ms"]
        diff = phase["median_ms"] - before
        changes[key] = {"baseline_ms": before, "delta_ms": round(diff, 6),
                        "delta_percent": round(diff / before * 100, 3)}
    return {"compiler": old["compiler"], "warnings": warnings, "phases": changes}


def render(report):
    compiler = report["compiler"]
    lines = [f"OchreBench v{SCHEMA}  ·  Ochre {compiler['version']}  ·  {compiler['revision'][:8]}",
             "", "Reference solutions"]
    passed = total = 0
    for row in report["references"]:
        checks = row["checks"]
        count = sum(c["status"] == "pass" for c in checks)
        passed += count
        total += len(checks)
        mark = "✓" if row["passed"] else "✗"
        lines.append(f"  {mark} {LABELS[row['task']]:<21} {count:>3}/{len(checks)}")
        if not row["passed"]:
            failure = next(c for c in checks if c["status"] != "pass")
            lines.append(f"    Case {failure['case']} · {failure['status']} {failure.get('message', '')}")
    rejected = 0
    for row in report["starters"]:
        if row["passed"]:
            lines.append(f"  ✗ {row['task']} starter unexpectedly passed")
        elif any(c["status"] == "timeout" for c in row["checks"]):
            lines.append(f"  ✗ {row['task']} starter timed out")
        else:
            rejected += 1
    lines.append(f"\n  {passed}/{total} checks passed · {rejected}/{len(report['starters'])} starters rejected")
    profile_data = report["profile"]
    if profile_data["passed"]:
        phases = profile_data["phases"]
        rounds = len(phases["vm"]["samples_ms"])
        lines.append(f"\nPerformance · median of {rounds} {'runs' if rounds != 1 else 'run'}")
        comparison = report.get("comparison")
        if comparison:
            lines.append(f"  Baseline revision {comparison['compiler']['revision'][:8]} · lower is faster")
            for warning in comparison["warnings"]:
                lines.append(f"  Warning: {warning}")
            lines.append(f"  {'Phase':<20} {'Current':>11} {'Baseline':>11} {'Change':>9}")
        for key, label in PHASES.items():
            line = f"  {label:<20} {phases[key]['median_ms']:8.2f} ms"
            if comparison:
                change = comparison["phases"][key]
                line += f" {change['baseline_ms']:8.2f} ms {change['delta_percent']:+8.1f}%"
            lines.append(line)
    else:
        failure = profile_data["failure"]
        lines.append(f"\n✗ {profile_data['phase']} · {failure['status']} {failure.get('message', '')}")
    lines.append("\n✓ Benchmark complete" if report["passed"] else "\n✗ Benchmark failed · see --json for details")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    prepare = sub.add_parser("prepare", help="copy a starter into a new directory")
    run = sub.add_parser("grade", help="execute a trusted submission and log the attempt")
    for p in (prepare, run):
        p.add_argument("task", choices=TASKS)
        p.add_argument("directory", type=Path)
    run.add_argument("--agent", required=True, help="model and configuration label")
    run.add_argument("--trial", required=True, help="reuse this ID for retries")
    run.add_argument("--log", required=True, type=Path)
    for key in ("tokens", "tool_calls", "seconds", "cost_usd"):
        run.add_argument("--" + key.replace("_", "-"), type=int if key in ("tokens", "tool_calls") else float)
    sub.add_parser("summary").add_argument("log", type=Path)
    baseline = sub.add_parser("baseline", help="validate starters and solutions, then profile")
    baseline.add_argument("--json", action="store_true", help="emit the complete JSON report")
    baseline.add_argument("--compare", type=Path, help="compare with a saved JSON baseline")
    baseline.add_argument("--rounds", default=7, type=int)
    for p in (run, baseline):
        p.add_argument("--timeout", default=10, type=float, help="seconds per subprocess")
    args = parser.parse_args()
    if args.command == "prepare":
        shutil.copytree(HERE / "starters" / args.task, args.directory)
        return 0
    if args.command == "summary":
        rows = [json.loads(line) for line in args.log.read_text().splitlines()]
        print(json.dumps(summary(rows), indent=2))
        return 0
    for k, v in vars(args).items():
        if isinstance(v, (int, float)) and (not math.isfinite(v) or v < 0 or
                                           (k in ("timeout", "rounds") and not v)):
            parser.error(f"invalid {k}")
    try:
        old = load_baseline(args.compare) if args.command == "baseline" and args.compare else None
        info = json.loads(subprocess.check_output([CLI, "build-info"], timeout=args.timeout))
    except (ValueError, OSError, subprocess.SubprocessError) as e:
        if args.command == "baseline" and args.json:
            print(json.dumps({"schema_version": SCHEMA, "passed": False, "error": str(e)}))
            return 1
        parser.error(str(e))
    report = {"schema_version": SCHEMA, "compiler": info}
    if args.command == "grade":
        if not args.directory.is_dir():
            parser.error("submission directory does not exist")
        report.update(grade(args.task, args.directory, args.timeout))
        for name in ("agent", "trial", "tokens", "tool_calls", "cost_usd", "seconds"):
            report[name] = getattr(args, name)
        with args.log.open("a", encoding="utf8") as log:
            print(json.dumps(report), file=log)
    else:
        report["platform"] = platform.platform()
        report["processor"] = processor()
        for suite in ("starters", "references"):
            report[suite] = [grade(task, HERE / suite / task, args.timeout) for task in TASKS]
        report["profile"] = profile(args.rounds, args.timeout)
        report["passed"] = (all(r["passed"] for r in report["references"]) and
                            all(not r["passed"] and
                                all(c["status"] != "timeout" for c in r["checks"])
                                for r in report["starters"]) and
                            report["profile"]["passed"])
        if old:
            report["comparison"] = compare(report, old)
    if args.command == "baseline" and not args.json:
        print(render(report))
    else:
        print(json.dumps(report, indent=2))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
