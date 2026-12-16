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
                "1. ama: 12 hours\n2. kofi: 8 hours\n3. elorm: 15 hours\nHours from members with at least 10 hours: 27\n"
            ),
            "test" => assert!(stdout.contains("2 passed, 0 failed"), "{stdout}"),
            _ => {}
        }
    }
}
