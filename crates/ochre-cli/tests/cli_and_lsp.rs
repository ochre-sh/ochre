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
fn cli_reports_alpha6_version() {
    let out = Command::new(ochre_bin())
        .arg("--version")
        .output()
        .expect("failed to run ochre --version");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.trim(), "ochre 0.1.0-alpha.6");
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
