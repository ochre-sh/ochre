use std::path::{Path, PathBuf};

/// A literal file always wins, including extensionless alpha.7 modules.
pub fn resolve(base: &Path, name: &str) -> Result<PathBuf, String> {
    let exact = base.join(name);
    if exact.is_file() || exact.extension().is_some() {
        return Ok(exact);
    }
    let source = exact.with_extension("och");
    Ok(if source.is_file() { source } else { exact })
}
