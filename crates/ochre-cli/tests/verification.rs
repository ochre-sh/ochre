#[path = "common/project.rs"]
mod project;
use project::Project;
use serde_json::Value;
use std::{fs, process::Command};

fn step<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap()
}

#[test]
fn targets_share_diagnostics_and_never_execute() {
    let p = Project::new("targets");
    p.write("main.och", "say(clock())\n");
    let report = p.json(
        &[
            "verify",
            "main.och",
            "--target",
            "vm,native",
            "--target",
            "wasm",
        ],
        false,
    );
    assert_eq!(step(&report, "target:vm")["status"], "pass");
    for target in ["wasm", "native"] {
        let check = p.json(&["check", "main.och", "--target", target], false);
        let stage = step(&report, &format!("target:{target}"));
        assert_eq!(stage["status"], "unsupported");
        assert_eq!(stage["diagnostics"], check["diagnostics"]);
        assert_eq!(stage["diagnostics"][0]["location"]["column"], 5);
        assert!(stage["diagnostics"][0]["help"].is_string());
    }
    p.write("main.och", "say(1)\n");
    p.json(&["verify", "main.och", "--target", "vm,native,wasm"], true);
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 1);
    p.write("main.och", "exit(42)\n");
    p.json(&["check", "main.och", "--target", "vm"], true);
}

#[test]
fn browser_respects_globals_imports_and_tasks() {
    let p = Project::new("browser");
    let args = ["check", "main.och", "--target", "wasm"];
    p.write("main.och", "let clock = 1\nsay(clock)\nsay(\"sleep(1)\")\n");
    p.json(&args, true);
    p.write("main.och", "let t = spawn { say(1) }\nsleep(1)\n");
    assert_eq!(
        p.json(&args, false)["diagnostics"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    p.write("helper.och", "fn double(n: Int) => n * 2\n");
    p.write("main.och", "import \"helper.och\"\nsay(double(1))\n");
    assert_eq!(p.json(&args, false)["diagnostics"][0]["code"], "E0302");
}

#[test]
fn verification_is_offline_and_preserves_sources() {
    let p = Project::new("offline");
    p.edition("missing = { path = \"absent.och\" }");
    p.write("main.och", "say( 1 )");
    let report = p.json(&["verify"], false);
    assert_eq!(step(&report, "dependencies")["status"], "fail");
    assert_eq!(step(&report, "format")["status"], "fail");
    assert_eq!(
        fs::read_to_string(p.0.join("main.och")).unwrap(),
        "say( 1 )"
    );
    p.write("main.och", "say(\n");
    let report = p.json(&["verify", "main.och"], false);
    assert_eq!(step(&report, "syntax")["status"], "fail");
    assert_eq!(step(&report, "types")["status"], "skip");
    assert_eq!(step(&report, "target:vm")["status"], "skip");
}

#[test]
fn project_examples_and_captured_test_results() {
    let p = Project::new("verification");
    p.edition("");
    p.write("main.och", "say(1)\n");
    fs::create_dir(p.0.join("tests")).unwrap();
    fs::create_dir(p.0.join("examples")).unwrap();
    p.write("examples/demo.och", "exit(42)\n");
    for ok in [true, false] {
        p.write(
            "tests/test.och",
            &format!("test \"demo\" {{\n    say(1)\n    assert({ok})\n}}\n"),
        );
        let report = p.json(&["verify"], ok);
        assert_eq!(step(&report, "examples")["status"], "pass");
        assert_eq!(
            step(&report, "tests")["status"],
            if ok { "pass" } else { "fail" }
        );
        for s in report["checks"].as_array().unwrap() {
            assert!(s["duration_ms"].is_number());
        }
    }
    assert_eq!(
        step(&p.json(&["verify", "--no-tests"], true), "tests")["status"],
        "skip"
    );
    p.write("examples/demo.och", "say(missing)\n");
    let report = p.json(&["verify"], false);
    assert_eq!(step(&report, "examples")["diagnostics"][0]["code"], "E0202");
}

#[test]
fn fresh_project_verifies_on_every_target() {
    let p = Project::new("fresh");
    let init = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .current_dir(&p.0)
        .args(["init", "demo"])
        .output()
        .unwrap();
    assert!(init.status.success(), "{init:?}");
    let report = p.json(&["verify", "demo", "--target", "vm,native,wasm"], true);
    assert_eq!(step(&report, "format")["status"], "pass");
    assert_eq!(step(&report, "tests")["status"], "skip");
}

#[test]
fn recoverable_parse_errors_expose_independent_types_but_block_execution() {
    let p = Project::new("recover-verify");
    p.edition("");
    p.write("main.och", "import \"bad\"\nfn broken() -> Int { return len(\"abc\" }\nfn other() => missing_name\ntest \"no run\" { assert(false) }\n");
    p.write("bad.och", "export fn bad(s: Str) => s.splt(\"|\")\n");
    let check = p.json(&["check"], false);
    let diagnostics = check["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics[0]["code"], "E0102");
    assert_eq!(diagnostics.len(), 3, "{check}");
    for code in ["E0202", "E0205"] {
        assert!(diagnostics.iter().any(|d| d["code"] == code), "{check}");
    }
    assert_eq!(p.json(&["map"], false)["diagnostics"], check["diagnostics"]);
    let report = p.json(&["verify"], false);
    assert_eq!(step(&report, "syntax")["status"], "fail");
    assert_eq!(step(&report, "types")["status"], "fail");
    assert_eq!(step(&report, "target:vm")["status"], "skip");
    assert_eq!(step(&report, "tests")["status"], "skip");
}
