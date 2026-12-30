use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn ochre_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ochre")
}

fn write_temp_script(name: &str, content: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("ochre_cli_test_{name}_{}.och", std::process::id()));
    std::fs::write(&path, content).expect("failed to write temp script");
    path
}

#[test]
fn cli_reports_package_version() {
    let out = Command::new(ochre_bin())
        .arg("--version")
        .output()
        .expect("failed to run ochre --version");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.trim(), concat!("ochre ", env!("CARGO_PKG_VERSION")));
}

#[test]
fn cli_forwards_script_args_for_run_and_shorthand() {
    let script = write_temp_script(
        "args",
        r#"
fn main() {
    let a = args()
    println("{len(a)}|{a[0]}|{a[1]}|{a[2]}")
}
"#,
    );

    // 1. `ochre run <file> -- alpha beta --flag`
    let out1 = Command::new(ochre_bin())
        .arg("run")
        .arg(&script)
        .arg("--")
        .args(["alpha", "beta", "--flag"])
        .output()
        .expect("failed to execute ochre run");
    assert!(
        out1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    assert_eq!(String::from_utf8(out1.stdout).unwrap().trim(), "3|alpha|beta|--flag");

    // 2. `ochre <file> alpha beta --flag`
    let out2 = Command::new(ochre_bin())
        .arg(&script)
        .args(["alpha", "beta", "--flag"])
        .output()
        .expect("failed to execute ochre shorthand");
    assert!(
        out2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert_eq!(String::from_utf8(out2.stdout).unwrap().trim(), "3|alpha|beta|--flag");

    let _ = std::fs::remove_file(&script);
}

#[test]
fn cli_fmt_preserves_raw_strings_comments_and_semantics() {
    let src = r#"// header comment
fn main() {
    // raw JSON literal
    let payload = '{"a": 1}' // inline comment
    let parsed = json_parse(payload) ?? #{}
    println(parsed["a"] ?? 0)
}
"#;
    let script = write_temp_script("fmt", src);

    let fmt1 = Command::new(ochre_bin())
        .args(["fmt"])
        .arg(&script)
        .output()
        .expect("failed to run ochre fmt");
    assert!(fmt1.status.success());
    let formatted = String::from_utf8(fmt1.stdout).unwrap();
    assert!(formatted.contains("// header comment"));
    assert!(formatted.contains("// raw JSON literal"));
    assert!(formatted.contains("// inline comment"));
    assert!(formatted.contains(r#"'{"a": 1}'"#));

    // Write formatted back and verify it runs identically and passes `ochre fmt --check`
    std::fs::write(&script, &formatted).unwrap();

    let check = Command::new(ochre_bin())
        .args(["fmt", "--check"])
        .arg(&script)
        .output()
        .expect("failed to run ochre fmt --check");
    assert!(
        check.status.success(),
        "formatted output is not idempotent: {}",
        String::from_utf8_lossy(&check.stderr)
    );

    let run = Command::new(ochre_bin())
        .arg("run")
        .arg(&script)
        .output()
        .expect("failed to run formatted script");
    assert!(run.status.success());
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "1");

    let _ = std::fs::remove_file(&script);
}

fn send_lsp_msg(stdin: &mut impl Write, json: &str) {
    write!(stdin, "Content-Length: {}\r\n\r\n{}", json.len(), json).unwrap();
    stdin.flush().unwrap();
}

fn read_lsp_msg(reader: &mut BufReader<impl Read>) -> String {
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("failed reading LSP header");
        assert!(n > 0, "unexpected EOF while reading LSP header");
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_length = rest.trim().parse().expect("invalid Content-Length");
        }
    }
    let mut buf = vec![0u8; content_length];
    reader.read_exact(&mut buf).expect("failed reading LSP body");
    String::from_utf8(buf).unwrap()
}

#[test]
fn lsp_subprocess_clean_shutdown_over_stdio() {
    let mut child = Command::new(ochre_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn ochre lsp");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    // 1. initialize
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let init_resp = read_lsp_msg(&mut reader);
    assert!(init_resp.contains(r#""id":1"#), "unexpected init response: {init_resp}");

    // 2. initialized
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    );

    // 3. didOpen with a real type error to verify live diagnostics
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///test.och","languageId":"ochre","version":1,"text":"fn main() { let xs = [1, 2]\n let ys = push(xs, \"bad\") }"}}}"#,
    );
    let diag_notif = read_lsp_msg(&mut reader);
    assert!(
        diag_notif.contains("publishDiagnostics") && diag_notif.contains("cannot push"),
        "expected type diagnostic from LSP, got: {diag_notif}"
    );

    // 4. shutdown
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#,
    );
    let shutdown_resp = read_lsp_msg(&mut reader);
    assert!(
        shutdown_resp.contains(r#""id":2"#),
        "unexpected shutdown response: {shutdown_resp}"
    );

    // 5. exit
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    );
    drop(stdin);

    // 6. Assert clean exit code 0 within 3 seconds (previously hung forever!)
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        if let Some(st) = child.try_wait().expect("try_wait failed") {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("ochre lsp hung on shutdown/exit!");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "ochre lsp exited with non-zero status: {status}");
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for next in chars.by_ref() {
                if next == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn cli_import_diagnostics_report_actual_file_and_nested_imports() {
    let dir = std::env::temp_dir().join(format!("ochre_d8_test_{}", std::process::id()));
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();

    let leaf = sub.join("leaf.och");
    let helper = dir.join("helper.och");
    let main_file = dir.join("main.och");

    std::fs::write(
        &leaf,
        "fn deep_bad() -> Int {\n    let broken: Int = \"not_an_int\"\n    return broken\n}\n",
    )
    .unwrap();
    std::fs::write(
        &helper,
        "import \"./sub/leaf.och\"\nfn answer() -> Int {\n    return deep_bad()\n}\n",
    )
    .unwrap();
    std::fs::write(
        &main_file,
        "import \"./helper.och\"\nfn main() {\n    println(answer())\n}\n",
    )
    .unwrap();

    // Run from outside the project folder (system temp dir)
    let out = Command::new(ochre_bin())
        .current_dir(std::env::temp_dir())
        .arg("check")
        .arg(&main_file)
        .output()
        .expect("failed to run ochre check");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(!out.status.success(), "expected type check failure");
    let stderr = strip_ansi(&String::from_utf8_lossy(&out.stderr));
    assert!(
        stderr.contains("leaf.och:2:23"),
        "expected diagnostic to point to leaf.och:2:23, got:\n{stderr}"
    );
    assert!(
        stderr.contains("\"not_an_int\""),
        "expected diagnostic snippet from leaf.och, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("main.och:"),
        "diagnostic should not blame main.och, got:\n{stderr}"
    );
}

#[test]
fn cli_fallible_main_sets_exit_status_and_stderr() {
    let err_script = write_temp_script(
        "main_err",
        "fn main() -> Int!Str {\n    return Err(\"ledger: invalid row\")\n}\n",
    );
    let out_err = Command::new(ochre_bin())
        .arg("run")
        .arg(&err_script)
        .output()
        .expect("failed to run err script");
    let _ = std::fs::remove_file(&err_script);
    assert!(!out_err.status.success(), "Err main should exit non-zero");
    let stderr = String::from_utf8_lossy(&out_err.stderr);
    assert!(
        stderr.contains("ledger: invalid row"),
        "expected error message on stderr, got: {stderr}"
    );

    let ok_script = write_temp_script(
        "main_ok",
        "fn main() -> Int!Str {\n    println(\"ok\")\n    return Ok(1)\n}\n",
    );
    let out_ok = Command::new(ochre_bin())
        .arg("run")
        .arg(&ok_script)
        .output()
        .expect("failed to run ok script");
    let _ = std::fs::remove_file(&ok_script);
    assert!(out_ok.status.success(), "Ok main should exit 0");
    assert_eq!(String::from_utf8_lossy(&out_ok.stdout).trim(), "ok");
}

#[test]
fn cli_read_line_eof_empty_crlf_and_exit_eprintln() {
    let rl_script = write_temp_script(
        "readline",
        r#"
fn main() {
    while true {
        match read_line() {
            Ok(opt) => match opt {
                Some(line) => println("LINE:[{line}]"),
                None => {
                    println("EOF")
                    break
                },
            },
            Err(e) => {
                eprintln("ERR:{e}")
                exit(2)
            },
        }
    }
}
"#,
    );
    let mut child = Command::new(ochre_bin())
        .arg("run")
        .arg(&rl_script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ochre");
    {
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all("hello\n\ncrlf\r\nlast_no_nl".as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_file(&rl_script);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "LINE:[hello]\nLINE:[]\nLINE:[crlf]\nLINE:[last_no_nl]\nEOF\n"
    );

    // exit(7) + eprintln
    let ex_script = write_temp_script(
        "exit_eprintln",
        "fn main() {\n    println(\"out\")\n    eprintln(\"err_msg\")\n    exit(7)\n}\n",
    );
    let out_ex = Command::new(ochre_bin())
        .arg("run")
        .arg(&ex_script)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&ex_script);
    assert_eq!(out_ex.status.code(), Some(7));
    assert_eq!(String::from_utf8(out_ex.stdout).unwrap(), "out\n");
    assert_eq!(String::from_utf8(out_ex.stderr).unwrap(), "err_msg\n");
}

#[test]
fn lsp_publishes_imported_diagnostics_against_imported_uri() {
    let dir = std::env::temp_dir().join(format!("ochre_lsp_imp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let helper = dir.join("helper.och");
    let main_file = dir.join("main.och");
    std::fs::write(
        &helper,
        "fn bad() -> Int {\n    let x: Int = \"oops\"\n    return x\n}\n",
    )
    .unwrap();
    let main_src = "import \"./helper.och\"\nfn main() {\n    println(bad())\n}\n";
    std::fs::write(&main_file, main_src).unwrap();

    let mut child = Command::new(ochre_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ochre lsp");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    );

    let main_uri = format!("file://{}", main_file.display());
    let escaped_src = main_src.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let did_open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{main_uri}","languageId":"ochre","version":1,"text":"{escaped_src}"}}}}}}"#
    );
    send_lsp_msg(&mut stdin, &did_open);

    // Expect two publishDiagnostics notifications (one for main.och, one for helper.och)
    let m1 = read_lsp_msg(&mut reader);
    let m2 = read_lsp_msg(&mut reader);
    let combined = format!("{m1}\n{m2}");
    assert!(
        combined.contains("helper.och") && combined.contains("type mismatch"),
        "expected publishDiagnostics directly for helper.och URI, got:\n{combined}"
    );

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#,
    );
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    );
    drop(stdin);
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_test_runner_outcomes_isolation_and_diagnostics() {
    let dir = std::env::temp_dir().join(format!("ochre_test_runner_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. Mixed outcomes: Void pass, Result Ok, explicit Err, ?-propagated Err,
    //    exit(7), exit(0), assertion failure, runtime error, unsupported signatures,
    //    fresh VM global isolation, and leaked task detection.
    let mixed = dir.join("mixed.och");
    std::fs::write(
        &mixed,
        r#"var shared = 0

fn fail_helper() -> Int!Str {
    return Err("propagated boom")
}

fn test_01_void_pass() {
    shared = 99
    assert(shared == 99)
}

fn test_02_fresh_vm_isolation() {
    assert(shared == 0)
}

fn test_03_result_ok() -> Int!Str {
    return Ok(42)
}

fn test_04_result_err() -> Int!Str {
    return Err("explicit failure")
}

fn test_05_propagated_err() -> Int!Str {
    let v = fail_helper()?
    assert(false)
    return Ok(v)
}

fn test_06_exit_nonzero() {
    exit(7)
}

fn test_07_exit_zero() {
    exit(0)
    assert(false)
}

fn test_08_assertion_fail() {
    assert(1 == 2)
}

fn test_09_runtime_fail() {
    let _x = 1 / 0
}

fn test_10_bad_param(x: Int) {
    assert(x == 0)
}

fn test_11_bad_return() -> Int {
    return 1
}

fn test_12_leaked_task() {
    let _t = spawn { return 123 }
}

fn test_13_still_runs_after_exit() {
    assert(true)
}
"#,
    )
    .unwrap();

    let out = Command::new(ochre_bin())
        .arg("test")
        .arg(&mixed)
        .output()
        .expect("run ochre test");
    assert_eq!(out.status.code(), Some(1), "suite with failures must exit 1");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("PASS test_01_void_pass"), "{stdout}");
    assert!(stdout.contains("PASS test_02_fresh_vm_isolation"), "{stdout}");
    assert!(stdout.contains("PASS test_03_result_ok"), "{stdout}");
    assert!(stdout.contains("FAIL test_04_result_err [err]"), "{stdout}");
    assert!(stdout.contains("explicit failure"), "{stdout}");
    assert!(stdout.contains("FAIL test_05_propagated_err [err]"), "{stdout}");
    assert!(stdout.contains("propagated boom"), "{stdout}");
    assert!(stdout.contains("FAIL test_06_exit_nonzero [exit]"), "{stdout}");
    assert!(stdout.contains("exit(7)"), "{stdout}");
    assert!(stdout.contains("FAIL test_07_exit_zero [exit]"), "{stdout}");
    assert!(stdout.contains("exit(0)"), "{stdout}");
    assert!(stdout.contains("FAIL test_08_assertion_fail [assertion]"), "{stdout}");
    assert!(stdout.contains("FAIL test_09_runtime_fail [runtime]"), "{stdout}");
    assert!(stdout.contains("FAIL test_10_bad_param [signature]"), "{stdout}");
    assert!(stdout.contains("FAIL test_11_bad_return [signature]"), "{stdout}");
    assert!(stdout.contains("FAIL test_12_leaked_task [leaked-task]"), "{stdout}");
    assert!(stdout.contains("PASS test_13_still_runs_after_exit"), "{stdout}");
    assert!(stdout.contains("test result: 4 passed, 9 failed"), "{stdout}");

    // 2. Imported test_* functions must NOT be re-executed when running importer
    let helper = dir.join("helper_tests.och");
    let importer = dir.join("importer_tests.och");
    std::fs::write(
        &helper,
        "fn helper_val() -> Int { return 7 }\nfn test_helper_only() { assert(false) }\n",
    )
    .unwrap();
    std::fs::write(
        &importer,
        "import \"./helper_tests.och\"\nfn test_importer_only() { assert(helper_val() == 7) }\n",
    )
    .unwrap();
    let out_imp = Command::new(ochre_bin())
        .arg("test")
        .arg(&importer)
        .output()
        .expect("run importer test");
    assert!(
        out_imp.status.success(),
        "importer should only run its own test, stdout: {}",
        String::from_utf8_lossy(&out_imp.stdout)
    );
    let imp_stdout = String::from_utf8(out_imp.stdout).unwrap();
    assert!(imp_stdout.contains("test result: 1 passed, 0 failed"), "{imp_stdout}");
    assert!(!imp_stdout.contains("test_helper_only"), "{imp_stdout}");

    // 3. Zero discovered tests must exit nonzero with clear diagnostic
    let no_tests = dir.join("no_tests.och");
    std::fs::write(&no_tests, "fn main() { println(\"hi\") }\n").unwrap();
    let out_zero = Command::new(ochre_bin())
        .arg("test")
        .arg(&no_tests)
        .output()
        .expect("run zero-test file");
    assert_eq!(out_zero.status.code(), Some(1), "0 discovered tests must exit nonzero");
    let zero_stderr = String::from_utf8(out_zero.stderr).unwrap();
    assert!(zero_stderr.contains("no tests found"), "{zero_stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_init_refuses_overwrite_preserves_bytes_quotes_paths_and_handles_races() {
    let dir = std::env::temp_dir().join(format!("ochre_init_safe_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. Fresh init with spaces, Unicode, and braces
    let proj = "a project ☕ {demo}";
    let out1 = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["init", proj])
        .output()
        .expect("first init");
    assert!(
        out1.status.success(),
        "first init failed: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let stdout1 = String::from_utf8(out1.stdout).unwrap();
    assert!(
        stdout1.contains(&format!("ochre '{proj}/src/main.och'")),
        "expected quoted command, got:\n{stdout1}"
    );

    // Generated main.och must compile and run cleanly even with `{demo}` in name
    let main_path = dir.join(proj).join("src").join("main.och");
    let run_out = Command::new(ochre_bin())
        .arg("run")
        .arg(&main_path)
        .output()
        .expect("run generated main");
    assert!(
        run_out.status.success(),
        "generated main failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8(run_out.stdout).unwrap(),
        format!("Hello from {proj}!\n")
    );

    // 2. Modify both files + add an unrelated file, then re-run init -> must fail and preserve exact bytes
    let custom_main = b"fn main() { println(\"my existing program\") }\n";
    let custom_toml = b"# my existing metadata\n";
    let unrelated = dir.join(proj).join("notes.txt");
    let custom_notes = b"keep me untouched\n";
    std::fs::write(&main_path, custom_main).unwrap();
    std::fs::write(dir.join(proj).join("ochre.toml"), custom_toml).unwrap();
    std::fs::write(&unrelated, custom_notes).unwrap();

    let out2 = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["init", proj])
        .output()
        .expect("second init");
    assert!(!out2.status.success(), "second init must refuse overwrite");
    let err2 = String::from_utf8(out2.stderr).unwrap();
    assert!(err2.contains("ochre.toml") && err2.contains("main.och"), "{err2}");
    assert_eq!(std::fs::read(&main_path).unwrap(), custom_main);
    assert_eq!(std::fs::read(dir.join(proj).join("ochre.toml")).unwrap(), custom_toml);
    assert_eq!(std::fs::read(&unrelated).unwrap(), custom_notes);

    // 3. Partial conflict: only src/main.och exists -> ochre.toml must NOT be created
    let partial = dir.join("partial");
    std::fs::create_dir_all(partial.join("src")).unwrap();
    std::fs::write(partial.join("src/main.och"), b"// existing\n").unwrap();
    let out_partial = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["init", "partial"])
        .output()
        .expect("partial init");
    assert!(!out_partial.status.success());
    assert!(!partial.join("ochre.toml").exists(), "must not create ochre.toml on conflict");
    assert_eq!(std::fs::read(partial.join("src/main.och")).unwrap(), b"// existing\n");

    // 4. Symlink conflict on Unix: must refuse and leave target untouched
    #[cfg(unix)]
    {
        let target = dir.join("symlink_target.txt");
        std::fs::write(&target, b"secret").unwrap();
        let sym_proj = dir.join("sym_proj");
        std::fs::create_dir_all(&sym_proj).unwrap();
        std::os::unix::fs::symlink(&target, sym_proj.join("ochre.toml")).unwrap();
        let out_sym = Command::new(ochre_bin())
            .current_dir(&dir)
            .args(["init", "sym_proj"])
            .output()
            .expect("symlink init");
        assert!(!out_sym.status.success());
        assert_eq!(std::fs::read(&target).unwrap(), b"secret");
    }

    // 5. Concurrent init race: two processes targeting same new directory
    for attempt in 0..12 {
        let race_name = format!("race_proj_{attempt}");
        let start = || Command::new(ochre_bin())
            .current_dir(&dir)
            .args(["init", &race_name])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (first, second) = (start(), start());
        let r1 = first.wait_with_output().unwrap();
        let r2 = second.wait_with_output().unwrap();
        assert!(
            r1.status.success() ^ r2.status.success(),
            "exactly one concurrent init should succeed: {r1:?}, {r2:?}"
        );
        assert!(dir.join(&race_name).join("ochre.toml").is_file());
        assert!(dir.join(&race_name).join("src/main.och").is_file());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_rejects_conflicting_imported_declarations_and_allows_diamond_imports() {
    let dir = std::env::temp_dir().join(format!("ochre_dup_imp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Conflicting imports in both orders must fail check with both filenames reported
    std::fs::write(dir.join("left.och"), "fn fee() -> Int { return 10 }\n").unwrap();
    std::fs::write(dir.join("right.och"), "fn fee() -> Int { return 20 }\n").unwrap();
    let main_lr = dir.join("main_lr.och");
    std::fs::write(
        &main_lr,
        "import \"./left.och\"\nimport \"./right.och\"\nfn main() { println(fee()) }\n",
    )
    .unwrap();
    let out_lr = Command::new(ochre_bin())
        .args(["check"])
        .arg(&main_lr)
        .output()
        .unwrap();
    assert!(!out_lr.status.success(), "conflicting imports must fail check");
    let err_lr = String::from_utf8(out_lr.stderr).unwrap();
    assert!(
        err_lr.contains("duplicate function declaration `fee`")
            && err_lr.contains("left.och")
            && err_lr.contains("right.och"),
        "expected both conflicting files in diagnostic:\n{err_lr}"
    );

    // Diamond import of the SAME canonical module must remain valid
    std::fs::write(dir.join("base.och"), "fn shared() -> Int { return 42 }\n").unwrap();
    std::fs::write(
        dir.join("a.och"),
        "import \"./base.och\"\nfn from_a() -> Int { return shared() + 1 }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("b.och"),
        "import \"./base.och\"\nfn from_b() -> Int { return shared() + 2 }\n",
    )
    .unwrap();
    let main_diamond = dir.join("diamond.och");
    std::fs::write(
        &main_diamond,
        "import \"./a.och\"\nimport \"./b.och\"\nfn main() { println(from_a() + from_b()) }\n",
    )
    .unwrap();
    let out_d = Command::new(ochre_bin())
        .args(["run"])
        .arg(&main_diamond)
        .output()
        .unwrap();
    assert!(
        out_d.status.success(),
        "diamond import must succeed, stderr:\n{}",
        String::from_utf8_lossy(&out_d.stderr)
    );
    assert_eq!(String::from_utf8(out_d.stdout).unwrap(), "87\n");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lsp_open_document_overlays_transitive_close_and_versions_issue_10() {
    let dir = std::env::temp_dir().join(format!("ochre_lsp_overlay_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sub = dir.join("my dir");
    std::fs::create_dir_all(&sub).unwrap();

    let leaf = sub.join("leaf.och");
    let mid = sub.join("mid.och");
    let main_file = sub.join("main.och");
    let unsaved_new = sub.join("virtual.och");

    let leaf_bad = "fn imported() -> Int { let x: Int = \"bad\"; return x }\n";
    let leaf_good = "fn imported() -> Int { let x: Int = 7; return x }\n";
    let mid_src = "import \"./leaf.och\"\nfn via_mid() -> Int { return imported() + 1 }\n";
    let main_src = "import \"./mid.och\"\nfn main() { println(via_mid()) }\n";

    std::fs::write(&leaf, leaf_bad).unwrap();
    std::fs::write(&mid, mid_src).unwrap();
    std::fs::write(&main_file, main_src).unwrap();

    let to_uri = |p: &std::path::Path| -> String {
        format!("file://{}", p.display().to_string().replace(' ', "%20"))
    };
    let esc = |s: &str| -> String {
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    };

    let leaf_uri = to_uri(&leaf);
    let main_uri = to_uri(&main_file);
    let virtual_uri = to_uri(&unsaved_new);

    let mut child = Command::new(ochre_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ochre lsp");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    );

    // 1. Open leaf (broken on disk) and main (transitively imports leaf via mid)
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{leaf_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(leaf_bad)
        ),
    );
    let _ = read_lsp_msg(&mut reader); // leaf diagnostics (1 error)

    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{main_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(main_src)
        ),
    );
    let _ = read_lsp_msg(&mut reader);
    let _ = read_lsp_msg(&mut reader);

    // 2. Fix leaf in memory (unsaved, version 2) -> both leaf and main become clean
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{leaf_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            esc(leaf_good)
        ),
    );
    let m_a = read_lsp_msg(&mut reader);
    let m_b = read_lsp_msg(&mut reader);
    let combined_fix = format!("{m_a}\n{m_b}");
    assert!(
        !combined_fix.contains("type mismatch"),
        "expected cleared diagnostics after unsaved leaf fix:\n{combined_fix}"
    );

    // 3. Edit main (version 2) -> MUST NOT resurrect stale disk error on leaf!
    let main_src2 = format!("{main_src}\n");
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{main_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            esc(&main_src2)
        ),
    );
    let after_main_edit = read_lsp_msg(&mut reader);
    assert!(
        !after_main_edit.contains("type mismatch"),
        "editing importer resurrected stale disk error:\n{after_main_edit}"
    );

    // 4. Stale version (version 1 <= 2) on leaf must be ignored
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{leaf_uri}","version":1}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            esc(leaf_bad)
        ),
    );

    // 5. Open an unsaved virtual file that does NOT exist on disk, and import it from main
    let virtual_src = "fn from_virtual() -> Int { return 99 }\n";
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{virtual_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(virtual_src)
        ),
    );
    let v_msg = read_lsp_msg(&mut reader);
    assert!(v_msg.contains("\"diagnostics\":[]"), "{v_msg}");

    let main_imp_virt = "import \"./virtual.och\"\nfn main() { println(from_virtual()) }\n";
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{main_uri}","version":3}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            esc(main_imp_virt)
        ),
    );
    let virt_imp_msg = read_lsp_msg(&mut reader);
    assert!(
        virt_imp_msg.contains("\"diagnostics\":[]"),
        "importing unsaved non-disk buffer should succeed:\n{virt_imp_msg}"
    );

    // 6. Switch main back to mid and close leaf -> disk's broken leaf error returns on leaf URI
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{main_uri}","version":4}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            esc(main_src)
        ),
    );
    let _ = read_lsp_msg(&mut reader);

    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didClose","params":{{"textDocument":{{"uri":"{leaf_uri}"}}}}}}"#
        ),
    );
    let close_m1 = read_lsp_msg(&mut reader);
    let close_m2 = read_lsp_msg(&mut reader);
    let close_combined = format!("{close_m1}\n{close_m2}");
    assert!(
        close_combined.contains("leaf.och") && close_combined.contains("type mismatch"),
        "closing unsaved leaf should restore disk-backed diagnostics:\n{close_combined}"
    );

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#,
    );
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    );
    drop(stdin);
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lsp_did_change_watched_files_refreshes_dependencies_and_preserves_overlays() {
    let dir = std::env::temp_dir().join(format!(
        "ochre_lsp_watched_files_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let leaf = dir.join("leaf.och");
    let mid = dir.join("mid.och");
    let imp_a = dir.join("imp_a.och");
    let imp_b = dir.join("imp_b.och");

    let leaf_good = "fn leaf_val() -> Int { return 42 }\n";
    let leaf_bad = "fn leaf_val() -> Int { return \"bad\" }\n";
    let mid_src = "import \"./leaf.och\"\nfn mid_val() -> Int { return leaf_val() }\n";
    let imp_a_src = "import \"./mid.och\"\nfn main() { println(mid_val()) }\n";
    let imp_b_src = "import \"./leaf.och\"\nfn main() { println(leaf_val()) }\n";

    // Start with leaf.och MISSING on disk so we also test initial creation!
    std::fs::write(&mid, mid_src).unwrap();
    std::fs::write(&imp_a, imp_a_src).unwrap();
    std::fs::write(&imp_b, imp_b_src).unwrap();

    let to_uri = |p: &std::path::Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') {
            format!("file://{s}")
        } else {
            format!("file:///{s}")
        }
    };
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");

    let leaf_uri = to_uri(&leaf);
    let imp_a_uri = to_uri(&imp_a);
    let imp_b_uri = to_uri(&imp_b);

    let mut child = Command::new(ochre_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ochre lsp");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    );

    // 1. Open imp_a (transitive via mid -> leaf) and imp_b (direct -> leaf) while leaf.och is missing.
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{imp_a_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(imp_a_src)
        ),
    );
    let open_a_1 = read_lsp_msg(&mut reader);
    let open_a_2 = read_lsp_msg(&mut reader);
    let open_a_all = format!("{open_a_1}\n{open_a_2}");
    assert!(
        open_a_all.contains("could not read imported file"),
        "expected missing-import diagnostic on imp_a/mid:\n{open_a_all}"
    );

    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{imp_b_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(imp_b_src)
        ),
    );
    let open_b = read_lsp_msg(&mut reader);
    assert!(
        open_b.contains("could not read imported file"),
        "expected missing-import diagnostic on imp_b:\n{open_b}"
    );

    // 2. Externally CREATE leaf.och on disk and send workspace/didChangeWatchedFiles (type=1 Created).
    std::fs::write(&leaf, leaf_good).unwrap();
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"workspace/didChangeWatchedFiles","params":{{"changes":[{{"uri":"{leaf_uri}","type":1}}]}}}}"#
        ),
    );
    let mut created_msgs = String::new();
    for _ in 0..3 {
        created_msgs.push_str(&read_lsp_msg(&mut reader));
        created_msgs.push('\n');
    }
    assert!(
        created_msgs.contains(&imp_a_uri) && created_msgs.contains(&imp_b_uri),
        "expected both importers refreshed on external creation:\n{created_msgs}"
    );
    assert!(
        !created_msgs.contains("could not read imported file")
            && !created_msgs.contains("type mismatch"),
        "expected diagnostics cleared after external creation:\n{created_msgs}"
    );

    // 3. Externally DELETE leaf.och and notify (type=3 Deleted) -> importers get missing-import errors.
    std::fs::remove_file(&leaf).unwrap();
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"workspace/didChangeWatchedFiles","params":{{"changes":[{{"uri":"{leaf_uri}","type":3}}]}}}}"#
        ),
    );
    let mut deleted_msgs = String::new();
    for _ in 0..3 {
        deleted_msgs.push_str(&read_lsp_msg(&mut reader));
        deleted_msgs.push('\n');
    }
    assert!(
        deleted_msgs.contains("could not read imported file"),
        "expected missing-import error after external deletion:\n{deleted_msgs}"
    );

    // 4. Externally RECREATE leaf.och with valid code (type=1 Created) -> diagnostics clear again.
    std::fs::write(&leaf, leaf_good).unwrap();
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"workspace/didChangeWatchedFiles","params":{{"changes":[{{"uri":"{leaf_uri}","type":1}}]}}}}"#
        ),
    );
    let mut recreated_msgs = String::new();
    for _ in 0..3 {
        recreated_msgs.push_str(&read_lsp_msg(&mut reader));
        recreated_msgs.push('\n');
    }
    assert!(
        !recreated_msgs.contains("could not read imported file")
            && !recreated_msgs.contains("type mismatch"),
        "expected diagnostics cleared after external recreation:\n{recreated_msgs}"
    );

    // 5. Open leaf.och with valid overlay, overwrite disk with broken leaf_bad, send watched-file
    //    change -> open overlay MUST still take precedence (no type mismatch)!
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{leaf_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(leaf_good)
        ),
    );
    let _ = read_lsp_msg(&mut reader);
    let _ = read_lsp_msg(&mut reader);
    let _ = read_lsp_msg(&mut reader);

    std::fs::write(&leaf, leaf_bad).unwrap();
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"workspace/didChangeWatchedFiles","params":{{"changes":[{{"uri":"{leaf_uri}","type":2}}]}}}}"#
        ),
    );

    // Trigger a harmless edit on imp_b to verify overlay is still active and no disk error leaked.
    let imp_b_src2 = format!("{imp_b_src}\n");
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{imp_b_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            esc(&imp_b_src2)
        ),
    );
    let after_overlay_watch = read_lsp_msg(&mut reader);
    assert!(
        !after_overlay_watch.contains("type mismatch"),
        "watched-file change must not override open editor overlay:\n{after_overlay_watch}"
    );

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#,
    );
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    );
    drop(stdin);
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_info_identifies_the_compiled_binary() {
    let out = Command::new(ochre_bin()).arg("build-info").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        format!(
            r#"{{"version":"{}","revision":"{}","target":"{}"}}"#,
            env!("CARGO_PKG_VERSION"), env!("OCHRE_REVISION"), env!("OCHRE_TARGET")
        )
    );
}

#[test]
fn named_tests_share_the_runner_and_keep_test_available_as_a_name() {
    let src = r#"fn test(n: Int) => n + 1
test "adds one" { assert(test(2) == 3) }
test "reports failure" { assert(test(2) == 4) }
fn test_legacy() { assert(true) }"#;
    let formatted = ochre_syntax::format_source(src).unwrap();
    assert!(formatted.contains("test \"adds one\""));
    let script = write_temp_script("named", &formatted);
    let out = Command::new(ochre_bin()).arg("test").arg(&script).output().unwrap();
    std::fs::remove_file(script).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!out.status.success());
    for expected in ["PASS adds one", "FAIL reports failure [assertion]", "expected 4, received 3", "PASS test_legacy"] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn cli_run_manifest_entry_args_edge_cases() {
    let dir = std::env::temp_dir().join(format!("ochre_run_args_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sub = dir.join("nested dir");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("ochre.toml"),
        "[package]\nname = \"argtest\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.och\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.och"),
        "say(args().len())\nfor a in args() {\n    say(\"[{a}]\")\n}\n",
    )
    .unwrap();

    // 1. `ochre run -- a b` uses manifest entry
    let o1 = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["run", "--", "a", "b"])
        .output()
        .unwrap();
    assert!(o1.status.success(), "{}", String::from_utf8_lossy(&o1.stderr));
    assert_eq!(String::from_utf8_lossy(&o1.stdout), "2\n[a]\n[b]\n");

    // 2. `ochre run --` passes zero args to manifest entry
    let o2 = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["run", "--"])
        .output()
        .unwrap();
    assert!(o2.status.success());
    assert_eq!(String::from_utf8_lossy(&o2.stdout), "0\n");

    // 3. Hyphenated, empty, and spaced args from a subdirectory
    let o3 = Command::new(ochre_bin())
        .current_dir(&sub)
        .args(["run", "--", "-v", "--flag", "", "hello world"])
        .output()
        .unwrap();
    assert!(o3.status.success(), "{}", String::from_utf8_lossy(&o3.stderr));
    assert_eq!(
        String::from_utf8_lossy(&o3.stdout),
        "4\n[-v]\n[--flag]\n[]\n[hello world]\n"
    );

    // 4. Explicit file with `--` and without `--`, including Unicode/space path
    let unicode_file = sub.join("café script.och");
    std::fs::write(&unicode_file, "say(args())\n").unwrap();
    let o4 = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["run", unicode_file.to_str().unwrap(), "--", "-x", "y"])
        .output()
        .unwrap();
    assert!(o4.status.success(), "{}", String::from_utf8_lossy(&o4.stderr));
    assert_eq!(String::from_utf8_lossy(&o4.stdout), "[-x, y]\n");

    let o5 = Command::new(ochre_bin())
        .current_dir(&dir)
        .args(["run", "src/main.och", "foo", "bar"])
        .output()
        .unwrap();
    assert!(o5.status.success());
    assert_eq!(String::from_utf8_lossy(&o5.stdout), "2\n[foo]\n[bar]\n");

    // 5. Missing manifest fails cleanly
    let empty_dir = std::env::temp_dir().join(format!("ochre_no_manifest_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty_dir);
    std::fs::create_dir_all(&empty_dir).unwrap();
    let o6 = Command::new(ochre_bin())
        .current_dir(&empty_dir)
        .args(["run", "--", "a"])
        .output()
        .unwrap();
    assert!(!o6.status.success());
    assert!(String::from_utf8_lossy(&o6.stderr).contains("no ochre.toml"));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&empty_dir);
}

#[test]
fn lsp_cross_package_hover_definition_and_namespace_completion() {
    let dir = std::env::temp_dir().join(format!("ochre_lsp_pkg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("pkg/src")).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();

    let pkg_lib = dir.join("pkg/src/lib.och");
    std::fs::write(
        dir.join("pkg/ochre.toml"),
        "[package]\nname = \"helper\"\nversion = \"1.0.0\"\nedition = \"2026\"\nentry = \"src/lib.och\"\n",
    )
    .unwrap();
    std::fs::write(
        &pkg_lib,
        "export struct Greeting { text: Str }\nexport fn greet(name: Str) -> Str => \"hi \" + name\nfn secret() => 0\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.och\"\n\n[dependencies]\nhelper = { path = \"pkg\" }\n",
    )
    .unwrap();
    let main_path = dir.join("src/main.och");
    let main_src = "import \"@helper\"\nlet msg = helper.greet(\"Ochre\")\nsay(msg)\n";
    std::fs::write(&main_path, main_src).unwrap();

    let to_uri = |p: &std::path::Path| {
        let s = p.canonicalize().unwrap().to_string_lossy().replace('\\', "/");
        if s.starts_with('/') {
            format!("file://{s}")
        } else {
            format!("file:///{s}")
        }
    };
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let main_uri = to_uri(&main_path);
    let pkg_uri = to_uri(&pkg_lib);

    let mut child = Command::new(ochre_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ochre lsp");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    send_lsp_msg(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let init_resp = read_lsp_msg(&mut reader);
    assert!(init_resp.contains("\"definitionProvider\":true"), "{init_resp}");
    send_lsp_msg(&mut stdin, r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);

    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{main_uri}","languageId":"ochre","version":1,"text":"{}"}}}}}}"#,
            esc(main_src)
        ),
    );
    let diag = read_lsp_msg(&mut reader);
    assert!(diag.contains("\"diagnostics\":[]"), "{diag}");

    // 1. Hover on `helper.greet` (line 1, char 18 is inside `greet`)
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{main_uri}"}},"position":{{"line":1,"character":18}}}}}}"#
        ),
    );
    let hover_resp = read_lsp_msg(&mut reader);
    assert!(
        hover_resp.contains("fn helper.greet(Str) -> Str"),
        "expected cross-package hover signature, got:\n{hover_resp}"
    );

    // 2. Go-to-definition on `helper.greet` jumps to pkg/src/lib.och
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{{"textDocument":{{"uri":"{main_uri}"}},"position":{{"line":1,"character":18}}}}}}"#
        ),
    );
    let def_resp = read_lsp_msg(&mut reader);
    assert!(
        def_resp.contains(&pkg_uri),
        "expected definition URI {pkg_uri}, got:\n{def_resp}"
    );

    // 3. Namespace completion after `helper.` (line 1, char 17 right after `.`)
    send_lsp_msg(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{main_uri}"}},"position":{{"line":1,"character":17}}}}}}"#
        ),
    );
    let comp_resp = read_lsp_msg(&mut reader);
    assert!(comp_resp.contains("\"label\":\"greet\""), "{comp_resp}");
    assert!(comp_resp.contains("\"label\":\"Greeting\""), "{comp_resp}");
    assert!(!comp_resp.contains("\"label\":\"secret\""), "private fn leaked in completion: {comp_resp}");

    send_lsp_msg(&mut stdin, r#"{"jsonrpc":"2.0","id":5,"method":"shutdown","params":null}"#);
    let _ = read_lsp_msg(&mut reader);
    send_lsp_msg(&mut stdin, r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
    drop(stdin);
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
