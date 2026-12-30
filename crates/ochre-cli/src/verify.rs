use crate::{check_output::encode, load_for_analysis, targets::Target, CheckOutput};
use ochre_project::Project;
use ochre_syntax::{ast::Program, format_program_with_comments, parse_with_comments};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::Instant,
};

#[derive(clap::Args)]
pub struct Verify {
    /// One source file, or a project directory
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Check one or more targets (default vm)
    #[arg(long, value_enum, value_delimiter = ',', default_value = "vm")]
    target: Vec<Target>,
    /// Do not execute test files or their top-level code
    #[arg(long)]
    no_tests: bool,
    /// Emit one versioned report
    #[arg(long)]
    json: bool,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Status {
    Pass,
    Fail,
    Skip,
    Unsupported,
}
use Status::*;

#[derive(Serialize)]
struct Step {
    name: String,
    status: Status,
    duration_ms: f64,
    message: String,
    diagnostics: Vec<Value>,
}

#[derive(Default)]
struct Report(Vec<Step>);
impl Report {
    fn add(
        &mut self,
        name: &str,
        status: Status,
        start: Instant,
        message: impl Into<String>,
        diagnostics: Vec<Value>,
    ) {
        self.0.push(Step {
            name: name.into(),
            status,
            duration_ms: start.elapsed().as_secs_f64() * 1000.,
            message: message.into(),
            diagnostics,
        });
    }
    fn skip(&mut self, name: &str, why: &str) {
        self.add(name, Skip, Instant::now(), why, vec![])
    }
    fn ok(&self) -> bool {
        self.0.iter().all(|s| matches!(s.status, Pass | Skip))
    }
}

// Avoid following directory symlinks and surface discovery errors to CI.
fn discover(dir: &Path, files: &mut BTreeSet<PathBuf>) -> std::io::Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() && !matches!(entry.file_name().to_str(), Some("target" | ".ochre")) {
            discover(&path, files)?;
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "och") {
            files.insert(path);
        }
    }
    Ok(())
}

impl Verify {
    pub fn run(mut self) -> ExitCode {
        let mut seen = BTreeSet::new();
        self.target.retain(|t| seen.insert(t.name()));
        let mut report = Report::default();
        self.verify(&mut report);
        let ok = report.ok();
        if self.json {
            println!(
                "{}",
                json!({"schema_version":1,"compiler_version":env!("CARGO_PKG_VERSION"),"ok":ok,"checks":report.0})
            );
        } else {
            for s in report.0 {
                println!(
                    "{:?}  {} ({:.2} ms)  {}",
                    s.status, s.name, s.duration_ms, s.message
                );
                for d in s.diagnostics {
                    let loc = &d["location"];
                    if let Some(file) = loc["file"].as_str() {
                        print!("  {file}:{}:{} ", loc["line"], loc["column"]);
                    }
                    println!(
                        "[{}] {}",
                        d["code"].as_str().unwrap_or_default(),
                        d["message"].as_str().unwrap_or_default()
                    );
                    if let Some(help) = d["help"].as_str() {
                        println!("  help: {help}");
                    }
                }
            }
        }
        if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    fn verify(&self, r: &mut Report) {
        let start = Instant::now();
        let mut files = BTreeSet::new();
        let mut examples = BTreeSet::new();
        let entry = if self.path.is_dir() {
            let project = Project::find(&self.path).and_then(|p| Ok((p.entry()?, p)));
            let (entry, p) = match project {
                Ok(pair) => pair,
                Err(e) => {
                    r.add("project", Fail, start, e, vec![]);
                    r.skip("dependencies", "invalid project");
                    self.blocked(r);
                    return;
                }
            };
            r.add("project", Pass, start, entry.display().to_string(), vec![]);
            let start = Instant::now();
            match p.list_offline() {
                Ok(deps) if deps.is_empty() => r.skip("dependencies", "none declared"),
                Ok(deps) => r.add(
                    "dependencies",
                    Pass,
                    start,
                    format!("{} resolved offline", deps.len()),
                    vec![],
                ),
                Err(e) => r.add("dependencies", Fail, start, e, vec![]),
            }
            let discovery = Instant::now();
            for (dir, set) in [("src", &mut files), ("examples", &mut examples)] {
                if let Err(e) = discover(&p.root().join(dir), set) {
                    r.add("discovery", Fail, discovery, format!("{dir}: {e}"), vec![]);
                }
            }
            if let Err(e) = discover(&p.root().join("tests"), &mut files) {
                r.add("discovery", Fail, discovery, format!("tests: {e}"), vec![]);
            }
            entry
        } else {
            r.skip("project", "single file");
            r.skip("dependencies", "only imported dependencies are resolved");
            self.path.clone()
        };
        files.insert(entry.clone());
        let mut tests = vec![];
        let mut format_errors = vec![];
        let start = Instant::now();
        for path in files.iter().chain(&examples) {
            let src = match fs::read_to_string(path) {
                Ok(src) => src,
                Err(e) => {
                    format_errors.push(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            let (program, comments, errors) = parse_with_comments(&src);
            if !errors.is_empty() {
                format_errors.push(format!("{} has invalid syntax", path.display()));
                continue;
            }
            if format_program_with_comments(&src, &program, &comments) != src {
                format_errors.push(format!("{} needs formatting", path.display()));
            }
            if !self.no_tests && files.contains(path) && program.items.iter().any(crate::is_test) {
                tests.push(path);
            }
        }
        r.add(
            "format",
            if format_errors.is_empty() { Pass } else { Fail },
            start,
            format_errors.join("\n"),
            vec![],
        );
        self.analyze(&entry, false, r);
        if examples.is_empty() {
            r.skip("examples", "none selected")
        }
        for path in &examples {
            self.analyze(path, true, r);
        }
        if self.no_tests {
            r.skip("tests", "disabled by --no-tests")
        } else if r.0.iter().any(|s| s.status == Fail && s.name != "format") {
            r.skip("tests", "static checks failed")
        } else if tests.is_empty() {
            r.skip("tests", "none found")
        } else {
            for path in tests {
                let start = Instant::now();
                let out = std::env::current_exe().and_then(|exe| {
                    Command::new(exe)
                        .args(["test", "--offline", "--"])
                        .arg(path)
                        .output()
                });
                let (status, msg) = match out {
                    Ok(out) => (
                        if out.status.success() { Pass } else { Fail },
                        format!(
                            "{}\n{}{}",
                            path.display(),
                            String::from_utf8_lossy(&out.stdout),
                            String::from_utf8_lossy(&out.stderr)
                        ),
                    ),
                    Err(e) => (Fail, e.to_string()),
                };
                r.add("tests", status, start, msg.trim(), vec![]);
            }
        }
    }

    fn blocked(&self, r: &mut Report) {
        for name in ["format", "syntax", "types", "examples", "tests"] {
            r.skip(name, "missing project entry")
        }
        self.skip_targets(r, "missing project entry");
    }
    fn skip_targets(&self, r: &mut Report, why: &str) {
        for t in &self.target {
            r.skip(&format!("target:{}", t.name()), why)
        }
    }
    fn analyze(&self, path: &Path, example: bool, r: &mut Report) {
        let start = Instant::now();
        let diagnostics = RefCell::default();
        let label = path.display().to_string();
        let Ok((_, sources, modules)) =
            load_for_analysis(path, CheckOutput::Capture(&diagnostics), false, true)
        else {
            r.add(
                if example { "examples" } else { "syntax" },
                Fail,
                start,
                label,
                diagnostics.into_inner(),
            );
            if !example {
                r.skip("types", "loading failed");
                self.skip_targets(r, "loading failed");
            }
            return;
        };
        let syntax = modules.parse_errors.unwrap_or_default();
        if !example {
            r.add(
                "syntax",
                if syntax.is_empty() { Pass } else { Fail },
                start,
                &label,
                encode(&sources, &syntax, "E0102"),
            );
        }
        let types_start = if example { start } else { Instant::now() };
        let program = Program {
            items: modules.items,
        };
        let mut checker = ochre_types::TypeChecker::new();
        let mut errors = crate::independent_errors(checker.check_program(&program), &syntax);
        if example {
            errors.splice(..0, syntax.iter().cloned());
        } else if !syntax.is_empty() {
            if errors.is_empty() {
                r.skip("types", "syntax errors prevent full checking");
            } else {
                r.add(
                    "types",
                    Fail,
                    types_start,
                    &label,
                    encode(&sources, &errors, "E0200"),
                );
            }
            self.skip_targets(r, "syntax errors");
            return;
        }
        r.add(
            if example { "examples" } else { "types" },
            if errors.is_empty() { Pass } else { Fail },
            types_start,
            &label,
            encode(&sources, &errors, "E0200"),
        );
        if example {
            return;
        }
        if !errors.is_empty() {
            self.skip_targets(r, "type errors");
            return;
        }
        for t in &self.target {
            let start = Instant::now();
            let errors = t.check(&program, &checker, &modules.imports);
            r.add(
                &format!("target:{}", t.name()),
                if errors.is_empty() { Pass } else { Unsupported },
                start,
                &label,
                encode(&sources, &errors, "E0300"),
            );
        }
    }
}
