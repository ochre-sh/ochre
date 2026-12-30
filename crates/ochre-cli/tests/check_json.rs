use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ochre-check-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, source: &str) {
        fs::write(self.0.join(name), source).unwrap();
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ochre"));
        cmd.current_dir(&self.0).arg("check");
        cmd
    }

    fn check(&self, files: &[&str], ok: bool) -> Value {
        let out = self.command().args(files).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(if ok { 0 } else { 1 }), "{out:?}");
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["schema_version"], 1);
        assert_eq!(report["compiler_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(report["ok"], ok);
        assert_eq!(report["diagnostics"].as_array().unwrap().is_empty(), ok);
        report["diagnostics"].clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn success_never_executes_program_and_text_remains_default() {
    let f = Fixture::new("success");
    f.write("main.och", "say(\"this must not appear\")\n");
    assert_eq!(f.check(&["main.och"], true), json!([]));
    let out = f.command().arg("main.och").output().unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "✓ `main.och` passed syntax and type checks"
    );
    f.write("main.och", "let age: Int = \"25\"");
    let out = f.command().arg("main.och").output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("type mismatch"));
}

#[test]
fn entry_file_and_import_failures_are_reports() {
    let f = Fixture::new("missing");
    let missing = &f.check(&[], false)[0];
    assert_eq!(missing["code"], "E0001");
    assert!(missing["location"].is_null());
    assert_eq!(f.check(&["missing.och"], false)[0]["code"], "E0002");
    f.write("main.och", "import \"./missing.och\"");
    let imported = &f.check(&["main.och"], false)[0];
    assert_eq!(imported["code"], "E0103");
    assert_eq!(imported["location"]["file"], "main.och");
}

#[test]
fn imported_type_error_has_original_file_and_help() {
    let f = Fixture::new("import");
    f.write("main.och", "import \"./lib.och\"\n");
    let src = "// café\r\nlet age: Int = \"25\"\n";
    f.write("lib.och", src);
    let d = &f.check(&["main.och"], false)[0];
    assert_eq!(d["code"], "E0201");
    assert_eq!(d["severity"], "error");
    assert!(d["help"].as_str().unwrap().contains("integer"));
    let loc = &d["location"];
    assert!(loc["file"].as_str().unwrap().ends_with("lib.och"));
    assert_eq!(loc["line"], 2);
    assert_eq!(loc["column"], 16);
    let start = src.find('"').unwrap();
    assert_eq!(loc["start_byte"], start);
    assert_eq!(loc["end_byte"], start + 4);
}

#[test]
fn edition_project_reports_syntax_and_binding_errors() {
    let f = Fixture::new("edition");
    f.write("ochre.toml","[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.och\"\n");
    f.write("main.och", "let = 2");
    assert_eq!(f.check(&[], false)[0]["code"], "E0102");
    f.write("main.och", "say(unknown_name)");
    assert_eq!(f.check(&[], false)[0]["code"], "E0202");
    f.write("main.och", "say(42)");
    f.check(&[], true);
}

#[test]
fn unicode_columns_and_related_locations_are_distinct_from_byte_offsets() {
    let f = Fixture::new("locations");
    f.write("main.och", "let a = \"é\" + missing");
    let diagnostics = f.check(&["main.och"], false);
    let d = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "E0202")
        .unwrap();
    assert_eq!(d["location"]["column"], 15);
    assert_eq!(d["location"]["start_byte"], 15);
    assert_eq!(d["location"]["end_byte"], 22);

    f.write("main.och", "let a = 1\nlet a = 2");
    let d = &f.check(&["main.och"], false)[0];
    assert_eq!(d["location"]["line"], 2);
    assert_eq!(d["related"][0]["location"]["line"], 1);
    assert!(d["related"][0]["message"].is_string());
}

#[test]
fn each_problem_retains_its_code_in_a_single_report() {
    let f = Fixture::new("multiple");
    f.write("main.och", "let x = @\n");
    let errors = f.check(&["main.och"], false);
    assert_eq!(errors[0]["code"], "E0101");
    assert_eq!(errors[1]["code"], "E0102");
    assert_eq!(
        errors[1]["location"]["start_byte"],
        errors[1]["location"]["end_byte"]
    );
    f.write("main.och", "n = 3");
    assert_eq!(f.check(&["main.och"], false)[0]["code"], "E0203");
}

#[test]
fn spelling_hints_are_scoped_and_unambiguous() {
    let f = Fixture::new("member-hints");
    for (source, code, hint) in [
        (
            include_str!("../../../benchmarks/starters/typo/main.och"),
            "E0204",
            "display_name",
        ),
        (r#"say("abc".start_with("a"))"#, "E0205", "starts_with"),
        ("let x: Bol = true", "E0206", "Bool"),
        (r#"say("abc".slice("1", 2))"#, "E0207", "parse_int"),
        (r#"say(slice("abc", "1", 2))"#, "E0207", "parse_int"),
        (r#"say([1, 2].join(","))"#, "E0207", "convert each element"),
        (r#"say(join(["x"], ","))"#, "E0200", "join_strings"),
    ] {
        f.write("main.och", source);
        let ds = f.check(&["main.och"], false);
        assert_eq!(ds[0]["code"], code, "{ds}");
        assert!(ds[0]["help"].as_str().unwrap().contains(hint), "{ds}");
    }
    f.write(
        "main.och",
        "struct Item { cat: Str, car: Str }\nfn read(i: Item) => i.cap",
    );
    let ds = f.check(&["main.och"], false);
    assert_eq!(ds[0]["code"], "E0204", "{ds}");
    assert!(!ds[0]["help"].as_str().unwrap().contains("did you mean"));
}

#[test]
fn string_operations_preserve_nested_queries_and_unicode() {
    let f = Fixture::new("string-ops");
    f.write(
        "main.och",
        r#"
let route = "/go/blue?next=a?b&format=json"
let parts = route.split_once("?")
say(parts[1])
say(parts.join("?"))
say(parts[0].strip_prefix("/go/") ?? "no")
say(strip_suffix("abc", "z") ?? "absent")
say(strip_prefix("xx", "x") ?? "no")
say("och.och".strip_suffix(".och") ?? "no")
say(route.starts_with("/go/"))
say(ends_with(route, "json"))
say(starts_with("", ""))
say("blue".ends_with("e"))
say("A🦀é".slice(1, 99))
say(slice("éabc", -2, 1))
say("abc".slice(2, 1).len())
say(split_once("abc", "?").len())
say("abc".split_once("").join("|"))
say("abc?".split_once("?").join("|"))
say(join_strings(["", "ok", ""], "/"))
"#,
    );
    f.check(&["--target", "wasm", "main.och"], true);
    let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .current_dir(&f.0)
        .args(["run", "main.och"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "next=a?b&format=json\n/go/blue?next=a?b&format=json\nblue\nabsent\nx\noch\ntrue\ntrue\ntrue\ntrue\n🦀é\né\n0\n1\n|abc\nabc|\n/ok/\n");
}
