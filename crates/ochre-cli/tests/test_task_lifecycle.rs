use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ochre_task_lifecycle_{prefix}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("failed to create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> Result<TempDir, ()> {
    Ok(TempDir::new("t"))
}

fn ochre_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ochre")
}

/// Run `ochre test <file>` with a strict external process timeout so a regression
/// can never hang the Rust test runner.
fn run_ochre_test_with_timeout(dir: &Path, file: &Path, timeout: Duration) -> Output {
    let mut child = Command::new(ochre_bin())
        .args(["test", &file.display().to_string()])
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn ochre test");

    let start = Instant::now();
    loop {
        match child.try_wait().expect("try_wait failed") {
            Some(_) => return child.wait_with_output().expect("wait_with_output failed"),
            None => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let out = child.wait_with_output().expect("wait after kill failed");
                    panic!(
                        "ochre test timed out after {:?}\nstdout:\n{}\nstderr:\n{}",
                        timeout,
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[test]
fn joined_workers_and_closed_channels_pass_cleanly() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("clean_tasks.och");
    fs::write(
        &file,
        r#"
fn worker(ch: Channel<Int>) -> Int {
    var sum = 0
    while true {
        match recv(ch) {
            Some(v) => { sum += v }
            None => { return sum }
        }
    }
    return sum
}

fn test_joined_worker_with_closed_channel() {
    let ch: Channel<Int> = channel()
    let t = spawn { worker(ch) }
    send(ch, 10)
    send(ch, 32)
    close(ch)
    assert(join(t) == 42)
}

fn test_joined_nested_workers() {
    let outer = spawn {
        let inner = spawn { 21 }
        join(inner) * 2
    }
    assert(join(outer) == 42)
}
"#,
    )
    .unwrap();

    let out = run_ochre_test_with_timeout(dir.path(), &file, Duration::from_secs(5));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "expected PASS, stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("PASS test_joined_worker_with_closed_channel"));
    assert!(stdout.contains("PASS test_joined_nested_workers"));
}

#[test]
fn issue_14_unjoined_blocked_channel_worker_is_cancelled_and_suite_continues() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("waiting.och");
    fs::write(
        &file,
        r#"
fn waiter(ch: Channel<Int>) {
    let _ = recv(ch)
    let _ = write_file("late-worker.txt", "worker resumed")
}

fn test_01_unjoined_blocked_worker() {
    let ch: Channel<Int> = channel()
    let _t = spawn { waiter(ch) }
    let _ = write_file("late-worker.txt", "reached end of test body")
}

fn test_02_after_blocked_worker() {
    assert(true)
}
"#,
    )
    .unwrap();

    let out = run_ochre_test_with_timeout(dir.path(), &file, Duration::from_secs(5));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "suite must fail on leaked task");
    assert!(
        stdout.contains("FAIL test_01_unjoined_blocked_worker [leaked-task]"),
        "expected [leaked-task], stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("PASS test_02_after_blocked_worker"),
        "subsequent test must still run and pass, stdout:\n{stdout}"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("late-worker.txt")).unwrap(),
        "reached end of test body"
    );
}

#[test]
fn issue_15_nested_unjoined_task_of_joined_parent_cannot_leak_into_next_test() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("nested.och");
    fs::write(
        &file,
        r#"
fn late_child() {
    sleep(80)
    let _ = write_file("late-worker.txt", "nested worker ran")
}

fn parent_task() -> Int {
    let _c = spawn { late_child() }
    return 1
}

fn test_01_joined_parent() {
    let t = spawn { parent_task() }
    assert(join(t) == 1)
}

fn test_02_next() {
    sleep(150)
    match read_file("late-worker.txt") {
        Ok(_) => assert(false),
        Err(_) => assert(true),
    }
}
"#,
    )
    .unwrap();

    let out = run_ochre_test_with_timeout(dir.path(), &file, Duration::from_secs(5));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "suite must fail on nested leaked task");
    assert!(
        stdout.contains("FAIL test_01_joined_parent [leaked-task]"),
        "expected [leaked-task] on joined parent with unjoined child, stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("PASS test_02_next"),
        "next test must pass without late side effects, stdout:\n{stdout}"
    );
    assert!(
        !dir.path().join("late-worker.txt").exists(),
        "nested child must not write after test_01 teardown"
    );
}

#[test]
fn multi_generation_sleep_finite_and_infinite_loop_unjoined_workers() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("variants.och");
    fs::write(
        &file,
        r#"
fn test_01_finite_unjoined() {
    let _t = spawn { 1 + 1 }
}

fn test_02_long_sleep_unjoined() {
    let _t = spawn {
        sleep(60000)
        let _ = write_file("sleep-late.txt", "should not run")
    }
}

fn test_03_infinite_loop_unjoined() {
    let _t = spawn {
        var i = 0
        while true {
            i += 1
        }
    }
}

fn test_04_three_generations_grandchild_unjoined() {
    let g1 = spawn {
        let g2 = spawn {
            let _g3 = spawn {
                sleep(60000)
                let _ = write_file("g3-late.txt", "should not run")
            }
            10
        }
        join(g2) + 5
    }
    assert(join(g1) == 15)
}

fn test_05_final_clean_test() {
    assert(true)
}
"#,
    )
    .unwrap();

    let out = run_ochre_test_with_timeout(dir.path(), &file, Duration::from_secs(5));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success());
    assert!(stdout.contains("FAIL test_01_finite_unjoined [leaked-task]"), "{stdout}");
    assert!(stdout.contains("FAIL test_02_long_sleep_unjoined [leaked-task]"), "{stdout}");
    assert!(stdout.contains("FAIL test_03_infinite_loop_unjoined [leaked-task]"), "{stdout}");
    assert!(
        stdout.contains("FAIL test_04_three_generations_grandchild_unjoined [leaked-task]"),
        "{stdout}"
    );
    assert!(stdout.contains("PASS test_05_final_clean_test"), "{stdout}");
    assert!(!dir.path().join("sleep-late.txt").exists());
    assert!(!dir.path().join("g3-late.txt").exists());
}

#[test]
fn primary_failure_diagnostics_preserved_when_active_tasks_cleaned_up() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("primary_failures.och");
    fs::write(
        &file,
        r#"
fn test_01_assertion_with_blocked_worker() {
    let ch: Channel<Int> = channel()
    let _t = spawn { let _ = recv(ch) }
    assert(false)
}

fn test_02_err_return_with_sleeping_worker() -> Int!Str {
    let _t = spawn { sleep(60000) }
    return Err("boom")
}

fn test_03_exit_zero_with_blocked_worker() {
    let ch: Channel<Int> = channel()
    let _t = spawn { let _ = recv(ch) }
    exit(0)
}

fn test_04_exit_nonzero_with_blocked_worker() {
    let ch: Channel<Int> = channel()
    let _t = spawn { let _ = recv(ch) }
    exit(7)
}

fn test_05_runtime_error_with_looping_worker() {
    let _t = spawn {
        while true {}
    }
    let zero = 0
    let _x = 1 / zero
}

fn test_06_clean_after_all_failures() {
    assert(true)
}
"#,
    )
    .unwrap();

    let out = run_ochre_test_with_timeout(dir.path(), &file, Duration::from_secs(5));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success());
    assert!(
        stdout.contains("FAIL test_01_assertion_with_blocked_worker [assertion]"),
        "primary assertion failure must be preserved:\n{stdout}"
    );
    assert!(
        stdout.contains("FAIL test_02_err_return_with_sleeping_worker [err]"),
        "primary Err failure must be preserved:\n{stdout}"
    );
    assert!(
        stdout.contains("FAIL test_03_exit_zero_with_blocked_worker [exit]"),
        "primary exit(0) failure must be preserved:\n{stdout}"
    );
    assert!(
        stdout.contains("FAIL test_04_exit_nonzero_with_blocked_worker [exit]"),
        "primary exit(7) failure must be preserved:\n{stdout}"
    );
    assert!(
        stdout.contains("FAIL test_05_runtime_error_with_looping_worker [runtime]"),
        "primary runtime failure must be preserved:\n{stdout}"
    );
    assert!(
        stdout.contains("PASS test_06_clean_after_all_failures"),
        "clean test after failures must still run and pass:\n{stdout}"
    );
    assert!(
        stdout.contains("note: cleanup cancelled and stopped 1 unjoined task(s)"),
        "cleanup note should accompany primary failures:\n{stdout}"
    );
}

#[test]
fn repeated_race_sensitive_nested_spawn_teardown_never_hangs_or_leaks() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("race_stress.och");
    fs::write(
        &file,
        r#"
fn spawner_chain(depth: Int, ch: Channel<Int>) {
    if depth <= 0 {
        let _ = recv(ch)
        return
    }
    let _c = spawn { spawner_chain(depth - 1, ch) }
    let _ = recv(ch)
}

fn test_race_spawning_during_teardown() {
    let ch: Channel<Int> = channel()
    let _a = spawn { spawner_chain(4, ch) }
    let _b = spawn { spawner_chain(4, ch) }
}

fn test_after_race() {
    assert(true)
}
"#,
    )
    .unwrap();

    for trial in 0..10 {
        let out = run_ochre_test_with_timeout(dir.path(), &file, Duration::from_secs(5));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            !out.status.success(),
            "trial {trial}: expected failure on leaked tasks"
        );
        assert!(
            stdout.contains("FAIL test_race_spawning_during_teardown [leaked-task]"),
            "trial {trial}: stdout:\n{stdout}"
        );
        assert!(
            stdout.contains("PASS test_after_race"),
            "trial {trial}: stdout:\n{stdout}"
        );
    }
}
