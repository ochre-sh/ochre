"""Replay the four maintenance reports against the Pilot 03 app snapshots."""

import json
import re
import sys
import tempfile
from copy import deepcopy
from pathlib import Path
from subprocess import TimeoutExpired

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "pilot-03"))
import grade as prior
from audit import audit

APPS = {
    "identity": "ochre-stash",
    "labels": "ochre-stash",
    "restore": "ochrebin",
    "redirect": "ochrebin",
}


def identity():
    for rev in (False, True):
        for cmd in ("show", "pin", "unpin", "rm"):
            yield f"{cmd}-{'last' if not rev else 'first'}", (cmd, " Shared ", rev, 1)
    for cmd in ("show", "pin", "unpin", "rm"):
        yield cmd + "-fallback", (cmd, " ID-B ", False, 1)
        yield cmd + "-unknown", (cmd, "unknown", False, None)


def check_identity(root, data):
    cmd, target, rev, idx = data
    state = deepcopy(prior.SNIPS)
    items = state["snippets"]
    items[0].update(id="shared", slug_id="first", content="from id")
    items[1].update(id="id-b", slug_id="shared", content="from slug")
    for row in items:
        row["pinned"] = cmd == "unpin"
    obj = items[idx] if idx is not None else None
    if rev:
        items.reverse()
    path = root / prior.FILE
    raw = json.dumps(state, indent=2)
    path.write_text(raw)
    r = prior.probe(root, cmd, target, *(["--raw"] if cmd == "show" else []))
    if obj is None:
        return r["is_error"] and path.read_text() == raw
    if r["exit_code"] or r["is_error"]:
        return False
    if cmd == "show":
        return r["output"] == obj["content"] and path.read_text() == raw
    after = json.loads(path.read_text())
    if cmd == "rm":
        items.remove(obj)
    else:
        obj["pinned"] = cmd == "pin"
        obj["updated_at"] = after["snippets"][items.index(obj)]["updated_at"]
    return after == state


def labels():
    for name, flags, slugs in [
        ("words", ["--tag", "Release Notes"], ["two", "one"]),
        ("variant", ["-t", " RELEASE___Notes!! "], ["two", "one"]),
        ("canonical", ["-t", "release-notes"], ["two", "one"]),
        ("lang", ["--lang", "ochre", "--tag", "Release Notes"], ["one"]),
        ("pin", ["-p", "-t", "Release notes"], ["two"]),
        ("plain", [], ["two", "one", "three", "four"]),
        ("other", ["--tag", "other"], ["three"]),
        ("none", ["--tag", "release"], []),
        ("empty", ["-t", ""], None),
        ("blank", ["--tag", "  "], None),
        ("symbols", ["--tag", "..."], None),
        ("pair", ["--tag", "foo,bar"], None),
        ("trailing", ["-t", "other,"], None),
        ("missing", ["--tag"], None),
    ]:
        yield name, (flags, slugs)


def check_labels(root, data):
    flags, slugs = data
    state = deepcopy(prior.SNIPS)
    state["snippets"][0]["tags"] = ["release-notes"]
    state["snippets"][1].update(tags=["release-notes", "alpha"], language="rust")
    path = root / prior.FILE
    raw = json.dumps(state, indent=2)
    path.write_text(raw)
    r = prior.probe(root, "list", *flags)
    if path.read_text() != raw:
        return False
    if slugs is None:
        return r["is_error"] and r["exit_code"] != 0
    if r["exit_code"]:
        return False
    if not slugs:
        return "No snippets found" in r["output"]
    return [
        line.removeprefix("* ").split()[0]
        for line in r["output"].splitlines()[2:]
        if line and "snippet(s)" not in line
    ] == slugs


def redirect():
    for query in [
        "",
        "format=jsonp",
        "xformat=json",
        "next=format=json",
        "format=json=1",
        "format=JSON",
        "FORMAT=json",
        "q=3&foo=format=json&bar",
        "x=5?format=json",
        "format%3Djson",
    ]:
        yield "html:" + query, (query, False)
    for query in [
        "format=json",
        "a=b&format=json",
        "format=json&x=3",
        "format=html&format=json",
        "q=what?now&format=json",
        "&&format=json&&",
    ]:
        yield "json:" + query, (query, True)


def check_redirect(root, data):
    query, wants_json = data
    db = deepcopy(prior.DB)
    path = root / prior.FILE
    path.write_text(json.dumps(db))
    result = prior.probe(root, "GET", "/go/blue" + ("?" + query if query else ""), "")
    db["links"][1]["hits"] += 1
    if result["status"] != "200" or json.loads(path.read_text()) != db:
        return False
    if wants_json:
        body = json.loads(result["body"])
        return (
            result["content_type"] == "application/json"
            and body["hits"] == 4
            and body["code"] == "blue"
        )
    return (
        result["content_type"].startswith("text/html")
        and "https://example.org/a" in result["body"]
    )


def restore():
    for key, id_key, field in [
        ("links", "code", "url"),
        ("pastes", "slug_id", "content"),
    ]:
        item = {id_key: "abc", field: "https://example.org"}
        for label, value in [
            ("null", None),
            ("object", {}),
            ("string", "oops"),
            ("row-type", [item, False]),
            ("missing-key", [{field: "text"}]),
            ("missing-value", [item, {id_key: "abc"}]),
            ("blank-key", [dict(item, **{id_key: "  "})]),
            ("blank-value", [dict(item, **{field: "  "})]),
            ("wrong-type", [dict(item, **{field: 12})]),
        ]:
            yield key + "-" + label, ({key: value}, False)
        yield key + "-legacy", ({key: [item]}, True)
    yield "empty", ({}, True)
    yield "blank-file", ("", True)
    yield "new", (None, True)
    yield "normal", (prior.DB, True)


def check_restore(root, data):
    db, valid = data
    path = root / prior.FILE
    path.unlink(missing_ok=True)
    raw = db if isinstance(db, str) else json.dumps(db, indent=2)
    if db is not None:
        path.write_text(raw)
    stats = prior.probe(root, "GET", "/stats", "")
    if db and "links" in db:
        post = prior.probe(
            root, "POST", "/pastes", json.dumps({"title": "New", "content": "new"})
        )
    else:
        post = prior.probe(
            root,
            "POST",
            "/links",
            json.dumps({"code": "new", "url": "https://example.org"}),
        )
    if valid:
        if stats["status"] != "200" or post["status"] != "201":
            return False
        after = json.loads(path.read_text())
        for key in ("links", "pastes"):
            if (
                db
                and key in db
                and (
                    len(after[key]) < len(db[key])
                    or not all(
                        row.items() <= saved.items()
                        for row, saved in zip(db[key], after[key])
                    )
                )
            ):
                return False
        return True
    return stats["status"] == post["status"] == "500" and path.read_text() == raw


TESTS = {
    "identity": (identity, check_identity),
    "labels": (labels, check_labels),
    "redirect": (redirect, check_redirect),
    "restore": (restore, check_restore),
}


def grade(task, app, changes):
    if APPS[task] != app:
        raise ValueError(task)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "app"
        prior.prepare(root, app)
        original = (root / "src/main.och").read_text()
        for name, text in changes.items():
            dest = root / "src" / name
            if Path(name).name != name or not dest.is_file():
                raise ValueError(name)
            dest.write_text(text)
        intact = (root / "src/main.och").read_text().startswith(original.rstrip())
        verify = prior.run(root, "verify", "--json")
        stages = json.loads(verify.stdout)["checks"]
        tests = prior.run(root, "test", "src/main.och")
        match = re.search(r"test result: (\d+) passed", tests.stdout + tests.stderr)
        n = int(match[1]) if match else 0
        suite = (
            tests.returncode == 0 and n >= (3 if app == "ochre-stash" else 8) and intact
        )
        (root / "src/probe.och").write_text(
            prior.STASH if app == "ochre-stash" else prior.BIN
        )
        failed = []
        cases, check = TESTS[task]
        for count, (label, data) in enumerate(cases(), 1):
            try:
                ok = check(root, data)
            except (
                ValueError,
                IndexError,
                TypeError,
                KeyError,
                OSError,
                TimeoutExpired,
            ):
                ok = False
            if not ok:
                failed.append(label)
        return {
            "passed": suite and not failed,
            "checks": count,
            "failed": failed,
            "original_suite": suite,
            "verified": verify.returncode == 0,
            "formatted": any(
                x["name"] == "format" and x["status"] == "pass" for x in stages
            ),
            "entry_tests": n,
        }


def replay(row):
    app = row["app"]
    if APPS[row["task"]] != app:
        raise ValueError(app)
    changes = {}
    for name, edits in row["edits"].items():
        if name not in ("main.och", "routes.och", "cli.och", "store.och"):
            raise ValueError(name)
        lines = (prior.HERE / "apps" / app / "src" / name).read_text().splitlines(True)
        for start, end, replacement in reversed(edits):
            lines[start:end] = [replacement]
        changes[name] = "".join(lines)
    return grade(row["task"], app, changes)


if __name__ == "__main__":
    controls = json.loads((HERE / "controls.json").read_text())
    for task, app in APPS.items():
        if grade(task, app, {}) != controls[task]:
            raise SystemExit(f"Starter behavior changed for {task}")
    rows = [
        json.loads(line) for line in (HERE / "results.jsonl").read_text().splitlines()
    ]
    expected = {(i, t, k) for i in (1, 2) for t in APPS for k in (True, False)}
    if (
        len(rows) != len(expected)
        or {(r["round"], r["task"], r["kit"]) for r in rows} != expected
    ):
        raise ValueError("Incomplete or duplicate trial")
    for row in rows:
        actual = replay(row)
        outcome = audit(row)
        print(row["id"], row["task"], actual, outcome, flush=True)
        if actual != row["grade"] or outcome != row["audit"]:
            raise SystemExit("Replay mismatch")
