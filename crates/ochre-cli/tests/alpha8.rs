use std::path::Path;
use std::process::Command;

#[test]
fn preview_example_runs_formats_and_tests() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/alpha8.och");
    for args in [vec!["run"], vec!["fmt", "--check"], vec!["test"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
            .args(&args)
            .arg(&path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        match args[0] {
            "run" => assert_eq!(
                stdout,
                "1. mango: GHS 12\n2. lime: GHS 8\n3. ginger: GHS 15\nItems costing at least GHS 10 total GHS 27\n"
            ),
            "test" => assert!(stdout.contains("2 passed, 0 failed"), "{stdout}"),
            _ => {}
        }
    }
}
