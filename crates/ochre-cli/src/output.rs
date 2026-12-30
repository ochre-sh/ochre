// CLI reports can be piped to readers such as head that stop early. Keep
// running so cleanup and the command's own exit status are preserved.
// This policy is local to CLI output, not the VM or the LSP transport.
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

static FAILED: AtomicBool = AtomicBool::new(false);

pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

pub fn emit(args: std::fmt::Arguments<'_>) {
    if let Err(error) = io::stdout().lock().write_fmt(args) {
        if error.kind() != io::ErrorKind::BrokenPipe && !FAILED.swap(true, Ordering::Relaxed) {
            let _ = writeln!(io::stderr(), "error writing stdout: {error}");
        }
    }
}

macro_rules! print {
    ($($arg:tt)*) => { $crate::output::emit(format_args!($($arg)*)) };
}

macro_rules! println {
    () => { print!("\n") };
    ($($arg:tt)*) => { print!("{}\n", format_args!($($arg)*)) };
}
