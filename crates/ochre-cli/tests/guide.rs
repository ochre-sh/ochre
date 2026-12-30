use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ochre"))
}

fn guide(args: &[&str]) -> Value {
    let output = cli()
        .arg("guide")
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["compiler_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["ok"], true);
    v
}

#[test]
fn index_and_search_are_discoverable() {
    let out = cli().arg("guide").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("ochre run main.och"));
    for name in [
        "basics",
        "types",
        "errors",
        "collections",
        "json",
        "concurrency",
        "packages",
        "targets",
        "testing",
        "std",
    ] {
        assert!(text.contains(name));
    }
    assert_eq!(guide(&[]), guide(&["list"]));
    let search = guide(&["--search", "JsOn"]);
    assert!(search["topics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "json"));
    assert_eq!(
        search["functions"],
        guide(&["--search", "json"])["functions"]
    );
    assert_eq!(search["functions"][0]["name"], "json_parse");
}

#[test]
fn signatures_are_sorted_and_exact_lookup_is_compact() {
    let std = guide(&["std"]);
    let entries = std["functions"].as_array().unwrap();
    assert!(entries
        .windows(2)
        .all(|pair| pair[0]["name"].as_str() < pair[1]["name"].as_str()));
    assert_eq!(entries.len(), ochre_vm::stdlib::BUILTIN_NAMES.len());
    for &name in ochre_vm::stdlib::BUILTIN_NAMES {
        assert!(entries
            .iter()
            .any(|f| f["name"] == name && f["note"].is_string()));
    }
    let result = guide(&["json_parse"]);
    assert_eq!(result["functions"].as_array().unwrap().len(), 1);
    assert_eq!(result["functions"][0]["parameters"], json!(["Str"]));
    assert_eq!(result["functions"][0]["returns"], "<dynamic>!Str");
    assert_eq!(result["topics"], json!([]));
}

#[test]
fn unknown_entries_fail_in_the_requested_format() {
    for args in [vec!["unknown_topic"], vec!["--search", "unknown_topic"]] {
        let output = cli()
            .arg("guide")
            .args(&args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["error"]["code"], "not_found");
        let text = cli().arg("guide").args(&args).output().unwrap();
        assert_eq!(text.status.code(), Some(1));
        assert!(text.stdout.is_empty());
        assert!(String::from_utf8_lossy(&text.stderr).contains("ochre guide list"));
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn every_lesson_checks_and_runs_with_its_documented_output() {
    let dir = Scratch(std::env::temp_dir().join(format!("ochre-guide-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    for topic in guide(&[])["topics"].as_array().unwrap() {
        let name = topic["name"].as_str().unwrap();
        if name == "std" {
            continue;
        }
        let response = guide(&[name]);
        let lesson = &response["topics"][0];
        assert_eq!(lesson["name"], name);
        assert_eq!(
            lesson["functions"].as_array().unwrap().len(),
            response["functions"].as_array().unwrap().len(),
            "{name}"
        );
        let project = dir.0.join(name);
        let entry = if let Some(module) = lesson.get("module") {
            let init = cli()
                .current_dir(&dir.0)
                .args(["init", name])
                .output()
                .unwrap();
            assert!(init.status.success(), "{init:?}");
            fs::write(
                project.join(module["path"].as_str().unwrap()),
                module["source"].as_str().unwrap(),
            )
            .unwrap();
            "src/main.och"
        } else {
            fs::create_dir(&project).unwrap();
            "main.och"
        };
        fs::write(project.join(entry), lesson["example"].as_str().unwrap()).unwrap();
        for action in ["check", "run"] {
            let out = cli()
                .current_dir(&project)
                .args([action, entry])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{action} {name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            if action == "run" {
                assert_eq!(
                    String::from_utf8(out.stdout).unwrap(),
                    lesson["stdout"].as_str().unwrap(),
                    "{name}"
                );
            }
        }
        if name == "testing" {
            let out = cli()
                .current_dir(&project)
                .args(["test", entry])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        }
    }
}

#[test]
fn everyday_words_find_lessons_and_typos_suggest_corrections() {
    for (word, topic) in [
        ("Set", "sets"),
        ("integer-division", "arithmetic"),
        ("struct_defaults", "types"),
        ("map syntax", "collections"),
    ] {
        assert_eq!(guide(&[word])["topics"][0]["name"], topic);
        assert!(guide(&["--search", word])["topics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == topic));
    }
    assert_eq!(guide(&["struct", "defaults"])["topics"][0]["name"], "types");
    assert_eq!(guide(&["map"])["functions"][0]["name"], "map");
    let out = cli().args(["guide", "divison", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["suggestion"], "division");
}

#[test]
fn methods_are_discoverable_and_all_examples_run() {
    let methods = guide(&["methods"]);
    let entries = methods["methods"].as_array().unwrap();
    assert_eq!(guide(&["min"])["methods"], guide(&["List.min"])["methods"]);
    assert_eq!(guide(&["min"])["methods"][0]["arity"], 0);
    assert_eq!(guide(&["Dict"])["topics"][0]["name"], "collections");
    assert_eq!(guide(&["operators"])["topics"][0]["name"], "operators");
    assert_eq!(
        guide(&["--search", "list.min"])["methods"][0]["name"],
        "min"
    );
    assert_eq!(guide(&["std"])["methods"], methods["methods"]);
    let dir =
        Scratch(std::env::temp_dir().join(format!("ochre-method-guide-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    let program: String = entries
        .iter()
        .map(|m| format!("say({})\n", m["example"].as_str().unwrap()))
        .collect();
    fs::write(dir.0.join("main.och"), program).unwrap();
    let out = cli()
        .current_dir(&dir.0)
        .args(["run", "main.och"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().lines().count(),
        entries.len()
    );
}
