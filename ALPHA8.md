# Writing Ochre in alpha.8

This guide covers the development branch. The installed alpha.7 CLI and published playground still use the previous syntax. Build the preview from the repository root and try the [team workload](examples/alpha8.och).

```sh
cargo build --release -p ochre-cli
./target/release/ochre build-info
./target/release/ochre examples/alpha8.och
./target/release/ochre test examples/alpha8.och
```

## Write a line

```ochre
let name = "Ama"
say("Hello, {name}!")
```

This prints `Hello, Ama!` followed by a newline. Scripts can start at the top of the file. If you also define `fn main()`, Ochre runs it after the top-level statements.

| Call | Output |
| --- | --- |
| `say("Hi")` | Hi followed by a newline |
| `println("Hi")` | The same line, also works on alpha.7 |
| `print("Hi")` | Hi without a newline |
| `eprintln("Hi")` | Hi followed by a newline on standard error |

Use `say("")` for a blank line. Existing functions and local bindings named `say` take precedence. You can still call `println` inside your own `say`.

## Name a calculation

```ochre
fn double(n: Int) => n * 2
fn greet(name: Str) => "Hi, {name}!"

say(double(6))
say(greet("Ama"))
```

The expression after `=>` supplies the result. The compiler infers the return type. Keep the parameter types. A recursive function needs an explicit return type, as in `fn factorial(n: Int) -> Int => if n <= 1 { 1 } else { n * factorial(n - 1) }`. An annotation can also break a long chain of forward references. Ordinary functions with braces keep their alpha.7 rules.

## Work with a list

```ochre
let weekly_hours = [10, 12, 15]
let total = weekly_hours
    .filter(hours => hours >= 12)
    .map(hours => hours * 2)
    .sum()

say(total)
```

This prints `54`. A dot at the start of a line continues the preceding expression. Keep parentheses around typed or multiple callback parameters, such as `(n: Int) => n * 2` or `(acc, n) => acc + n`. Existing calls such as `map(weekly_hours, (n) => n * 2)` still work.

| Methods | Behavior |
| --- | --- |
| `len()`, `is_empty()`, `contains(value)` | Query a list, string or map. Maps check keys. |
| `first()`, `last()`, `find(predicate)` | Return an optional value. Use `weekly_hours.first() ?? 0` for a default. |
| `min()`, `max()` | Return an optional minimum or maximum for Int, Float or Str. |
| `sum()` | Sum Int or Float values. A typed empty list gives zero of the same type. Integer addition wraps like ordinary Ochre addition. |
| `sort()`, `reverse()`, `unique()`, `push(value)` | Return a new list. Sorting accepts Int, Float or Str. Unique keeps the first occurrence. |
| `map(callback)`, `filter(predicate)` | Return a transformed or filtered list. Each step produces a list. |
| `any(predicate)`, `all(predicate)` | Stop when the answer is known. On an empty list they return false and true respectively. |
| `reduce(initial, callback)` | Combine elements from left to right using the accumulator and current element. |

## Clean up text

```ochre
let label = "  Team Lead  ".trim().lower()
say(label.replace("team", "project"))
say(label.split(" "))
```

Output is `project lead` and then `[team, lead]`. Strings also support `upper()`, `contains(text)`, `is_empty()` and `len()`. Length counts Unicode scalar values. String operations leave the original intact.

## Give fields defaults and number a list

```ochre
struct Member {
    name: String,
    role: String = "Member",
}

let team = [
    Member { name: "Ama", role: "Lead" },
    Member { name: "Kofi" }
]

for index, person in team {
    say("{index + 1}. {person.name} · {person.role}")
}
```

This prints `1. Ama · Lead` and `2. Kofi · Member`. The explicit role wins. The compiler still requires a name.

- `String` and `Str` describe the same type. Existing declarations of a struct or enum called `String` take precedence. Runtime `type_of` still returns `"Str"` for text.
- Defaults accept literals, negative numbers, lists, maps, `None`, `Some`, `Ok` and `Err` containing literal data. Each instance can change its own collections independently. Supply calculated fields at the point of construction.
- `for index, value in items` gives you a zero-based Int position and the value. Both bindings are immutable and scoped to the loop. For `5..8`, positions are 0, 1, 2 and values are 5, 6, 7. The existing `for value in items` form still works.
- Native builds support the string alias and indexed ranges. Use the VM or development WASM for lists and structs.

## Build a record and test it

```ochre
struct User { name: Str }

fn user(name: Str) => User { name }

test "keeps the supplied name" {
    assert(user("Ama").name == "Ama")
}
```

`User { name }` reads the nearest binding named `name`. The explicit spelling `User { name: name }` works on both versions. You can mix short and explicit fields.

Run `ochre test file.och` to discover named blocks and legacy `fn test_*()` functions declared in that file. Names must be unique within the file. Use a literal label and an explicit assertion. For `assert(actual == expected)`, the VM reports both values on failure. Normal script execution skips named tests.

## Compatibility and targets

Use the VM for the full example. The development WASM runtime supports the new expressions and methods. The test runner is a CLI feature. Native builds support `say` and expression functions within the existing primitive subset. Collection methods, string methods and structs remain VM features. Projects targeting the published alpha.7 tools should keep the older spellings until they upgrade.

## Fix an assignment

If you type `conut = 3` after declaring `var count = 2`, Ochre suggests `count`. If you meant to create a new variable, declare it with `var`. Try **Fix a typo** in the preview playground.

## Save a roster

The preview playground keeps files in memory for one run. The CLI uses real UTF-8 files relative to the working directory. Try this in an empty directory because `write_file` replaces any existing file of the same name.

```ochre runnable {"stdout":"1. Ama\n2. Kofi\n"}
write_file("roster-demo.txt", "Ama\n")
append_file("roster-demo.txt", "Kofi\n")
match read_lines("roster-demo.txt") {
    Ok(names) => {
        for index, name in names {
            say("{index + 1}. {name}")
        }
    },
    Err(message) => say(message),
}
```

`append_file` creates a missing file and adds exactly the text you pass, including any newline you supply. Both writes return `Void!String`. This short example checks only the read. In a real script, match each write result and stop on `Err` before continuing. `read_lines` returns `List<String>!String`, removes LF and CRLF endings and preserves blank lines. Use `read_file` for the full text.

## Import a module

Run the remaining examples with the preview CLI. The playground runs a single source file. In a new directory, save this helper as `team.och`.

```ochre check {}
fn member_count() => 3
```

Save the caller as `main.och` and run `ochre main.och`. Imports are relative to the importing file. An exact file named `team` wins over `team.och`. Explicit `import "team.och"` still works.

```ochre cli {"files":{"team.och":"fn member_count() => 3\n"},"stdout":"3\n"}
import "team"
say(member_count())
```

## Use a local package

Create `ochre.toml` next to those two files. In a project made with `ochre init`, keep the existing entry and put the dependency under the existing dependencies heading.

```toml
[package]
name = "roster"
version = "0.1.0"
entry = "main.och"

[dependencies]
people = { path = "team.och" }
```

Replace the caller with this version. The alias selects a file or a directory containing its own manifest and entry. Dependency paths start at the manifest directory. Imported names share one scope. A literal file called `@people` still takes priority.

```ochre cli {"files":{"ochre.toml":"[package]\nentry='main.och'\n[dependencies]\npeople={path='team.och'}\n","team.och":"fn member_count() => 3\n"},"stdout":"3\n"}
import "@people"
say(member_count())
```

From the project directory, run these commands in order.

```sh
ochre deps
ochre check
ochre run
```

The first lists and validates direct dependency paths. The next two check and run the nearest manifest’s entry. You should see `3`. Edit the dependency table to add or remove local paths. Existing commands such as `ochre run main.och` still work without a manifest.
## Compare the same program

In alpha.7 you might write this.

```ochre runnable {"stdout":"Hello, Ama!\n"}
fn greet(name: Str) -> Str {
    return "Hello, {name}!"
}
println(greet("Ama"))
```

Here is the recommended alpha.8 form.

```ochre runnable {"stdout":"Hello, Ama!\n"}
fn greet(name: String) => "Hello, {name}!"
say(greet("Ama"))
```

Use braces for longer functions. A project that defines its own `say` or type named `String` keeps that meaning. Keep `println` or `Str` in those scopes. Diagnostics and `type_of` still use `Str`.

## Upgrade one feature at a time

| Earlier form | Recommended in alpha.8 |
| --- | --- |
| `trim(name)` | `name.trim()` |
| `map(ids, (n) => n + 1)` | `ids.map(n => n + 1)` |
| `Member { name: name }` | `Member { name }` |
| Repeated role values | Declare `role: String = "Member"` once |
| Manual position counter | `for index, value in items` starting at zero |
| `fn test_names() { ... }` | `test "names are unique" { ... }` |
| `import "team.och"` | `import "team"` when no literal file shadows it |


## Remote packages

## Edition 2026 packages in alpha.8

Run `ochre init roster` and enter `roster`. New projects set `edition = "2026"` under `[package]`. In `src/team.och`, write `export fn size() => 3`. In `src/main.och`, choose a namespace or import just the names you use.

```ochre cli {"filename":"src/main.och","files":{"ochre.toml":"[package]\nedition='2026'\nentry='src/main.och'\n","src/team.och":"export fn size() => 3\n"},"stdout":"3\n"}
import "team"
say(team.size())
```

```ochre cli {"filename":"src/main.och","files":{"ochre.toml":"[package]\nedition='2026'\nentry='src/main.och'\n","src/team.och":"export fn size() => 3\n"},"stdout":"3\n"}
from "team" import size
say(size())
```

Use `import "team" as staff` to call `staff.size()`. Functions, structs and enums are private until exported. To migrate an alpha.7 project, mark its public declarations with `export`, switch callers to qualified or selective imports, set the edition and run `ochre check`. Projects without an edition keep merged imports.

## Install an official package

[slug](https://packages.ochrelang.org/package/slug) turns a title into a short URL segment. You can install it without an account. Start in a fresh directory with the alpha.8 CLI.

```sh
ochre init journal
cd journal
ochre add slug
```

Replace the contents of `src/main.och` with the following.

```ochre
import "@slug"

say(slug.make("Hello, Ochre 8!"))
say(slug.is_valid("hello-ochre-8"))
```

Run `ochre run`. The first line prints `hello-ochre-8` and the second prints `true`.

The package keeps ASCII letters and digits, converts letters to lowercase and joins words with a hyphen. A title with no ASCII letters or digits produces an empty string. Check for empty results and duplicates before saving URLs.

For a shorter call, use `from "@slug" import make` and call `make("Hello, Ochre 8!")`. If a project already uses the name `slug`, install with `ochre add slug --as urls --version '^1'` and call `urls.make` after `import "@urls"`. The version range `^1` accepts compatible 1.x releases.

Ochre chooses one compatible version per package across all dependency paths. If two packages require incompatible major versions, update their requirements or choose compatible releases. Aliases resolve naming conflicts only. Commit `ochre.lock` and ignore `.ochre/`. Review changes after updating. Cached locked builds can run offline. Withdrawn versions remain available to existing locks and are skipped during fresh resolution.

## Publish your library

Sign in with GitHub on the registry, request manual approval and create a CLI token in your dashboard. Use your GitHub scope for the package name. Short names are reserved for official packages. For example, in a separate library project, use this manifest and export your API from `src/main.och`.

```toml
[package]
edition = "2026"
name = "elorm/team"
version = "1.0.0"
entry = "src/main.och"
# Optional extra files
include = ["assets/"]
```

Run `ochre publish --dry-run` and review the file list for secrets. The archive includes the entry, Ochre sources in src, README.md, license and changelog files when present. Run `ochre login` with your token on standard input, then `ochre publish`. Releases are immutable. To withdraw a broken release, run `ochre yank elorm/team@1.0.0` and publish a corrected version with a higher number.

## Legacy single-file dependencies

For an existing project without an edition, add the following under the dependencies heading. Replace the URL with a directory you trust.

```toml
[dependencies]
people = { registry = "https://example.org/packages/people", version = "^1.2" }
```

In `src/main.och`, use `import "@people"` and call functions declared by the module. For example, use `say(member_count())` if it defines that function. To develop locally, replace the dependency line with `people = { path = "lib/people.och" }`.

## Install once and reuse

- `ochre deps` installs all direct dependencies without executing their code. The CLI also installs imported modules automatically during checking and running. The editor reads the cache offline.
- The first install uses curl to fetch the package’s HTTPS `index.toml`. Ochre chooses the highest compatible semantic version. For example, `^1.2` accepts 1.9.0 and excludes 2.0.0. Use `=1.2.3` for an exact pin.
- Ochre checks the module’s SHA-256 before caching it under `.ochre/packages`. Commit `ochre.lock` with your manifest. Ignore `.ochre/`. Compatible pins work offline while cached. A missing file is downloaded at its locked version.
- Run `ochre deps --update` to refresh direct dependencies. Review the lockfile diff and run tests before committing. If a checksum fails, inspect the source and cache before retrying. A checksum from a registry does not establish the author's identity.

## Host a module

Serve a self-contained UTF-8 file called `1.2.3.och` and an `index.toml` alongside it. Compute the actual digest with `sha256sum 1.2.3.och` and substitute the 64 hexadecimal characters below.

```toml
[versions]
"1.2.3" = "replace-with-sha256"
```

Use a direct HTTPS endpoint without redirects. The downloader requests at most 4 MiB per file and allows 20 seconds per request. Remote dependencies are single files. This legacy format has no transitive dependencies. Local project directories remain supported.
