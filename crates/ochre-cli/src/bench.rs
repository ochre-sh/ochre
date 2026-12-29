use clap::Args;
use std::{
    env, io,
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
};

#[derive(Args)]
pub struct Bench {
    /// Print the full schema 1 report, including raw samples
    #[arg(long)]
    json: bool,
    /// Compare median timings against a successful JSON baseline
    #[arg(long, value_name = "FILE")]
    compare: Option<PathBuf>,
    /// Timed samples per phase after the first run
    #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(u32).range(1..))]
    rounds: u32,
    /// Timeout in seconds per subprocess
    #[arg(long, default_value_t = 10.0)]
    timeout: f64,
}

// Ship the same trusted controls as the standalone grader. Never load runner
// code or example programs from the user's current working directory.
macro_rules! fixtures {
    ($($path:literal),+ $(,)?) => {
        [$(($path, include_str!(concat!("../../../benchmarks/", $path)))),+]
    };
}

impl Bench {
    fn launch(self) -> io::Result<bool> {
        let assets = fixtures!(
            "fib.och",
            "starters/calculator/main.och",
            "starters/json-import/main.och",
            "starters/typo/main.och",
            "starters/refactor/main.och",
            "starters/invoice/main.och",
            "references/calculator/main.och",
            "references/json-import/main.och",
            "references/typo/main.och",
            "references/refactor/main.och",
            "references/refactor/pricing.och",
            "references/invoice/main.och",
        );
        let python = if cfg!(windows) { "python" } else { "python3" };
        let mut cmd = Command::new(python);
        cmd.env("OCHRE", env::current_exe()?)
            .args([
                "-I",
                "-X",
                "utf8",
                "-c",
                include_str!("../../../benchmarks/ochrebench.py"),
                "baseline",
            ])
            .arg("--rounds")
            .arg(self.rounds.to_string())
            .arg("--timeout")
            .arg(self.timeout.to_string())
            .stdin(Stdio::piped());
        if self.json {
            cmd.arg("--json");
        }
        if let Some(path) = self.compare {
            cmd.arg("--compare").arg(path);
        }
        let mut child = cmd.spawn()?;
        let sent = serde_json::to_writer(child.stdin.take().unwrap(), &assets);
        let status = child.wait()?;
        sent?;
        Ok(status.success())
    }

    pub fn run(self) -> ExitCode {
        match self.launch() {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(e) => {
                eprintln!("error: could not run OchreBench with Python 3: {e}");
                ExitCode::FAILURE
            }
        }
    }
}
