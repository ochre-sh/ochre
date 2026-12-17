use std::{fs, path::PathBuf, process::Command};

struct Project(PathBuf);
impl Project {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ochre-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str], ok: bool) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.success(), ok, "{err}");
        if ok {
            String::from_utf8(out.stdout).unwrap()
        } else {
            err
        }
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn lines_and_append() {
    let p = Project::new("lines");
    fs::write(
        p.0.join("main.och"),
        r#"
append_file("team", "Ama\r\n\n")
append_file("team", "Kofi")
match read_lines("team") {
    Ok(lines) => say(lines.len()),
    Err(e) => say(e),
}
match read_lines("missing") {
    Ok(lines) => say("unexpected"),
    Err(e) => say(e),
}
"#,
    )
    .unwrap();
    let output = p.run(&["main.och"], true);
    assert!(output.starts_with("3\nread_lines `missing`"), "{output}");
    assert_eq!(
        fs::read_to_string(p.0.join("team")).unwrap(),
        "Ama\r\n\nKofi"
    );
    fs::write(
        p.0.join("legacy.och"),
        "fn read_lines() -> Int { return 42 }\nprintln(read_lines())",
    )
    .unwrap();
    assert_eq!(p.run(&["legacy.och"], true), "42\n");
}

#[test]
fn imports_prefer_literal_files() {
    let p = Project::new("modules");
    fs::write(p.0.join("main.och"), "import \"team\"\nsay(size())").unwrap();
    assert!(p
        .run(&["check", "main.och"], false)
        .contains("could not read imported file"));
    fs::write(p.0.join("team.och"), "fn size() => 3").unwrap();
    assert_eq!(p.run(&["main.och"], true), "3\n");
    fs::write(p.0.join("team"), "fn size() => 4").unwrap();
    assert_eq!(p.run(&["main.och"], true), "4\n");
}

#[test]
fn local_packages() {
    let p = Project::new("packages");
    fs::create_dir(p.0.join("lib")).unwrap();
    fs::write(
        p.0.join("ochre.toml"),
        "[package]\nentry='main.och'\n[dependencies]\nteam={path='lib'}",
    )
    .unwrap();
    fs::write(p.0.join("lib/ochre.toml"), "[package]\nentry='team.och'").unwrap();
    fs::write(p.0.join("main.och"), "import \"@team\"\nsay(size())").unwrap();
    assert!(p.run(&["deps"], false).contains("team.och"));
    fs::write(p.0.join("lib/team.och"), "fn size() => 3").unwrap();
    assert!(p.run(&["deps"], true).contains("@team"));
    p.run(&["check"], true);
    assert_eq!(p.run(&["run"], true), "3\n");
    assert_eq!(p.run(&["run", "main.och"], true), "3\n");
    fs::write(p.0.join("main.och"), "import \"@absent\"").unwrap();
    assert!(p.run(&["check"], false).contains("unknown dependency"));
}

#[test]
fn editions_link_exports_without_polluting_scope() {
    let p = Project::new("edition");
    fs::write(
        p.0.join("ochre.toml"),
        "[package]\nedition='2026'\nentry='main.och'",
    )
    .unwrap();
    for (n, v) in [("first", 1), ("second", 2)] {
        fs::write(
            p.0.join(format!("{n}.och")),
            format!("fn secret() => {v}\nexport fn count() => secret()"),
        )
        .unwrap();
    }
    fs::write(
        p.0.join("main.och"),
        "import \"first\" as a\nfrom \"second\" import count\nsay(a.count()+count())",
    )
    .unwrap();
    assert_eq!(p.run(&["run"], true), "3\n");
    fs::write(
        p.0.join("main.och"),
        "import \"first\"\nsay(first.secret())",
    )
    .unwrap();
    assert!(p.run(&["check"], false).contains("does not export"));
}

#[test]
fn edition_2026_deterministic_dependency_first_module_init_order() {
    let p = Project::new("mod_init_order");
    fs::write(
        p.0.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.och\"\n",
    )
    .unwrap();
    fs::write(p.0.join("shared.och"), "say(\"shared\")\nexport fn tag() => \"s\"\n").unwrap();
    fs::write(
        p.0.join("left.och"),
        "import \"shared\"\nsay(\"left\")\nexport fn tag() => shared.tag()\n",
    )
    .unwrap();
    fs::write(
        p.0.join("right.och"),
        "import \"shared\"\nsay(\"right\")\nexport fn tag() => shared.tag()\n",
    )
    .unwrap();
    fs::write(
        p.0.join("main.och"),
        "import \"left\"\nimport \"right\"\nsay(\"main\")\nsay(left.tag() + right.tag())\n",
    )
    .unwrap();
    // Diamond dependency initializes `shared` exactly once, before `left` and `right`, before `main`
    assert_eq!(p.run(&["run"], true), "shared\nleft\nright\nmain\nss\n");
}
