"""Replay Pilot 03 inside Linux Bubblewrap using the current release CLI."""

import json
import os
import re
import shutil
import subprocess
import tempfile
from copy import deepcopy
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
CLI = Path(os.environ.get("OCHRE", ROOT / "target/release/ochre")).resolve()
FILE = "sample.json"
STASH = """from "cli" import run_cli
say(json_stringify(run_cli("sample.json", args())))
"""
BIN = """from "routes" import route_request
let a = args()
say(json_stringify(route_request("sample.json", "https://test", #{"method":a[0],"path":a[1],"body":a[2]})))
"""
SNIPS = {
    "snippets": [
        {
            "id": str(i),
            "slug_id": name,
            "title": name.title(),
            "language": "ochre",
            "tags": tags,
            "content": "old",
            "pinned": i == 1,
            "created_at": 5,
            "updated_at": 12,
        }
        for i, (name, tags) in enumerate(
            [
                ("one", ["js", "hot", "rust"]),
                ("two", ["rust", "js", "hot"]),
                ("three", ["other"]),
                ("four", ["js"]),
            ]
        )
    ]
}
DB = {
    "links": [
        {
            "id": str(i),
            "code": code,
            "title": "Example",
            "url": "https://example.org/a",
            "hits": 3,
            "created_at": 40,
        }
        for i, code in enumerate(["first", "blue", "last"])
    ],
    "pastes": [
        {
            "id": str(i),
            "slug_id": s,
            "title": s,
            "language": lang,
            "content": "notes",
            "views": v,
            "created_at": 20,
        }
        for i, (s, lang, v) in enumerate(
            [("prune", "go", 0), ("p2", "Go", 1), ("p3", "go", 3), ("p4", "go", 1)]
        )
    ],
}


def prepare(root, app):
    shutil.copytree(HERE / "apps" / app, root)
    for dep in ("slug", "hex", "uuid"):
        dest = root / "vendor" / dep
        (dest / "src").mkdir(parents=True)
        pkg = ROOT / "packages" / dep
        shutil.copy(pkg / "src/main.och", dest / "src")
        (dest / "ochre.toml").write_text(
            (pkg / "ochre.toml")
            .read_text()
            .replace(
                'hex = { package = "hex", version = "^1" }', 'hex = { path = "../hex" }'
            )
        )


def run(root, *args):
    return subprocess.run(
        [
            "bwrap",
            "--die-with-parent",
            "--unshare-all",
            "--new-session",
            "--clearenv",
            "--setenv",
            "PATH",
            "/tools:/usr/bin:/bin",
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "LANG",
            "C.UTF-8",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--symlink",
            "usr/bin",
            "/bin",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--ro-bind",
            CLI,
            "/tools/ochre",
            "--bind",
            root,
            "/work",
            "--chdir",
            "/work",
            "/tools/ochre",
            *args,
        ],
        check=False,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=10,
    )


def probe(root, *args):
    out = run(root, "run", "src/probe.och", *args)
    if out.returncode:
        raise ValueError(out.stderr[:160])
    return json.loads(out.stdout)


def scenarios(root, task):
    stash = task in ("edit", "tags")
    path = root / FILE
    initial = SNIPS if stash else DB
    raw = json.dumps(initial, indent=2)

    def reset():
        path.write_text(raw)

    def check_state(expected):
        return (
            path.read_text() == raw
            if expected == initial
            else json.loads(path.read_text()) == expected
        )

    def cli(args, output=None, changes=None):
        reset()
        response = probe(root, *args)
        expected = deepcopy(initial)
        for i, fields in (changes or {}).items():
            expected["snippets"][i].update(fields)
        if output is None:
            ok = (
                response["exit_code"] == 1
                and response["is_error"]
                and response["output"].startswith("error:")
            )
        else:
            ok = (
                response["exit_code"] == 0
                and not response["is_error"]
                and response["output"] == output
            )
        return ok and check_state(expected)

    def http(method, url, body, status, expected=None):
        reset()
        if status == 500:
            path.write_text("{bad")
        r = probe(
            root, method, url, body if isinstance(body, str) else json.dumps(body)
        )
        if r["status"] != str(status):
            return False
        if status == 204:
            return check_state(expected)
        if r["content_type"] != "application/json":
            return False
        payload = json.loads(r["body"])
        if status >= 400:
            return bool(payload["error"]) and (
                path.read_text() == "{bad" if status == 500 else check_state(initial)
            )
        if not check_state(expected):
            return False
        if task == "move":
            code = expected["links"][1]["code"]
            if payload != dict(
                expected["links"][1], short_url="https://test/go/" + code
            ):
                return False
            if code != "blue":
                if probe(root, "GET", "/go/blue", "")["status"] != "404":
                    return False
                hit = probe(root, "GET", "/go/" + code + "?format=json", "")
                if hit["status"] != "200" or json.loads(hit["body"])["hits"] != 4:
                    return False
                expected["links"][1]["hits"] = 4
                return check_state(expected)
            return True
        return True

    if stash:
        yield (
            "help",
            lambda: (
                ("retag" if task == "tags" else "edit") in probe(root, "help")["output"]
            ),
        )
    if task == "tags":
        for i, args in enumerate(
            [
                [],
                ["js"],
                ["js", "JS"],
                ["!!!", "go"],
                ["js", "a,b"],
                ["a,b", "go"],
                ["none", "rust"],
                ["js", "go", "--bad"],
                ["--dry-run", "js", "go"],
                ["js", "--dry-run"],
            ]
        ):
            yield f"invalid-{i}", lambda args=args: cli(["retag", *args])
        yield "dry", lambda: cli(["retag", "JS", "Rust", "--dry-run"], "would update 3")
        yield (
            "collision",
            lambda: cli(
                ["retag", "JS", "Rust"],
                "updated 3",
                {
                    0: {"tags": ["rust", "hot"]},
                    1: {"tags": ["rust", "hot"]},
                    3: {"tags": ["rust"]},
                },
            ),
        )
        yield (
            "normalize",
            lambda: cli(
                ["retag", " HOT ", "New Topic"],
                "updated 2",
                {
                    0: {"tags": ["js", "new-topic", "rust"]},
                    1: {"tags": ["rust", "js", "new-topic"]},
                },
            ),
        )
    if task == "edit":
        for i, args in enumerate(
            [
                [],
                ["one", "--title", "new"],
                ["one", "--if", "12"],
                ["one", "--if", "x", "--code", "b"],
                ["one", "--if", "11", "--title", "new"],
                ["unknown", "--if", "12", "--code", "X"],
                ["one", "--if", "12", "--code", " "],
                ["one", "--if", "12", "--title", " "],
                ["one", "--if", "12", "--code", "x", "--code", "y"],
                ["one", "--if", "12", "--title", "N", "--tags"],
                ["one", "--if", "12", "--oops", "x"],
                ["one", "--if", "12", "--if", "12", "--title", "A"],
            ]
        ):
            yield f"invalid-{i}", lambda args=args: cli(["edit", *args])
        yield (
            "unchanged",
            lambda: cli(
                [
                    "edit",
                    "one",
                    "--title",
                    " One ",
                    "--if",
                    "12",
                    "--tags",
                    "JS,hot,rust,js",
                ],
                "unchanged one 12",
            ),
        )
        yield (
            "clear",
            lambda: cli(
                ["edit", "two", "--if", "12", "--tags", ""],
                "updated two 13",
                {1: {"tags": [], "updated_at": 13}},
            ),
        )
        yield (
            "all",
            lambda: cli(
                [
                    "edit",
                    "two",
                    "--tags",
                    "One A,ONE A,X",
                    "--title",
                    " New ",
                    "--if",
                    "12",
                    "--code",
                    "  x\n",
                ],
                "updated two 13",
                {
                    1: {
                        "title": "New",
                        "content": "  x\n",
                        "tags": ["one-a", "x"],
                        "updated_at": 13,
                    }
                },
            ),
        )
    if task == "move":
        url = "/links/blue/move"
        base = {"to": "Next", "hits": 3}
        yield "method", lambda: http("GET", url, "", 405)
        for i, data in enumerate(
            [
                "{",
                [],
                {},
                {"to": "x"},
                {"hits": 3},
                {"to": "!!!", "hits": 3},
                {"to": "x", "hits": "3"},
                {"to": "x", "hits": True},
                {"to": 1, "hits": 3},
                {"to": "x", "hits": -1},
            ]
        ):
            yield f"invalid-{i}", lambda data=data: http("POST", url, data, 400)
        yield "missing", lambda: http("POST", "/links/no/move", base, 404)
        yield "stale", lambda: http("POST", url, dict(base, hits=1), 409)
        yield "collision", lambda: http("POST", url, dict(base, to="FIRST"), 409)
        yield "corrupt", lambda: http("POST", url, base, 500)
        for name, code in [
            (" BLUE ", "blue"),
            ("Next Page", "next-page"),
            ("Prune", "prune"),
        ]:
            expected = deepcopy(DB)
            expected["links"][1]["code"] = code
            yield (
                code,
                lambda name=name, expected=expected: http(
                    "POST", url, dict(base, to=name, extra=42), 200, expected
                ),
            )
    if task == "prune":
        url = "/pastes/prune"
        base = {"max_views": 1, "language": "go"}
        for i, data in enumerate(
            [
                "{",
                [],
                {},
                {"language": "go"},
                {"max_views": 1},
                dict(base, language=" "),
                dict(base, language=42),
                dict(base, max_views=-1),
                dict(base, max_views=True),
                dict(base, max_views="2"),
                dict(base, dry_run=None),
                dict(base, dry_run=0),
            ]
        ):
            yield f"invalid-{i}", lambda data=data: http("POST", url, data, 400)
        yield "corrupt", lambda: http("POST", url, base, 500)

        def select(data):
            reset()
            r = probe(root, "POST", url, json.dumps(data))
            expected = deepcopy(initial)
            dry = data.get("dry_run", False)
            lang = data["language"].strip()
            slugs = [
                p["slug_id"]
                for p in DB["pastes"]
                if p["views"] <= data["max_views"] and lang in ("*", p["language"])
            ]
            if not dry:
                expected["pastes"] = [
                    p for p in DB["pastes"] if p["slug_id"] not in slugs
                ]
            body = json.loads(r["body"])
            return (
                r["status"] == "200"
                and r["content_type"] == "application/json"
                and body == {"slugs": slugs, "count": len(slugs), "dry_run": dry}
                and body["dry_run"] is dry
                and type(body["count"]) == int
                and check_state(expected)
            )

        for i, data in enumerate(
            [
                base,
                dict(base, dry_run=True),
                dict(base, language=" * ", dry_run=False),
                dict(base, language="Rust"),
                dict(base, language=" go ", max_views=0, extra="x"),
            ]
        ):
            yield f"select-{i}", lambda data=data: select(data)
        expected = deepcopy(DB)
        expected["pastes"].pop(0)
        yield "delete", lambda: http("DELETE", url, "", 204, expected)

        def get():
            reset()
            r = probe(root, "GET", url, "")
            return r["status"] == "200" and json.loads(r["body"])["slug_id"] == "prune"

        yield "get", get


def grade(task, app, changes):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "app"
        prepare(root, app)
        original = (root / "src/main.och").read_text()
        for name, text in changes.items():
            dest = root / "src" / name
            if Path(name).name != name or not dest.is_file():
                raise ValueError(name)
            dest.write_text(text)
        intact = (root / "src/main.och").read_text().startswith(original.rstrip())
        verify = run(root, "verify", "--json")
        stages = json.loads(verify.stdout)["checks"]
        tests = run(root, "test", "src/main.och")
        match = re.search(r"test result: (\d+) passed", tests.stdout + tests.stderr)
        n = int(match[1]) if match else 0
        suite = (
            tests.returncode == 0 and n >= (3 if app == "ochre-stash" else 8) and intact
        )
        layer = "cli.och" if app == "ochre-stash" else "routes.och"
        split = layer in changes and "store.och" in changes
        (root / "src/probe.och").write_text(STASH if app == "ochre-stash" else BIN)
        failed = []
        for count, (label, fn) in enumerate(scenarios(root, task), 1):
            try:
                ok = fn()
            except (
                ValueError,
                TypeError,
                KeyError,
                OSError,
                subprocess.TimeoutExpired,
            ):
                ok = False
            if not ok:
                failed.append(label)
        return {
            "passed": suite and split and not failed,
            "checks": count,
            "failed": failed,
            "original_suite": suite,
            "modules_changed": split,
            "verified": verify.returncode == 0,
            "formatted": any(
                x["name"] == "format" and x["status"] == "pass" for x in stages
            ),
            "entry_tests": n,
        }


def replay(row):
    app = row["app"]
    if app not in ("ochrebin", "ochre-stash"):
        raise ValueError(app)
    changes = {}
    for name, edits in row["edits"].items():
        if name not in ("main.och", "routes.och", "cli.och", "store.och"):
            raise ValueError(name)
        lines = (HERE / "apps" / app / "src" / name).read_text().splitlines(True)
        for start, end, replacement in reversed(edits):
            lines[start:end] = [replacement]
        changes[name] = "".join(lines)
    return grade(row["task"], app, changes)


if __name__ == "__main__":
    rows = [
        json.loads(line) for line in (HERE / "results.jsonl").read_text().splitlines()
    ]
    expected = {
        (i, t, k)
        for i in (1, 2)
        for t in ("tags", "move", "prune", "edit")
        for k in (True, False)
    }
    if (
        len(rows) != len(expected)
        or {(r["round"], r["task"], r["kit"]) for r in rows} != expected
    ):
        raise ValueError("Incomplete or duplicate trial")
    for row in rows:
        actual = replay(row)
        print(row["id"], row["task"], actual, flush=True)
        if actual != row["grade"]:
            raise SystemExit("Replay mismatch")
