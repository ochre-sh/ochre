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
fn issue_18_imported_void_functions_enforce_contract() {
    let p = Project::new("void_import");
    fs::write(
        p.0.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.och\"\n",
    )
    .unwrap();
    fs::write(
        p.0.join("helper.och"),
        "fn calc() => 42\nexport fn work() -> Void {\n    calc()\n}\n",
    )
    .unwrap();
    fs::write(
        p.0.join("main.och"),
        "import \"helper\"\nsay(type_of(helper.work()))\n",
    )
    .unwrap();
    assert_eq!(p.run(&["run"], true).trim(), "Void");

    fs::write(
        p.0.join("helper.och"),
        "export fn bad() -> Void => 4\n",
    )
    .unwrap();
    fs::write(
        p.0.join("main.och"),
        "import \"helper\"\nsay(helper.bad())\n",
    )
    .unwrap();
    assert!(p.run(&["check"], false).contains("expects return type `Void`, found `Int`"));
}

#[test]
fn edition_2026_qualified_types_constructors_enums_and_nominal_diagnostics() {
    let p = Project::new("qualified_types");
    fs::write(
        p.0.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.och\"\n",
    )
    .unwrap();
    fs::write(
        p.0.join("a.och"),
        r#"
export struct Point { x: Int, y: Int }
struct Hidden { secret: Int }
export enum Color { Red, Rgb(Int, Int, Int) }
impl Point {
    fn sum(self) => self.x + self.y
}
"#,
    )
    .unwrap();
    fs::write(
        p.0.join("b.och"),
        r#"
export struct Point { x: Int, y: Int }
"#,
    )
    .unwrap();
    let main_src = r#"import "a" as geo
import "b"
from "b" import Point

fn make_opt(p: geo.Point) -> geo.Point? => Some(p)

fn describe(c: geo.Color) -> Str {
    match c {
        geo.Color.Red => "red",
        geo.Color.Rgb(r, g, b) => "{r},{g},{b}",
    }
}

fn main() {
    let items: List<geo.Point> = [geo.Point { x: 10, y: 20 }]
    let other: Point = b.Point { x: 1, y: 2 }
    let opt: geo.Point? = make_opt(items[0])
    match opt {
        Some(pt) => say(pt.sum()),
        None => say(0),
    }
    say(other.x + other.y)
    say(describe(geo.Color.Red))
    say(describe(geo.Color.Rgb(1, 2, 3)))
}
"#;
    fs::write(p.0.join("main.och"), main_src).unwrap();

    let formatted = ochre_syntax::format_source(main_src).unwrap();
    assert!(formatted.contains("List<geo.Point>"), "{formatted}");
    assert!(formatted.contains("geo.Point {"), "{formatted}");
    assert!(formatted.contains("geo.Color.Rgb("), "{formatted}");
    assert_eq!(p.run(&["run"], true), "30\n3\nred\n1,2,3\n");

    fs::write(
        p.0.join("main.och"),
        "import \"a\"\nimport \"b\"\nlet p: a.Point = b.Point { x: 1, y: 2 }\n",
    )
    .unwrap();
    let err = p.run(&["check"], false);
    assert!(err.contains("a.Point") && err.contains("b.Point"), "{err}");
    assert!(!err.contains("#1") && !err.contains("#2"), "{err}");

    fs::write(
        p.0.join("main.och"),
        "import \"a\"\nlet h: a.Hidden = a.Hidden { secret: 1 }\n",
    )
    .unwrap();
    let priv_err = p.run(&["check"], false);
    assert!(priv_err.contains("does not export `Hidden`"), "{priv_err}");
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
    assert_eq!(p.run(&["run"], true), "shared\nleft\nright\nmain\nss\n");
}
