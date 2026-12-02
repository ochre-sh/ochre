pub mod bytecode;
pub mod compiler;
pub mod stdlib;
pub mod value;
pub mod vm;

pub use compiler::{compile, compile_for_test};
pub use value::Value;
pub use vm::Vm;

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
}
