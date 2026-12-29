use clap::{Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const SKILL: &str = include_str!("../skills/ochre/SKILL.md");
const VERSION: &str = "1.0.0";
const BEGIN: &str = "<!-- ochre-agent:start -->";
const END: &str = "<!-- ochre-agent:end -->";

#[derive(Subcommand)]
pub enum Agent {
    /// Print the portable SKILL.md without installing it
    Skill,
    /// Preview instructions in an existing directory. Pass --write to apply
    Init {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Select adapters, separated by commas or repeated
        #[arg(long, value_enum, value_delimiter = ',', conflicts_with = "all")]
        adapter: Vec<Adapter>,
        /// Include every adapter, including AGENTS.md
        #[arg(long)]
        all: bool,
        /// Create missing files and append instructions to AGENTS.md
        #[arg(long)]
        write: bool,
        /// Emit one versioned report with only the proposed additions
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Adapter {
    #[value(alias = "agents.md")]
    Agents,
    Codex,
    #[value(alias = "claude-code")]
    Claude,
    Cursor,
    #[value(alias = "github-copilot")]
    Copilot,
    Opencode,
}

impl Adapter {
    fn template(self) -> (&'static str, String) {
        let body = SKILL.split_once("\n---\n\n").expect("skill frontmatter").1;
        match self {
            Self::Agents => ("AGENTS.md", format!("{BEGIN}\n{body}{END}\n")),
            Self::Codex => (".agents/skills/ochre/SKILL.md", SKILL.into()),
            Self::Claude => (".claude/skills/ochre/SKILL.md", SKILL.into()),
            Self::Opencode => (".opencode/skills/ochre/SKILL.md", SKILL.into()),
            Self::Cursor => (
                ".cursor/rules/ochre.mdc",
                format!("---\ndescription: Ochre programming language\nglobs: \"**/*.och,**/ochre.toml\"\nalwaysApply: false\n---\n\n{body}"),
            ),
            Self::Copilot => (
                ".github/instructions/ochre.instructions.md",
                format!("---\napplyTo: \"**/*.och,**/ochre.toml\"\n---\n\n{body}"),
            ),
        }
    }
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Action {
    Create,
    Append,
    Unchanged,
    Conflict,
}
use Action::*;

#[derive(Serialize)]
struct Change {
    path: &'static str,
    action: Action,
    addition: String,
    applied: bool,
}

fn plan(root: &Path, adapter: Adapter) -> io::Result<Change> {
    let (path, mut addition) = adapter.template();
    let mut dest = root.to_owned();
    let mut action = Create;
    for part in Path::new(path).components() {
        dest.push(part);
        let meta = match fs::symlink_metadata(&dest) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        };
        if meta.is_symlink() {
            return Err(io::Error::other(format!(
                "refusing symlink {}",
                dest.display()
            )));
        }
        if dest != root.join(path) {
            if !meta.is_dir() {
                return Err(io::Error::other(format!(
                    "expected directory {}",
                    dest.display()
                )));
            }
            continue;
        }
        if !meta.is_file() {
            return Err(io::Error::other(format!("expected regular file {path}")));
        }
        let original = fs::read_to_string(&dest)?;
        action = if original == addition
            || (matches!(adapter, Adapter::Agents)
                && original.lines().filter(|l| *l == BEGIN).count() == 1
                && original.lines().filter(|l| *l == END).count() == 1
                && original.contains(&addition))
        {
            addition.clear();
            Unchanged
        } else if matches!(adapter, Adapter::Agents)
            && !original.contains(BEGIN)
            && !original.contains(END)
        {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(io::Error::other(
                        "refusing to append to hard-linked AGENTS.md",
                    ));
                }
            }
            if !original.is_empty() {
                addition.insert_str(
                    0,
                    if original.ends_with('\n') {
                        "\n"
                    } else {
                        "\n\n"
                    },
                );
            }
            Append
        } else {
            Conflict
        };
    }
    Ok(Change {
        path,
        action,
        addition,
        applied: false,
    })
}

fn install(
    root: &Path,
    adapters: &[Adapter],
    write: bool,
    changes: &mut Vec<Change>,
) -> io::Result<()> {
    if !root.is_dir() {
        return Err(io::Error::other(format!(
            "expected an existing directory: {}",
            root.display()
        )));
    }
    for &adapter in adapters {
        let change = plan(root, adapter)?;
        if !changes.iter().any(|c| c.path == change.path) {
            changes.push(change)
        }
    }
    if changes.iter().any(|c| c.action == Conflict) {
        return Err(io::Error::other(
            "existing instructions differ. Merge the proposed content manually. No files changed.",
        ));
    }
    if write {
        for change in changes {
            let dest = root.join(change.path);
            let mut file = match change.action {
                Create => {
                    fs::create_dir_all(dest.parent().unwrap())?;
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(dest)?
                }
                Append => fs::OpenOptions::new().append(true).open(dest)?,
                _ => continue,
            };
            file.write_all(change.addition.as_bytes())?;
            change.applied = true;
        }
    }
    Ok(())
}

impl Agent {
    pub fn run(self) -> ExitCode {
        let Self::Init {
            path,
            mut adapter,
            all,
            write,
            json,
        } = self
        else {
            print!("{SKILL}");
            return ExitCode::SUCCESS;
        };
        if all {
            adapter = Adapter::value_variants().to_vec()
        } else if adapter.is_empty() {
            adapter.push(Adapter::Agents)
        }
        let mut changes = vec![];
        let result = install(&path, &adapter, write, &mut changes);
        if json {
            println!(
                "{}",
                json!({
                    "schema_version": 1, "kit_version": VERSION,
                    "compiler_version": env!("CARGO_PKG_VERSION"),
                    "root": path, "write": write, "ok": result.is_ok(),
                    "changes": changes, "error": result.as_ref().err().map(ToString::to_string)
                })
            );
        } else {
            println!("Ochre Agent Kit {VERSION} · {}", path.display());
            for c in changes {
                println!(
                    "{:?}  {}{}",
                    c.action,
                    c.path,
                    if c.applied { " (applied)" } else { "" }
                );
                if !write || c.action == Conflict {
                    print!("{}", c.addition);
                }
            }
            if let Err(e) = &result {
                eprintln!("error: {e}");
            } else if !write {
                println!("Preview only. Use --write to apply.");
            }
        }
        if result.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}
