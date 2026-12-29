#[path = "common/project.rs"]
#[allow(dead_code)]
mod project;
use project::Project;
use std::{fs, process::Command};

#[test]
fn preview_and_install_every_adapter_once() {
    let p = Project::new("adapters");
    let plan = p.json(&["agent", "init", "--all"], true);
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 0);
    let skill = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .args(["agent", "skill"])
        .output()
        .unwrap();
    assert!(skill.status.success());
    let skill = String::from_utf8(skill.stdout).unwrap();
    assert!(skill.contains(&format!(
        "version: \"{}\"",
        plan["kit_version"].as_str().unwrap()
    )));
    let args = ["agent", "init", "--all", "--write"];
    let installed = p.json(&args, true);
    let changes = installed["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 6);
    for (i, c) in changes.iter().enumerate() {
        assert_eq!(c["applied"], true);
        assert_eq!(c["addition"], plan["changes"][i]["addition"]);
        let path = c["path"].as_str().unwrap();
        let contents = fs::read_to_string(p.0.join(path)).unwrap();
        assert_eq!(contents, c["addition"]);
        if path.ends_with("SKILL.md") {
            assert_eq!(contents, skill);
        }
    }
    let repeat = p.json(&args, true);
    assert!(repeat["changes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["action"] == "unchanged" && c["applied"] == false));
}

#[test]
fn preserves_existing_instructions_and_rejects_local_edits() {
    let p = Project::new("instructions");
    let original = "Private project instructions\r\nKeep me";
    p.write("AGENTS.md", original);
    let preview = p.json(&["agent", "init"], true);
    assert!(!preview
        .to_string()
        .contains(original.lines().next().unwrap()));
    let args = ["agent", "init", "--write"];
    let result = p.json(&args, true);
    assert_eq!(result["changes"][0]["action"], "append");
    let contents = fs::read_to_string(p.0.join("AGENTS.md")).unwrap();
    assert!(contents.starts_with(original));
    assert_eq!(p.json(&args, true)["changes"][0]["action"], "unchanged");
    let edited = contents.replace("Working with Ochre", "Local changes");
    p.write("AGENTS.md", &edited);
    assert_eq!(p.json(&args, false)["changes"][0]["action"], "conflict");
    assert_eq!(fs::read_to_string(p.0.join("AGENTS.md")).unwrap(), edited);
}

#[test]
fn adapter_conflicts_prevent_other_writes() {
    let p = Project::new("conflict");
    fs::create_dir_all(p.0.join(".cursor/rules")).unwrap();
    p.write(".cursor/rules/ochre.mdc", "my rules");
    let result = p.json(
        &["agent", "init", "--write", "--adapter", "codex,cursor"],
        false,
    );
    assert!(!p.0.join(".agents").exists());
    assert_eq!(result["changes"][1]["action"], "conflict");
    assert_eq!(
        fs::read_to_string(p.0.join(".cursor/rules/ochre.mdc")).unwrap(),
        "my rules"
    );
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_parent() {
    let p = Project::new("symlink");
    let other = Project::new("outside");
    std::os::unix::fs::symlink(&other.0, p.0.join(".agents")).unwrap();
    p.json(&["agent", "init", "--adapter", "codex", "--write"], false);
    assert!(!other.0.join("skills").exists());
}

#[test]
fn skill_example_verifies() {
    let p = Project::new("skill");
    let skill = include_str!("../skills/ochre/SKILL.md");
    let test = skill
        .split_once("```ochre\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let src = ochre_syntax::format_source(&format!("fn double(n: Int) => n * 2\n{test}")).unwrap();
    p.write("demo.och", &src);
    let report = p.json(&["verify", "demo.och"], true);
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "tests" && c["status"] == "pass"));
}
