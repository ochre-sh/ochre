#[path = "common/project.rs"]
mod project;
use project::Project;
use serde_json::json;
use std::process::Command;

#[test]
fn legacy_imports_include_methods_and_tests_without_running_the_program() {
    let p = Project::new("legacy");
    p.write("helper.och", "fn square(x: Int) => x * x\n");
    p.write(
        "main.och",
        r#"import "helper"
struct Point { x: Int }
impl Point {
    fn squared(self) => square(self.x)
}
enum Role { Admin, Member(Int) }
let start: Int = 42
test "can square" { assert(square(2) == 4) }
fn test_more() { assert(true) }
say("must never be executed")
exit(8)"#,
    );
    let report = p.json(&["map", "main.och"], true);
    let modules = report["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 2);
    assert_eq!(modules[0]["imports"][0]["target"], modules[1]["file"]);
    let syms = modules[0]["symbols"].as_array().unwrap();
    assert_eq!(
        syms.iter()
            .map(|s| s["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["struct", "method", "enum", "binding", "test", "test"]
    );
    assert_eq!(syms[3]["signature"], "let start: Int");
    assert!(syms[3].get("definition").is_none());
    assert_eq!(
        p.json(&["show", "Point.squared", "main.och"], true)["symbol"]["signature"],
        "fn Point.squared(self: Point) -> Int"
    );
    assert_eq!(
        p.json(&["show", "can square", "main.och"], true)["definition"],
        r#"test "can square" { assert(square(2) == 4) }"#
    );
    let def = p.json(&["show", "square", "main.och", "--signature"], true);
    assert!(def.get("definition").is_none());
    assert_eq!(def["symbol"]["signature"], "fn square(x: Int) -> Int");
}

#[test]
fn aliases_selective_imports_comments_and_explicit_exports() {
    let p = Project::new("aliases");
    p.edition("");
    p.write("team.och","/// Count café seats.\r\n/// Example: say(staff.size())\r\nexport fn size() => 3\r\nfn hidden() => 4\r\n");
    p.write(
        "main.och",
        "import \"team\" as staff\nfrom \"team\" import size\nsay(size())\n",
    );
    let map = p.json(&["map", "."], true);
    assert_eq!(map, p.json(&["map"], true));
    assert_eq!(map["modules"].as_array().unwrap().len(), 2);
    assert_eq!(map["modules"][0]["imports"].as_array().unwrap().len(), 2);
    let result = p.json(&["show", "staff.size"], true);
    assert_eq!(result, p.json(&["show", "size"], true));
    assert_eq!(
        result["symbol"]["accessible_as"],
        json!(["size", "staff.size"])
    );
    assert_eq!(result["symbol"]["line"], 3);
    assert_eq!(result["definition"], "export fn size() => 3");
    assert_eq!(result["examples"], json!(["say(staff.size())"]));
    assert!(result["docs"]
        .as_str()
        .unwrap()
        .starts_with("Count café seats."));
    assert_eq!(
        p.json(&["show", "staff.hidden"], false)["error"]["code"],
        "not_found"
    );
    let public = p.json(&["map", "--exports"], true);
    assert_eq!(public["modules"][1]["symbols"].as_array().unwrap().len(), 1);
    assert_eq!(public["modules"][1]["symbols"][0], result["symbol"]);
}

#[test]
fn ambiguous_names_return_resolvable_ids_and_preserve_package_identity() {
    let p = Project::new("packages");
    p.edition("people = { path = \"people.och\" }");
    p.write(
        "main.och",
        "import \"@people\" as staff\nimport \"local\"\n",
    );
    p.write("people.och", "export fn size() => 2");
    p.write("local.och", "export fn size() => 5");
    let result = p.json(&["show", "size"], false);
    assert_eq!(result["error"]["code"], "ambiguous");
    let choices = result["error"]["candidates"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    for choice in choices {
        let found = p.json(&["show", choice["id"].as_str().unwrap()], true);
        assert_eq!(found["symbol"]["id"], choice["id"]);
        assert_eq!(found["file"], choice["file"]);
    }
    assert_eq!(
        p.json(&["show", "staff.size"], true)["definition"],
        "export fn size() => 2"
    );
    assert_eq!(
        p.json(&["show", "local.size"], true)["definition"],
        "export fn size() => 5"
    );
}

#[test]
fn reports_load_and_check_errors_and_does_not_install_packages() {
    let p = Project::new("errors");
    assert_eq!(p.json(&["map"], false)["diagnostics"][0]["code"], "E0001");
    p.write("bad.och", "let n: Int = \"wrong\"");
    assert_eq!(
        p.json(&["show", "n", "bad.och"], false)["diagnostics"][0]["code"],
        "E0201"
    );
    p.edition("missing = { package = \"missing\", version = \"1.0.0\" }");
    p.write("main.och", "import \"@missing\"");
    assert_eq!(p.json(&["map"], false)["diagnostics"][0]["code"], "E0103");
    assert!(!p.0.join(".ochre").exists());
    assert!(!p.0.join("ochre.lock").exists());
}

#[test]
fn test_labels_and_test_functions_have_separate_ids() {
    let p = Project::new("labels");
    p.write(
        "main.och",
        "test \"test_one\" { assert(true) }\nfn test_one() { assert(true) }",
    );
    let map = p.json(&["map", "main.och"], true);
    let symbols = map["modules"][0]["symbols"].as_array().unwrap();
    assert_ne!(symbols[0]["id"], symbols[1]["id"]);
    for symbol in symbols {
        let show = p.json(&["show", symbol["id"].as_str().unwrap(), "main.och"], true);
        assert_eq!(show["symbol"], *symbol);
    }
}

#[test]
fn text_output_lists_locations_and_reports_lookup_failures_on_stderr() {
    let p = Project::new("text");
    p.write(
        "main.och",
        "/// Double a score.\nfn twice(n: Int) => n * 2\n",
    );
    for args in [vec!["map", "main.och"], vec!["show", "twice", "main.och"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
            .current_dir(&p.0)
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("fn twice(n: Int) -> Int"));
        assert!(text.contains("main.och"));
        assert_eq!(text.contains("Double a score."), args[0] == "show");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .current_dir(&p.0)
        .args(["show", "unknown", "main.och"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ochre map"));
}

#[test]
fn broken_module_keeps_reachable_declarations_without_running_or_linking() {
    let p = Project::new("partial");
    p.edition("");
    p.write("main.och", "import \"broken\"\nimport \"other\"\nexit(42)");
    p.write(
        "broken.och",
        "from \"model\" import Parcel\nexport fn bad() { say(1 }",
    );
    p.write("model.och", "export struct Parcel { weight: Int }");
    p.write(
        "other.och",
        "export fn keep(x: Int) -> Int { return x }\nfn private() => 0",
    );
    let report = p.json(&["map", "--exports"], false);
    assert_eq!(report["partial"], true);
    assert_eq!(report["diagnostics"][0]["code"], "E0102");
    let modules = report["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 4);
    let signatures: Vec<_> = modules
        .iter()
        .flat_map(|m| m["symbols"].as_array().unwrap())
        .map(|s| s["signature"].as_str().unwrap())
        .collect();
    assert!(
        signatures.contains(&"fn keep(x: Int) -> Int"),
        "{signatures:?}"
    );
    assert!(signatures.iter().any(|s| s.starts_with("struct Parcel")));
    assert!(!signatures.iter().any(|s| s.contains("private")));
    assert_eq!(
        p.json(&["show", "keep"], false)["diagnostics"][0]["code"],
        "E0102"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .current_dir(&p.0)
        .arg("map")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8(out.stdout).unwrap().contains("fn keep"));
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("Partial map"));
}

#[test]
fn partial_type_map_keeps_distinct_errors_and_readable_imported_names() {
    let p = Project::new("partial-types");
    p.edition("");
    p.write("model.och", "export struct Parcel { weight: Int }");
    p.write("main.och","from \"model\" import Parcel\nfn broken(p: Parcle) => 1\nfn first(p: Parcel) => p.weigth\nfn second(p: Parcel) => p.weigth");
    let report = p.json(&["map"], false);
    assert_eq!(report["partial"], true);
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(
        errors,
        p.json(&["check"], false)["diagnostics"].as_array().unwrap()
    );
    assert_eq!(
        errors.iter().filter(|d| d["code"] == "E0206").count(),
        1,
        "{errors:?}"
    );
    assert!(errors.iter().any(|d| d["help"] == "did you mean `Parcel`?"));
    assert_eq!(
        errors
            .iter()
            .filter(|d| d["message"] == "struct `model.Parcel` has no field `weigth`")
            .count(),
        2
    );
    assert_eq!(
        report["modules"][0]["symbols"][0]["signature"],
        "fn broken(p: Parcle)"
    );
    p.write(
        "main.och",
        "from \"model\" import Parcel\nfn first(p: Parcel) => p.weight",
    );
    let ok = p.json(&["map"], true);
    assert_eq!(ok["partial"], false);
    assert_eq!(ok["diagnostics"], json!([]));
}

#[test]
fn unclosed_call_keeps_the_next_declaration_and_one_diagnostic() {
    let p = Project::new("partial-script");
    p.write("main.och", "fn bad() { say(1 }\nfn after() => 3\n");
    let report = p.json(&["map", "main.och"], false);
    assert_eq!(
        report["diagnostics"].as_array().unwrap().len(),
        1,
        "{report}"
    );
    assert!(report["modules"][0]["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"] == "after"));
}

#[test]
fn context_is_bounded_and_finds_direct_types_tests_and_callers() {
    let p = Project::new("context");
    p.edition("");
    p.write("model.och", "export struct Parcel { weight: Int }");
    p.write(
        "main.och",
        r#"from "model" import Parcel
/// Charge in cents 🦀
fn fee(p: Parcel) => p.weight * 5
fn invoice(p: Parcel) => "total {fee(p)}"
fn unrelated() => "fee(p)"
test "price" { assert(fee(Parcel { weight: 2 }) == 10) }
exit(42)"#,
    );
    let report = p.json(&["context", "fee"], true);
    let text = report["context"].as_str().unwrap();
    for word in [
        "Charge in cents 🦀",
        "struct Parcel",
        "test \"price\"",
        "invoice",
        "model.och",
    ] {
        assert!(text.contains(word), "{text}");
    }
    assert!(!text.contains("unrelated"));
    assert_eq!(report["estimated_tokens"], text.len().div_ceil(4));
    let id = report["symbol"].as_str().unwrap();
    let tiny = p.json(&["context", id, "--budget", "1"], true);
    assert_eq!(tiny["context"], "");
    assert!(!tiny["omitted"].as_array().unwrap().is_empty());
    assert_eq!(
        p.json(&["context", "no_such"], false)["error"]["code"],
        "not_found"
    );
    p.write("main.och", "fn fee() => missing_name\n");
    let partial = p.json(&["context", "fee"], false);
    assert_eq!(partial["partial"], true);
    assert!(partial["context"].as_str().unwrap().contains("E0202"));
}
