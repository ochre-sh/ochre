use std::process::Command;

fn closed_pipe(args: &[&str], expected: i32) {
    // Closing the reader before starting the child avoids a race with head.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .args(args)
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(expected), "{args:?}: {output:?}");
    assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
}

#[test]
fn closed_stdout_preserves_command_status() {
    closed_pipe(&["guide", "std"], 0);
    closed_pipe(&["map", "--json", "../../examples/hello.och"], 0);
    closed_pipe(&["check", "--json", "missing-pipe-test.och"], 1);
}

#[cfg(target_os = "linux")]
#[test]
fn other_stdout_errors_still_fail() {
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .args(["guide", "std"])
        .stdout(full)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("error writing stdout"));
}
