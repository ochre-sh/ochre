pub mod files;
pub mod bytecode;
mod collections;
pub mod compiler;
pub mod stdlib;
pub mod value;
pub mod vm;

pub use compiler::{compile, compile_checked, compile_checked_tests, compile_for_repl, compile_for_test};
pub use value::{TeardownReport, Value};
pub use vm::{Vm, VmOutcome};

#[cfg(test)]
mod tests {
    use super::*;
    use ochre_syntax::parse;

    fn run_and_capture(src: &str) -> String {
        let (prog, diags) = parse(src);
        assert!(diags.is_empty(), "parse errors: {diags:?}");
        let compiled = compile(&prog);
        let mut vm = Vm::new();
        let mut out = Vec::new();
        vm.run(compiled, &mut out).expect("runtime error");
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn runs_recursion_and_for_loop() {
        let src = r#"
            fn fib(n: Int) -> Int {
                if n <= 1 { return n }
                return fib(n - 1) + fib(n - 2)
            }
            fn main() {
                var sum = 0
                for i in 0..8 {
                    sum += fib(i)
                }
                println(sum)
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "33");
    }

    #[test]
    fn runs_cow_value_semantics() {
        let src = r#"
            fn main() {
                var a = [1, 2, 3]
                let b = a
                a[0] = 99
                println("{a[0]},{b[0]}")
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "99,1");
    }

    #[test]
    fn runs_error_propagation_and_coalesce() {
        let src = r#"
            fn safe_div(a: Int, b: Int) -> Int!Str {
                if b == 0 { return Err("div0") }
                return Ok(a / b)
            }
            fn compute(x: Int) -> Int!Str {
                let v = safe_div(100, x)?
                return Ok(v + 5)
            }
            fn main() {
                println(compute(4) ?? -1)
                println(compute(0) ?? -1)
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "30\n-1");
    }

    #[test]
    fn runs_structs_enums_and_match() {
        let src = r#"
            struct User { name: Str, age: Int }
            enum Role { Admin, Member(Int) }
            fn label(u: User, r: Role) -> Str {
                let tag = match r {
                    Role.Admin => "admin",
                    Role.Member(lvl) => "lv{lvl}",
                }
                return "{u.name}:{tag}"
            }
            fn main() {
                let u = User { name: "Ada", age: 28 }
                println(label(u, Role.Member(3)))
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "Ada:lv3");
    }

    #[test]
    fn runs_spawn_join_and_channels() {
        let src = r#"
            fn main() {
                let ch = channel()
                let t1 = spawn {
                    send(ch, 10)
                    send(ch, 20)
                    close(ch)
                    return 99
                }
                var total = 0
                while true {
                    let msg = recv(ch)
                    match msg {
                        Some(v) => { total += v },
                        None => { break },
                    }
                }
                let res = join(t1)
                println("{total},{res}")
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "30,99");
    }

    #[test]
    fn runs_json_roundtrip() {
        let src = r#"
            fn main() {
                let raw = '{"name":"Ochre","fast":true,"ver":2}'
                let parsed = json_parse(raw) ?? #{}
                let encoded = json_stringify(#{"ok": true, "ver": 2})
                println(parsed["name"] ?? "none")
                println(encoded)
            }
        "#;
        let out = run_and_capture(src);
        let lines: Vec<&str> = out.trim().lines().collect();
        assert_eq!(lines[0], "Ochre");
        assert!(lines[1].contains("\"ok\":true"));
        assert!(lines[1].contains("\"ver\":2"));
    }

    #[test]
    fn runs_closures_impl_and_hofs() {
        let src = r#"
            struct Point { x: Int, y: Int }
            impl Point {
                fn scale(self, factor: Int) -> Int {
                    return (self.x + self.y) * factor
                }
            }
            fn main() {
                let p = Point { x: 2, y: 3 }
                let mult = 10
                let nums = [1, 2, 3, 4, 5]
                let doubled = map(nums, (n: Int) => n * mult)
                let big = filter(doubled, (n: Int) => n >= 30)
                let total = reduce(big, 0, (acc: Int, n: Int) => acc + n)
                println("{p.scale(4)},{total}")
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "20,120");
    }

    #[test]
    fn nested_index_and_field_mutation_preserves_cow_isolation() {
        let src = r#"
            struct Cell { val: Int }
            fn main() {
                var rows = [[1, 2], [3, 4]]
                let snap = rows
                rows[0][1] = 7
                rows[1][0] += 10
                var cells = [Cell { val: 1 }, Cell { val: 2 }]
                let csnap = cells
                cells[0].val = 42
                cells[1].val += 8
                println("{rows[0][1]},{snap[0][1]},{rows[1][0]},{snap[1][0]},{cells[0].val},{csnap[0].val},{cells[1].val},{csnap[1].val}")
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "7,2,13,3,42,1,10,2");
    }

    #[test]
    fn nested_assignment_evaluates_index_expressions_exactly_once() {
        let src = r#"
            fn idx_row() -> Int {
                println("R")
                return 0
            }
            fn idx_col() -> Int {
                println("C")
                return 1
            }
            fn main() {
                var rows = [[10, 20]]
                rows[idx_row()][idx_col()] += 5
                println(rows[0][1])
            }
        "#;
        assert_eq!(run_and_capture(src).trim(), "R\nC\n25");
    }

    #[test]
    fn vm_forwards_script_args() {
        let src = r#"
            fn main() {
                let a = args()
                println("{len(a)}:{a[0]}:{a[1]}")
            }
        "#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty());
        let compiled = compile(&prog);
        let mut vm = Vm::with_args(vec!["alpha".into(), "beta".into()]);
        let mut out = Vec::new();
        vm.run(compiled, &mut out).expect("runtime error");
        assert_eq!(String::from_utf8(out).unwrap().trim(), "2:alpha:beta");
    }

    #[test]
    fn http_serve_rejects_wrong_arity_before_binding() {
        let src = r#"
            fn bad_handler() -> Map<Str, Str> {
                return #{ "status": "200", "body": "ok" }
            }
            fn main() {
                let _ = http_serve(0, bad_handler)
            }
        "#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty());
        let compiled = compile(&prog);
        let mut vm = Vm::new();
        let mut out = Vec::new();
        let err = vm
            .run(compiled, &mut out)
            .expect_err("expected runtime error for invalid port/handler");
        assert!(!err.message.is_empty());

        let src2 = r#"
            fn bad_handler() -> Map<Str, Str> {
                return #{ "status": "200", "body": "ok" }
            }
            fn main() {
                let _ = http_serve(18099, bad_handler)
            }
        "#;
        let (prog2, _) = parse(src2);
        let mut vm2 = Vm::new();
        let err2 = vm2
            .run(compile(&prog2), &mut out)
            .expect_err("expected immediate error for 0-arg handler");
        assert!(
            err2.message.contains("must accept 1 argument"),
            "unexpected error: {}",
            err2.message
        );
    }

    #[test]
    fn http_response_status_reason_phrases_and_bodyless_rules() {
        use crate::vm::format_http_response;
        use ochre_diagnostics::{Diagnostic, Span};
        use std::collections::BTreeMap;
        use std::sync::Arc;

        // 1. Numeric string status 405 -> Method Not Allowed
        let mut m405 = BTreeMap::new();
        m405.insert("status".into(), Value::Str(Arc::new("405".into())));
        m405.insert("body".into(), Value::Str(Arc::new("nope".into())));
        let r405 = format_http_response(Ok(Value::Map(Arc::new(m405))));
        assert!(r405.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"), "{r405}");
        assert!(r405.ends_with("\r\n\r\nnope"));

        // 2. Integer status 204 -> No Content, NO body and NO Content-Length
        let mut m204 = BTreeMap::new();
        m204.insert("status".into(), Value::Int(204));
        m204.insert("body".into(), Value::Str(Arc::new("ignored".into())));
        let r204 = format_http_response(Ok(Value::Map(Arc::new(m204))));
        assert_eq!(r204, "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");

        // 3. 304 Not Modified -> NO body and NO Content-Length
        let mut m304 = BTreeMap::new();
        m304.insert("status".into(), Value::Str(Arc::new("304".into())));
        m304.insert("body".into(), Value::Str(Arc::new("ignored".into())));
        let r304 = format_http_response(Ok(Value::Map(Arc::new(m304))));
        assert_eq!(r304, "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n");

        // 4. Informational 100 rejected -> 500 Internal Server Error
        let mut m100 = BTreeMap::new();
        m100.insert("status".into(), Value::Int(100));
        let r100 = format_http_response(Ok(Value::Map(Arc::new(m100))));
        assert!(r100.starts_with("HTTP/1.1 500 Internal Server Error\r\n"), "{r100}");

        // 5. Non-numeric string status rejected -> 500 Internal Server Error
        let mut mbad = BTreeMap::new();
        mbad.insert("status".into(), Value::Str(Arc::new("not-a-code".into())));
        let rbad = format_http_response(Ok(Value::Map(Arc::new(mbad))));
        assert!(rbad.starts_with("HTTP/1.1 500 Internal Server Error\r\n"), "{rbad}");

        // 6. Handler runtime error -> 500 without leaking internal error message
        let rerr = format_http_response(Err(Diagnostic::error("secret internal detail", Span::default())));
        assert!(rerr.starts_with("HTTP/1.1 500 Internal Server Error\r\n"), "{rerr}");
        assert!(!rerr.contains("secret internal detail"), "leaked internal detail: {rerr}");

        // 7. Unknown valid status 418 -> does NOT emit misleading "OK"
        let mut m418 = BTreeMap::new();
        m418.insert("status".into(), Value::Int(418));
        m418.insert("body".into(), Value::Str(Arc::new("tea".into())));
        let r418 = format_http_response(Ok(Value::Map(Arc::new(m418))));
        assert!(r418.starts_with("HTTP/1.1 418\r\n"), "{r418}");
    }

    #[test]
    fn d10_runs_top_level_statements_then_main() {
        let out = run_and_capture(
            r#"
            println(4)
            fn main() {
                println(7)
            }
        "#,
        );
        assert_eq!(out, "4\n7\n");
    }

    #[test]
    fn ieee754_float_div_and_int_overflow_safety() {
        let out = run_and_capture(
            r#"
            fn main() {
                println(1.0 / 0.0)
                println(-1.0 / 0.0)
                println(0.0 / 0.0)
                let min = -9223372036854775808
                println(-min)
            }
        "#,
        );
        assert_eq!(out, "inf\n-inf\nNaN\n-9223372036854775808\n");

        // i64::MIN / -1 must produce a controlled runtime error, not a Rust panic
        let (prog, diags) = parse("fn main() { let x = -9223372036854775808\n println(x / -1) }");
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut buf = Vec::new();
        let err = vm.run(compile(&prog), &mut buf).unwrap_err();
        assert!(err.message.contains("overflow"), "unexpected error: {}", err.message);

        // i64::MIN % -1 must produce a controlled runtime error, not a Rust panic
        let (prog2, diags2) = parse("fn main() { let x = -9223372036854775808\n println(x % -1) }");
        assert!(diags2.is_empty());
        let mut vm2 = Vm::new();
        let mut buf2 = Vec::new();
        let err2 = vm2.run(compile(&prog2), &mut buf2).unwrap_err();
        assert!(err2.message.contains("overflow"), "unexpected error: {}", err2.message);
    }

    #[test]
    fn r1_and_p1_nested_early_returns_and_try_preserve_operand_stack() {
        // R1: nested early returns across arithmetic, call args, match, collections, structs, closures, methods, spawn
        let r1_out = run_and_capture(
            r#"
            struct Pair { a: Int, b: Int }
            impl Pair {
                fn compute(self, flag: Bool) -> Int {
                    return self.a + (if flag { return self.b } else { 10 })
                }
            }
            fn add3(a: Int, b: Int, c: Int) -> Int { return a + b + c }
            fn f_arith(flag: Bool) -> Int {
                return 10 + (if flag { return 4 } else { 5 })
            }
            fn f_args(which: Int) -> Int {
                return add3(
                    if which == 1 { return 101 } else { 1 },
                    if which == 2 { return 202 } else { 2 },
                    if which == 3 { return 303 } else { 3 }
                )
            }
            fn f_list(flag: Bool) -> List<Int> {
                return [1, 2, if flag { return [9] } else { 3 }]
            }
            fn f_struct(flag: Bool) -> Pair {
                return Pair { a: 7, b: if flag { return Pair { a: 0, b: 0 } } else { 8 } }
            }
            fn f_match(flag: Bool) -> Int {
                return 100 + match flag {
                    true => { return 77 },
                    false => 23,
                }
            }
            fn main() {
                println(f_arith(false))
                println(f_arith(true))
                println(f_args(0))
                println(f_args(1))
                println(f_args(2))
                println(f_args(3))
                println(f_list(false))
                println(f_list(true))
                let p1 = f_struct(false)
                let p2 = f_struct(true)
                println("{p1.a},{p1.b}|{p2.a},{p2.b}")
                println(f_match(false))
                println(f_match(true))
                println(p1.compute(false))
                println(p1.compute(true))
                let cl = (x: Int) -> Int => {
                    return 50 + (if x < 0 { return -1 } else { x })
                }
                println(cl(5))
                println(cl(-3))
                let mapped = map([1, -2, 3], cl)
                println(mapped)
                let t = spawn {
                    return 10 + (if true { return 42 } else { 0 })
                }
                println(join(t))
            }
        "#,
        );
        assert_eq!(
            r1_out,
            "15\n4\n6\n101\n202\n303\n[1, 2, 3]\n[9]\n7,8|0,0\n123\n77\n17\n8\n55\n-1\n[51, -1, 53]\n42\n"
        );

        // P1: nested Option and Result `?` inside arithmetic, call args, constructors, closures, spawn
        let p1_out = run_and_capture(
            r#"
            fn read_stock(found: Bool) -> Int!Str {
                if found { return Ok(5) }
                return Err("missing")
            }
            fn find_opt(found: Bool) -> Int? {
                if found { return Some(5) }
                return None
            }
            fn add2(a: Int, b: Int) -> Int { return a + b }
            fn calc_res(found: Bool) -> Int!Str {
                return Ok(100 + read_stock(found)?)
            }
            fn calc_res_arg(found: Bool) -> Int!Str {
                return Ok(add2(10, read_stock(found)?))
            }
            fn calc_opt(found: Bool) -> Int? {
                return Some(100 + find_opt(found)?)
            }
            fn main() {
                println(calc_res(true))
                println(calc_res(false))
                println(calc_res_arg(true))
                println(calc_res_arg(false))
                println(calc_opt(true) ?? -1)
                println(calc_opt(false) ?? -1)
                let t = spawn {
                    return Ok(100 + read_stock(false)?)
                }
                println(join(t))
            }
        "#,
        );
        assert_eq!(
            p1_out,
            "Ok(105)\nErr(missing)\nOk(15)\nErr(missing)\n105\n-1\nErr(missing)\n"
        );
    }

    #[test]
    fn http_head_205_and_malformed_response_loopback() {
        use crate::vm::format_http_response_for_method;
        use std::collections::BTreeMap;
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::sync::Arc;
        use std::time::Duration;

        // Unit checks for HEAD, 205, malformed content_type, and non-Map return
        let mut m205 = BTreeMap::new();
        m205.insert("status".into(), Value::Int(205));
        m205.insert("body".into(), Value::Str(Arc::new("reset".into())));
        let r205 = format_http_response_for_method(Ok(Value::Map(Arc::new(m205))), "GET");
        assert_eq!(
            r205,
            "HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );

        let mut m200 = BTreeMap::new();
        m200.insert("body".into(), Value::Str(Arc::new("hello".into())));
        let r_head = format_http_response_for_method(Ok(Value::Map(Arc::new(m200))), "HEAD");
        assert_eq!(
            r_head,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 5\r\nConnection: close\r\n\r\n"
        );

        let r_nonmap = format_http_response_for_method(Ok(Value::Int(42)), "GET");
        assert!(r_nonmap.starts_with("HTTP/1.1 500 Internal Server Error\r\n"));

        let mut mbadct = BTreeMap::new();
        mbadct.insert("content_type".into(), Value::Int(123));
        let r_badct = format_http_response_for_method(Ok(Value::Map(Arc::new(mbadct))), "GET");
        assert!(r_badct.starts_with("HTTP/1.1 500 Internal Server Error\r\n"));

        // Real loopback server test
        let probe = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let src = format!(
            r#"
            fn handle(req: Map<Str, Str>) -> Map<Str, Str> {{
                let path = req["path"] ?? "/"
                if path == "/reset" {{
                    return #{{"status": "205", "body": "should_not_appear"}}
                }}
                if path == "/nocontent" {{
                    return #{{"status": "204", "body": "nope"}}
                }}
                return #{{"body": "hello"}}
            }}
            fn main() {{
                let _ = http_serve({port}, handle)
            }}
        "#
        );
        let (prog, diags) = parse(&src);
        assert!(diags.is_empty());
        let compiled = compile(&prog);
        std::thread::spawn(move || {
            let mut vm = Vm::new();
            let mut sink = Vec::new();
            let _ = vm.run(compiled, &mut sink);
        });

        let send_raw = |req: &str| -> String {
            for _ in 0..30 {
                if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
                    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    s.write_all(req.as_bytes()).unwrap();
                    let mut buf = String::new();
                    s.read_to_string(&mut buf).unwrap();
                    return buf;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("failed to connect to loopback test server on port {port}");
        };

        let head_resp = send_raw("HEAD / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        let (head_hdr, head_body) = head_resp.split_once("\r\n\r\n").unwrap();
        assert!(head_hdr.starts_with("HTTP/1.1 200 OK"), "{head_hdr}");
        assert!(head_hdr.contains("Content-Length: 5"), "{head_hdr}");
        assert_eq!(head_body, "", "HEAD response must have empty body");

        let reset_resp =
            send_raw("GET /reset HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        let (reset_hdr, reset_body) = reset_resp.split_once("\r\n\r\n").unwrap();
        assert!(reset_hdr.starts_with("HTTP/1.1 205 Reset Content"), "{reset_hdr}");
        assert!(reset_hdr.contains("Content-Length: 0"), "{reset_hdr}");
        assert_eq!(reset_body, "", "205 response must have empty body");

        let get_resp = send_raw("GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        let (get_hdr, get_body) = get_resp.split_once("\r\n\r\n").unwrap();
        assert!(get_hdr.starts_with("HTTP/1.1 200 OK"), "{get_hdr}");
        assert_eq!(get_body, "hello");
    }

    #[test]
    fn alpha6_as_extractors_parse_numeric_is_finite_exit_and_eprintln() {
        let out = run_and_capture(
            r#"
            fn check_json() -> Int!Str {
                let raw = json_parse('{"units": 7, "bad": "three", "items": [1, 2], "ok": true, "ratio": 2.5}')?
                let obj = as_map(raw)?
                let u = as_int(obj["units"] ?? None)?
                let items = as_list(obj["items"] ?? None)?
                let ok = as_bool(obj["ok"] ?? None)?
                let ratio = as_float(obj["ratio"] ?? None)?
                let bad_err = match as_int(obj["bad"] ?? None) {
                    Ok(_) => "unexpected",
                    Err(msg) => msg,
                }
                let coerce_err = match as_int(42.0) {
                    Ok(_) => "unexpected",
                    Err(msg) => msg,
                }
                let float_coerce_err = match as_float(42) {
                    Ok(_) => "unexpected",
                    Err(msg) => msg,
                }
                let str_coerce_err = match as_str(42) {
                    Ok(_) => "unexpected",
                    Err(msg) => msg,
                }
                println("{u}|{len(items)}|{ok}|{ratio}")
                println("{bad_err}|{coerce_err}|{float_coerce_err}|{str_coerce_err}")
                return Ok(u)
            }
            fn main() {
                let _ = check_json()
                println(parse_int("  -42 "))
                println(parse_int("-9223372036854775808"))
                println(parse_int("9223372036854775808"))
                println(parse_int("3.5"))
                println(parse_int(""))
                println(parse_float(" 3.5e2 "))
                println(parse_float("-0.0"))
                println(parse_float("NaN"))
                println(parse_float("Infinity"))
                println(parse_float("1e400"))
                println("{is_finite(1.5)}|{is_finite(-0.0)}|{is_finite(1.0 / 0.0)}|{is_finite(0.0 / 0.0)}")
            }
        "#,
        );
        assert_eq!(
            out,
            concat!(
                "7|2|true|2.5\n",
                "expected Int, found Str|expected Int, found Float|expected Float, found Int|expected Str, found Int\n",
                "Ok(-42)\n",
                "Ok(-9223372036854775808)\n",
                "Err(cannot parse `9223372036854775808` as Int)\n",
                "Err(cannot parse `3.5` as Int)\n",
                "Err(cannot parse `` as Int)\n",
                "Ok(350.0)\n",
                "Ok(-0.0)\n",
                "Err(cannot parse `NaN` as finite Float)\n",
                "Err(cannot parse `Infinity` as finite Float)\n",
                "Err(cannot parse `1e400` as finite Float)\n",
                "true|true|false|false\n",
            )
        );

        // eprintln capture + exit(code) structured exit + out-of-range exit + worker exit rejection
        let (prog, diags) = parse(
            r#"
            fn main() {
                println("to_stdout")
                eprintln("to_stderr")
                eprintln()
                exit(42)
                println("unreachable")
            }
        "#,
        );
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        vm.enable_stderr_capture();
        let mut out_buf = Vec::new();
        let outcome = vm.run(compile(&prog), &mut out_buf).expect("clean exit");
        assert_eq!(outcome, VmOutcome::Exit(42));
        assert_eq!(String::from_utf8(out_buf).unwrap(), "to_stdout\n");
        assert_eq!(vm.take_captured_stderr(), "to_stderr\n\n");

        // Out-of-range exit code rejected
        let (p_oor, _) = parse("fn main() { exit(300) }");
        let mut vm_oor = Vm::new();
        let mut b = Vec::new();
        let err_oor = vm_oor.run(compile(&p_oor), &mut b).unwrap_err();
        assert!(err_oor.message.contains("0..=255"), "{}", err_oor.message);

        // Worker cannot call exit()
        let (p_w, _) = parse("fn main() { let t = spawn { exit(1) }\n join(t) }");
        let mut vm_w = Vm::new();
        let mut bw = Vec::new();
        let err_w = vm_w.run(compile(&p_w), &mut bw).unwrap_err();
        assert!(
            err_w.message.contains("cannot be called inside a spawned task"),
            "{}",
            err_w.message
        );
    }

    #[test]
    fn worker_runtime_error_preserves_originating_worker_span() {
        let src = r#"fn main() {
    let worker = spawn {
        let ch: Channel<Int> = channel()
        close(ch)
        send(ch, 33)
        return 9
    }
    println(join(worker))
}
"#;
        let (prog, diags) = parse(src);
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut buf = Vec::new();
        let err = vm.run(compile(&prog), &mut buf).unwrap_err();
        assert!(err.message.contains("closed channel"), "{}", err.message);
        let send_offset = src.find("send(ch, 33)").unwrap();
        let join_offset = src.find("join(worker)").unwrap();
        assert_eq!(
            err.span.start, send_offset,
            "expected span at send(ch, 33) ({send_offset}), not join ({join_offset}), got {:?}",
            err.span
        );
    }

    #[test]
    fn exit_in_hof_callbacks_stops_immediately_first_status_wins() {
        // map: exact issue #1 reproduction
        let map_src = r#"
fn main() {
    let values = map([1, 2, 3], (n: Int) => {
        println("map={n}")
        exit(n + 10)
        return n
    })
    println(values)
}
"#;
        let (prog, diags) = parse(map_src);
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut out = Vec::new();
        let outcome = vm.run(compile(&prog), &mut out).expect("clean exit");
        assert_eq!(outcome, VmOutcome::Exit(11));
        assert_eq!(String::from_utf8(out).unwrap(), "map=1\n");

        // reduce: stops immediately on first exit, no subsequent callback or type error
        let reduce_src = r#"
fn main() {
    let total = reduce([1, 2, 3], 0, (acc: Int, n: Int) => {
        println("reduce={n}")
        if n == 2 { exit(22) }
        return acc + n
    })
    println(total)
}
"#;
        let (prog, diags) = parse(reduce_src);
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut out = Vec::new();
        let outcome = vm.run(compile(&prog), &mut out).expect("clean exit");
        assert_eq!(outcome, VmOutcome::Exit(22));
        assert_eq!(String::from_utf8(out).unwrap(), "reduce=1\nreduce=2\n");

        // filter: stops cleanly with Exit(33) — NOT a bogus Bool type error
        let filter_src = r#"
fn main() {
    let kept = filter([1, 2, 3], (n: Int) => {
        println("filter={n}")
        exit(33)
        return true
    })
    println(kept)
}
"#;
        let (prog, diags) = parse(filter_src);
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut out = Vec::new();
        let outcome = vm.run(compile(&prog), &mut out).expect("clean exit");
        assert_eq!(outcome, VmOutcome::Exit(33));
        assert_eq!(String::from_utf8(out).unwrap(), "filter=1\n");

        // Nested HOF + closure + recursion + pending outer operands
        let nested_src = r#"
fn boom(n: Int) -> Int {
    if n > 0 { return 1 + boom(n - 1) }
    println("deep")
    exit(44)
    return 0
}
fn main() {
    let offset = 100
    let x = offset + len(map([1, 2], (a: Int) => {
        return reduce([10, 20], a, (acc: Int, b: Int) => {
            println("inner={a}:{b}")
            return acc + boom(2)
        })
    }))
    println(x)
}
"#;
        let (prog, diags) = parse(nested_src);
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut out = Vec::new();
        let outcome = vm.run(compile(&prog), &mut out).expect("clean exit");
        assert_eq!(outcome, VmOutcome::Exit(44));
        assert_eq!(String::from_utf8(out).unwrap(), "inner=1:10\ndeep\n");

        // Direct native callback: map([17, 18], exit) stops on first element with Exit(17)
        let direct_native_src = r#"
fn main() {
    map([17, 18], exit)
    println("after")
}
"#;
        let (prog, diags) = parse(direct_native_src);
        assert!(diags.is_empty());
        let mut vm = Vm::new();
        let mut out = Vec::new();
        let outcome = vm.run(compile(&prog), &mut out).expect("clean exit");
        assert_eq!(outcome, VmOutcome::Exit(17));
        assert_eq!(String::from_utf8(out).unwrap(), "");

        // Embedded VM remains reusable and operand stack stays clean after Exit
        let (prog2, diags2) = parse("println(1 + 2)");
        assert!(diags2.is_empty());
        let mut out2 = Vec::new();
        let outcome2 = vm.run(compile(&prog2), &mut out2).expect("reusable vm");
        assert!(matches!(outcome2, VmOutcome::Value(_)));
        assert_eq!(String::from_utf8(out2).unwrap(), "3\n");
    }

    #[test]
    fn json_float_roundtrip_bit_exact_and_numeric_boundaries() {
        use crate::stdlib::{json_to_ochre, ochre_to_json};

        let rt_float = |f: f64| -> Value {
            let s = ochre_to_json(&Value::Float(f)).to_string();
            let parsed: serde_json::Value = serde_json::from_str(&s).expect("valid JSON");
            json_to_ochre(parsed)
        };

        // 1. Chet's exact reproduction: 0.11813951010973563
        let exact = "0.11813951010973563".parse::<f64>().unwrap();
        match rt_float(exact) {
            Value::Float(after) => assert_eq!(after.to_bits(), exact.to_bits()),
            other => panic!("expected Float, got {other:?}"),
        }

        // 2. Deterministic 1,500-value [0, 1) corpus + special boundary values
        let mut specials: Vec<f64> = vec![
            0.0,
            -0.0,
            1.0,
            -1.0,
            42.0,
            0.1,
            0.2,
            0.3,
            f64::MIN_POSITIVE,
            -f64::MIN_POSITIVE,
            f64::from_bits(1),                  // smallest positive subnormal (5e-324)
            f64::from_bits(1 | (1u64 << 63)),   // smallest negative subnormal (-5e-324)
            f64::MAX,
            f64::MIN,
            1e-308,
            1e308,
            2.225073858507201e-308,             // largest subnormal
            9007199254740991.0,                 // 2^53 - 1
            9007199254740992.0,                 // 2^53
        ];
        // Near-halfway rounding cases & 1,500 deterministic [0, 1) samples
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..1500 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let frac = ((seed >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
            specials.push(frac);
            specials.push(-frac);
        }
        for f in specials {
            match rt_float(f) {
                Value::Float(after) => assert_eq!(
                    after.to_bits(),
                    f.to_bits(),
                    "bit-exact JSON round-trip mismatch for {f:?} (serialized={})",
                    ochre_to_json(&Value::Float(f))
                ),
                other => panic!("expected Float for {f:?}, got {other:?}"),
            }
        }

        // 3. Integral-valued float (1.0) and signed zero (-0.0) stay Float (not Int)
        assert_eq!(ochre_to_json(&Value::Float(1.0)).to_string(), "1.0");
        assert_eq!(ochre_to_json(&Value::Float(-0.0)).to_string(), "-0.0");
        match rt_float(-0.0) {
            Value::Float(z) => assert!(z.is_sign_negative() && z == 0.0),
            other => panic!("expected Float(-0.0), got {other:?}"),
        }

        // 4. Nested arrays & objects preserve exact Float bits
        let nested_src = r#"
fn main() {
    let f = parse_float("0.11813951010973563") ?? 0.0
    let payload = #{"nums": [f, -0.0, 1.0], "nested": #{"v": f}}
    let raw = json_stringify(payload)
    let back = as_map(json_parse(raw) ?? None) ?? #{}
    let nums = as_list(back["nums"] ?? None) ?? []
    let n0 = as_float(nums[0]) ?? 0.0
    let inner = as_map(back["nested"] ?? None) ?? #{}
    let nv = as_float(inner["v"] ?? None) ?? 0.0
    println(f == n0)
    println(f == nv)
}
"#;
        assert_eq!(run_and_capture(nested_src), "true\ntrue\n");

        // 5. Non-finite floats serialize to JSON null (explicitly documented lossy behavior)
        assert_eq!(ochre_to_json(&Value::Float(f64::NAN)), serde_json::Value::Null);
        assert_eq!(ochre_to_json(&Value::Float(f64::INFINITY)), serde_json::Value::Null);
        assert_eq!(ochre_to_json(&Value::Float(f64::NEG_INFINITY)), serde_json::Value::Null);

        // 6. Overflowing external JSON numbers return Err rather than silent Inf
        assert!(serde_json::from_str::<serde_json::Value>("1e400").is_err());
        assert!(serde_json::from_str::<serde_json::Value>("-1e400").is_err());

        // 7. i64 boundaries retain Int; wider integers fall back to Float
        assert_eq!(
            json_to_ochre(serde_json::from_str("9223372036854775807").unwrap()),
            Value::Int(i64::MAX)
        );
        assert_eq!(
            json_to_ochre(serde_json::from_str("-9223372036854775808").unwrap()),
            Value::Int(i64::MIN)
        );
        assert!(matches!(
            json_to_ochre(serde_json::from_str("9223372036854775808").unwrap()),
            Value::Float(_)
        ));
    }

    #[test]
    fn independent_exec_contexts_do_not_cancel_each_other() {
        let src_a = r#"
            fn main() {
                let ch: Channel<Int> = channel()
                let _t = spawn { let _ = recv(ch) }
            }
        "#;
        let src_b = r#"
            fn main() {
                let t = spawn {
                    sleep(40)
                    99
                }
                println(join(t))
            }
        "#;
        let (prog_a, d_a) = parse(src_a);
        assert!(d_a.is_empty());
        let (prog_b, d_b) = parse(src_b);
        assert!(d_b.is_empty());

        let comp_a = compile(&prog_a);
        let comp_b = compile(&prog_b);

        let mut vm_a = Vm::new();
        let mut vm_b = Vm::new();

        let h_b = std::thread::spawn(move || {
            let mut out = Vec::new();
            vm_b.run(comp_b, &mut out).expect("vm_b should succeed");
            let report = vm_b.teardown_tasks(std::time::Duration::from_secs(2));
            assert_eq!(report.unjoined_count, 0);
            assert_eq!(report.still_running, 0);
            String::from_utf8(out).unwrap()
        });

        let mut out_a = Vec::new();
        vm_a.run(comp_a, &mut out_a).expect("vm_a should run");
        let report_a = vm_a.teardown_tasks(std::time::Duration::from_secs(2));
        assert_eq!(report_a.unjoined_count, 1);
        assert_eq!(report_a.still_running, 0);

        let out_b = h_b.join().expect("vm_b thread should finish");
        assert_eq!(out_b.trim(), "99");
    }

    #[test]
    fn issue_18_void_functions_and_closures_never_expose_non_void_values() {
        let src = r#"
            fn calculate() => 42
            fn process() -> Void {
                calculate()
            }
            fn implicit_void() {
                calculate()
            }
            fn early(flag: Bool) -> Void {
                if flag {
                    return
                }
                calculate()
            }
            struct Boxed { v: Int }
            impl Boxed {
                fn get(self) => self.v
                fn touch(self) -> Void {
                    self.get()
                }
            }
            fn main() {
                say(type_of(process()))
                say(type_of(implicit_void()))
                say(type_of(early(true)))
                say(type_of(early(false)))
                let b = Boxed { v: 7 }
                say(type_of(b.touch()))
                let cv = (x: Int) -> Void => { calculate() }
                say(type_of(cv(1)))
                let ci = (x: Int) => { x + 1 }
                say(ci(41))
            }
        "#;
        let out = run_and_capture(src);
        assert_eq!(out, "Void\nVoid\nVoid\nVoid\nVoid\nVoid\n42\n");
    }

    #[test]
    fn phase4_nested_struct_literals_split_empty_and_float_total_order() {
        // 1. Nested struct literals in match/if/while/for headers + formatter roundtrip
        let nested = r#"
struct Item { n: Int }
fn wrap(item: Item) -> Item? => Some(item)
fn unwrap_n(xs: List<Item>) -> Int => xs[0].n
fn main() {
    match wrap(Item { n: 1 }) {
        Some(item) => say(item.n),
        None => say(0),
    }
    if (Item { n: 2 }).n == 2 {
        say(2)
    }
    if unwrap_n([Item { n: 3 }]) == 3 {
        say(3)
    }
    match Some(Item { n: 4 }) {
        Some(it) => say(it.n),
        None => say(0),
    }
}
"#;
        let formatted = ochre_syntax::format_source(nested).unwrap();
        assert_eq!(run_and_capture(&formatted), "1\n2\n3\n4\n");

        // 2. Empty delimiter split: Unicode scalar values, no artificial empty ends
        let split_src = r#"
say("abc".split(""))
say(split("abc", ""))
say("".split(""))
say(split("", ""))
say("aé🚀".split("").len())
say("e\u{0301}".split("").len())
"#;
        // Note: Ochre string escapes may not include \u{...}, use literal UTF-8 combining mark
        let _ = split_src;
        let split_utf8 = "say(\"abc\".split(\"\"))\nsay(split(\"abc\", \"\"))\nsay(\"\".split(\"\"))\nsay(split(\"\", \"\"))\nsay(\"aé🚀\".split(\"\"))\nsay(\"e\u{0301}\".split(\"\").len())\n";
        assert_eq!(
            run_and_capture(split_utf8),
            "[a, b, c]\n[a, b, c]\n[]\n[]\n[a, é, 🚀]\n2\n"
        );

        // 3. Deterministic IEEE 754 total_cmp for Float sort/min/max without changing ordinary < / ==
        let nan_src = r#"
let nan = 0.0 / 0.0
let pinf = 1.0 / 0.0
let ninf = -1.0 / 0.0
let finite = [1.0, 0.0, -0.0, -2.5, pinf, ninf]
let sf = finite.sort()
say(sf[0] == ninf)
say(sf[1] == -2.5)
say(1.0 / sf[2] == ninf)
say(1.0 / sf[3] == pinf)
say(sf[4] == 1.0)
say(sf[5] == pinf)
say((finite.min() ?? 0.0) == ninf)
say((finite.max() ?? 0.0) == pinf)
// Sorting with NaN is deterministic (repeated sorts match) and places NaN at an extreme
let with_nan = [nan, 1.0, -2.5, 0.0]
let s1 = with_nan.sort()
let s2 = with_nan.sort()
say(s1.len() == 4)
say(!is_finite(s1[0]) || !is_finite(s1[3]))
say((!is_finite(s1[0])) == (!is_finite(s2[0])))
say(nan == nan)
say(-0.0 == 0.0)
"#;
        assert_eq!(
            run_and_capture(nan_src),
            "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\n"
        );
    }
}
