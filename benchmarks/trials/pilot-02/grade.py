"""Pilot 02. Replay only reviewed submissions. Requires the release Ochre CLI."""

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLI = Path(os.environ.get("OCHRE", HERE.parents[2] / "target/release/ochre")).resolve()
PROBES = {
    "shipping": """let a = args()
say(quote(a[0], int(a[1]), int(a[2]), a[3]))""",
    "jobs": "say(batch(args()))",
    "ledger": "say(settle(100, 200, args()))",
    "csv": "say(summarize(args()[0]))",
    "api": """let a = args()
var req = #{"path": a[0], "method": a[1], "body": a[2]}
say(json_stringify(handle(req)))""",
}


def shipping():
    for zone, weight, sub, coupon in [
        ("local", 1, 0, ""),
        ("remote", 500, 20, ""),
        ("local", 501, 4999, ""),
        ("local", 502, 5000, "SAVE10"),
        ("remote", 1001, 9000, "SAVE10"),
        ("remote", 20000, 1000000, "SHIP"),
        ("local", 2000, 2000, "SHIP"),
        ("remote", 501, 1999, "SHIP"),
        ("LOC", 0, -1, "X"),
        ("local", 0, -1, "X"),
        ("remote", 20001, 100, ""),
        ("local", 300, -1, "X"),
        ("local", 5, 1000001, ""),
        ("local", 5, 10000, "ship"),
        ("remote", 1500, 7999, "SAVE10"),
    ]:
        if zone not in ("local", "remote"):
            result = "zone"
        elif not 1 <= weight <= 20000:
            result = "weight"
        elif not 0 <= sub <= 1000000:
            result = "subtotal"
        elif coupon not in ("", "SHIP", "SAVE10") or (coupon == "SHIP" and sub < 2000):
            result = "coupon"
        else:
            ship = (250 if zone == "local" else 650) + (weight - 1) // 500 * 75
            if coupon == "SHIP" or (zone == "local" and sub >= 5000):
                ship = 0
            discount = min(sub // 10, 800) if coupon == "SAVE10" else 0
            tax = ((sub - discount) * 3 + 20) // 40
            result = f"{discount}:{ship}:{tax}:{sub - discount + ship + tax}"
        yield [zone, str(weight), str(sub), coupon], result


def cases(task):
    if task == "shipping":
        yield from shipping()
    if task == "jobs":
        for items in [
            [],
            ["x"],
            [" 5 "],
            ["1", "-4"],
            ["3", "2", "1"],
            ["12", "bad", "-7", "3", "1", "4", "x", "6", "7"],
            ["", "0", "2.4", "3", "3"],
        ]:
            yield (
                items,
                ",".join(
                    str(int(x) ** 2) if x.strip().lstrip("-").isdigit() else "invalid"
                    for x in items
                ),
            )
    if task == "csv":
        for raw, result in [
            ("", ""),
            ("  \n\r\n", ""),
            (" A ,2\r\nB,-2\r\nA,4", "A=6\nB=-2"),
            ('"a,b",3\n"a,b",1', "a,b=4"),
            (' "a""b" ,+3', 'a"b=3'),
            ('" x ",1\nx,4', " x =1\nx=4"),
            ('"李",2\n李,-2', "李=0"),
            ('\nA,1\n\n"open,3', "error:4"),
            ("a,2,3", "error:1"),
            ('a,"2"', "error:1"),
            ('un"quoted,3', "error:1"),
            ('"x"bad,3', "error:1"),
            ('"",1', "error:1"),
            ("A,1\n,5", "error:2"),
            ("X,9\nB,1.2\nF,", "error:2"),
        ]:
            yield [raw], result
    if task == "ledger":
        for items in [
            [],
            ["L:99"],
            ["L:98"],
            ["R:196"],
            ["R:197"],
            ["L:50", "R:51"],
            ["L:0", "R:-1", "X:10", "L:2:3", "", " ", "oops", "R:"],
            [" L : 5 ", "R: 12", "L:105", "R:1"],
            ["L:80", "L:30", "R:2", "L:20"],
        ]:
            bal = [100, 200]
            bad = 0
            for item in items:
                if not item.strip():
                    continue
                fields = [s.strip() for s in item.split(":")]
                if (
                    len(fields) != 2
                    or fields[0] not in ("L", "R")
                    or not fields[1].isdigit()
                ):
                    bad += 1
                    continue
                i = int(fields[0] == "R")
                n = int(fields[1])
                charge = n + (n + 49) // 50
                if not n or bal[i] < charge:
                    bad += 1
                else:
                    bal[i] -= charge
                    bal[1 - i] += n
            yield items, f"{bal[0]}:{bal[1]}:{bad}"
    if task == "api":
        for path, method, status, body in [
            ("/health", "GET", 200, {"status": "ok"}),
            ("/health", "POST", 405, {"error": "method"}),
            ("/orders", "get", 405, {"error": "method"}),
            ("/no", "GET", 404, {"error": "not found"}),
        ]:
            yield [path, method, "{"], (str(status), body)
        for obj in [
            {"sku": "  pen ", "qty": 1, "cents": 0, "extra": 1},
            {"sku": 'AB"CD', "qty": 50, "cents": 100000},
        ]:
            yield (
                ["/orders", "POST", json.dumps(obj)],
                (
                    "201",
                    {"sku": obj["sku"].strip(), "total": obj["qty"] * obj["cents"]},
                ),
            )
        for raw in ["{", "[]", "null", "{}"] + [
            json.dumps(dict({"sku": "x", "qty": 2, "cents": 10}, **patch))
            for patch in [
                {"qty": True},
                {"qty": 51},
                {"qty": 0},
                {"sku": " "},
                {"sku": 3},
                {"cents": -1},
                {"cents": 100001},
                {"cents": "12"},
            ]
        ]:
            yield ["/orders", "POST", raw], ("400", {"error": "invalid order"})


def run(root, *args):
    return subprocess.run(
        [CLI, *args],
        check=False,
        cwd=root,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        encoding="utf8",
        timeout=10,
    )


def trace_workers(root):
    original = (HERE / "tasks/jobs/worker.och").read_bytes()
    if (root / "worker.och").read_bytes() != original:
        return False
    (root / "worker.och").write_bytes((HERE / "trace.och").read_bytes())
    run_result = run(root, "run", "probe.och", "1", "bad", "2", "3", "4", "5", "6", "7")
    if run_result.stdout != "101,invalid,102,103,104,105,106,107\n":
        return False
    events = (root / "events").read_text().splitlines()
    for group in ("123", "456", "7"):
        for kind in ("s", "f"):
            if sorted(events[: len(group)]) != [kind + n for n in group]:
                return False
            events = events[len(group) :]
    return not events


def quality(task, source):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name, text in source.items():
            (root / name).write_text(text, encoding="utf8")
        formatted = all(
            run(root, "fmt", "--check", name).returncode == 0 for name in source
        )
        test = run(root, "test", ".")
        status = (
            "pass"
            if not test.returncode
            else ("absent" if "no tests found" in test.stderr else "fail")
        )
        result = {"formatted": formatted, "tests": status}
        if task == "jobs":
            (root / "probe.och").write_text(
                'import "./main.och"\n' + PROBES[task] + "\n"
            )
            result["worker_trace"] = trace_workers(root)
    return result


def grade(task, source):
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name, text in source.items():
            assert Path(name).name == name and name.endswith(".och")
            (root / name).write_text(text, encoding="utf8")
        (root / "probe.och").write_text('import "./main.och"\n' + PROBES[task] + "\n")
        check = run(root, "check", "probe.och", "--json")
        if check.returncode:
            return {"pass": False, "error": check.stdout[:500]}
        for args, expected in cases(task):
            try:
                p = run(root, "run", "probe.och", *args)
                ok = (
                    p.returncode == 0 and p.stdout == expected + "\n"
                    if task != "api"
                    else False
                )
                if task == "api" and p.returncode == 0:
                    response = json.loads(p.stdout)
                    body = json.loads(response["body"])
                    ok = (
                        response["status"] == expected[0]
                        and response["content_type"] == "application/json"
                        and body == expected[1]
                        and ("total" not in body or type(body["total"]) is int)
                    )
                results.append(ok)
            except (KeyError, ValueError, TypeError, subprocess.TimeoutExpired):
                results.append(False)
    return {
        "pass": all(results),
        "checks": len(results),
        "failed": [i + 1 for i, v in enumerate(results) if not v],
    }


if __name__ == "__main__":
    seen = set()
    for line in (HERE / "results.jsonl").read_text(encoding="utf8").splitlines():
        row = json.loads(line)
        key = (row["round"], row["task"], row["kit"])
        if key in seen:
            sys.exit("Duplicate condition")
        seen.add(key)
        actual = grade(row["task"], row["source"])
        observed = quality(row["task"], row["source"])
        print(row["id"], row["task"], actual)
        if actual != row["grade"] or observed != row["quality"]:
            sys.exit("Replay mismatch")
    if seen != {(i, t, k) for i in (1, 2) for t in PROBES for k in (True, False)}:
        sys.exit("Missing conditions")
