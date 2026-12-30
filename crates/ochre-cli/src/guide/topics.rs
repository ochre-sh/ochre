use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Module {
    pub path: &'static str,
    pub source: &'static str,
}

#[derive(Serialize)]
pub(super) struct Topic {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<Module>,
    pub name: &'static str,
    pub summary: &'static str,
    pub detail: &'static str,
    pub example: &'static str,
    pub stdout: &'static str,
    pub functions: &'static [&'static str],
}

pub(super) const TOPICS: &[Topic] = &[
    Topic {
        module: None,
        name: "basics",
        summary: "Write a script, bind values and call functions",
        detail: "Save as main.och. Run ochre check main.och, then ochre run main.och.\nTop-level statements run before main(). Use let for immutable bindings and var for reassignment.\nAnnotate parameters. An expression body infers its result unless the function is recursive.",
        example: r#"fn double(n: Int) => n * 2
let name = "Ama"
var hours = 3
hours = double(hours)
say("{name} worked {hours} hours")"#,
        stdout: "Ama worked 6 hours\n",
        functions: &["say", "print", "eprintln"],
    },
    Topic {
        module: None,
        name: "types",
        summary: "Use records, explicit types and inferred values",
        detail: "Use Int, Float, Bool and Str (also spelled String). A struct groups named fields.\nA field can specify a default. A matching local name can initialize a field directly.\nUse T? for an optional value and T!E for a result that can fail with E.",
        example: r#"struct Member {
    name: Str,
    hours: Int = 0,
}
let name = "Ama"
let member = Member { name }
say(member.hours)"#,
        stdout: "0\n",
        functions: &["type_of", "str"],
    },
    Topic {
        module: None,
        name: "errors",
        summary: "Handle Option and Result with ?, ?? and match",
        detail: "Return Ok(value) or Err(reason) from a fallible function. Use ? to propagate a failure\ninside a compatible function. Use ?? only when a fallback makes sense. Use match to handle\ncases explicitly. For compiler diagnostics run ochre check --json main.och.",
        example: r#"fn next_id(text: Str) -> Int!Str {
    let id = parse_int(text)?
    return Ok(id + 1)
}
say(next_id("41") ?? 0)
say(next_id("oops") ?? 0)"#,
        stdout: "42\n0\n",
        functions: &["parse_int", "parse_float"],
    },
    Topic {
        module: None,
        name: "strings",
        summary: "Split, slice and reassemble text",
        detail: "split_once returns one part if the separator is absent and two otherwise. An empty separator matches at the start. slice counts Unicode scalars, clamps both bounds and excludes the end. Reversed ranges are empty. Prefix and suffix removal return Option<Str>. Use parts.join(separator) or join_strings(parts, separator).",
        example: r#"let parts = "/go/blue?q=what?now&format=json".split_once("?")
say(parts[0].slice(4, 8))
say(parts[1])
say(parts.join("?"))"#,
        stdout: "blue\nq=what?now&format=json\n/go/blue?q=what?now&format=json\n",
        functions: &["starts_with", "ends_with", "strip_prefix", "strip_suffix", "split", "split_once", "slice", "join_strings"],
    },
    Topic {
        module: None,
        name: "operators",
        summary: "Arithmetic, comparison, logic and fallbacks",
        detail: "Use + - * / % for numbers, + for string concatenation and == != < <= > >= for comparisons. Combine conditions with &&, || and !. Use ?? to supply a fallback and ? to propagate failure. See ochre guide arithmetic for division and ochre guide errors for Option and Result.",
        example: r#"let cost = 7 * 50
let capped = [cost, 300].min() ?? 0
say(capped)
say(capped > 0 && capped <= 300)"#,
        stdout: "300\ntrue\n",
        functions: &[],
    },
    Topic {
        module: None,
        name: "arithmetic",
        summary: "Integer division, remainder and rounding up",
        detail: "Int division with / truncates toward zero. Use % for the remainder. Use a nonzero divisor. For positive sizes and nonnegative counts, round up by adding one block when a remainder exists.",
        example: r#"fn blocks(count: Int, size: Int) -> Int {
    let whole = count / size
    if count % size == 0 {
        return whole
    }
    return whole + 1
}
say(-7 / 3)
say(7 % 3)
say(blocks(11, 5))"#,
        stdout: "-2\n1\n3\n",
        functions: &[],
    },
    Topic {
        module: None,
        name: "sets",
        summary: "Track membership and remove duplicates with a map",
        detail: "Use Map<Str, Bool> as a set of IDs. The empty map literal is #{}. Use contains to check for a key. Iterate the original list to keep first-seen order.",
        example: r#"var seen: Map<Str, Bool> = #{}
for id in ["b", "a", "b"] {
    if !seen.contains(id) {
        seen[id] = true
        say(id)
    }
}"#,
        stdout: "b\na\n",
        functions: &["contains", "keys"],
    },
    Topic {
        module: None,
        name: "collections",
        summary: "Transform lists and look up map entries",
        detail: "Lists and maps use copy-on-write values. Editing a copy preserves the original.\nChain methods with a leading dot. Use parentheses for callbacks with multiple parameters.",
        example: r#"let hours = [10, 12, 15]
let total = hours.filter(n => n >= 12).map(n => n * 2).sum()
let totals = #{"team": total}
say(totals["team"] ?? 0)"#,
        stdout: "54\n",
        functions: &["len", "push", "map", "filter", "reduce", "contains", "keys"],
    },
    Topic {
        module: None,
        name: "json",
        summary: "Parse JSON and extract typed fields",
        detail: "Single quotes keep JSON braces literal. json_parse returns a Result containing a dynamic value.\nCheck each layer separately. as_map and as_list check the container, not its contents.\nPropagate invalid data with ? or choose an explicit fallback.",
        example: r#"fn count(raw: Str) -> Int!Str {
    let data = json_parse(raw)?
    let fields = as_map(data)?
    return as_int(fields["count"] ?? None)
}
say(count('{"count":42}') ?? 0)"#,
        stdout: "42\n",
        functions: &["json_parse", "json_stringify", "as_map", "as_list", "as_int", "as_float", "as_str", "as_bool"],
    },
    Topic {
        module: None,
        name: "concurrency",
        summary: "Spawn tasks, join results and use channels",
        detail: "Use the CLI VM for tasks. spawn creates a task and join waits for its result.\nUse send and recv for typed messages. A closed, drained channel returns None.",
        example: r#"let task = spawn {
    return 6 * 7
}
say(join(task))"#,
        stdout: "42\n",
        functions: &["join", "channel", "send", "recv", "close", "sleep"],
    },
    Topic {
        module: Some(Module { path: "src/team.och", source: "export fn size() => 3" }),
        name: "packages",
        summary: "Create projects and import Edition 2026 modules",
        detail: "Run ochre init roster and enter roster. Save the two files below.\nRun ochre check followed by ochre run.\nImports resolve relative to the caller. Only exported declarations are visible across modules.\nFor a registry dependency, ochre add slug installs the package used by import \"@slug\".\nThe guide works offline. Fetching a new dependency may require network access.",
        example: "from \"team\" import size\nsay(size())",
        stdout: "3\n",
        functions: &[],
    },
    Topic {
        module: None,
        name: "targets",
        summary: "Choose the CLI VM, native compiler or browser playground",
        detail: "ochre run main.och uses the bytecode VM. Use it for files, process arguments and tasks.\nochre build main.och -o app compiles a subset to native code and needs a system linker.\nThe WebAssembly playground runs single-file examples without the CLI task runtime.\nA successful ochre check alone does not guarantee native or browser support.",
        example: "fn square(x: Int) -> Int { return x * x }\nsay(square(6))",
        stdout: "36\n",
        functions: &["args", "read_file", "write_file"],
    },
    Topic {
        module: None,
        name: "testing",
        summary: "Write named tests and run assertions",
        detail: "Save as main.och. Run ochre test main.och to execute named tests.\nA normal run executes the script and skips test bodies.",
        example: r#"fn double(n: Int) => n * 2
test "double a positive number" {
    assert(double(3) == 6)
}
say(double(3))"#,
        stdout: "6\n",
        functions: &["assert"],
    },
];
