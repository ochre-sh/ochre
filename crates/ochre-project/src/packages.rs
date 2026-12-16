use super::{
    remote::{fetch, save},
    Project,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
type Files = BTreeMap<String, String>;
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Dep {
    package: String,
    version: String,
}
type Deps = BTreeMap<String, Dep>;
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Release {
    sha256: String,
    entry: String,
    dependencies: Deps,
    #[serde(default)]
    yanked: bool,
}
#[derive(Serialize, Deserialize, Clone)]
struct Pin {
    version: String,
    registry: String,
    #[serde(flatten)]
    info: Release,
}
type Pins = BTreeMap<String, Pin>;

pub fn registry() -> String {
    std::env::var("OCHRE_REGISTRY")
        .unwrap_or_else(|_| "https://packages.ochrelang.org".into())
        .trim_end_matches('/')
        .into()
}
fn valid(n: &str) -> bool {
    !n.is_empty()
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn check(d: &Dep) -> Result<VersionReq> {
    if d.package.split('/').count() > 2 || !d.package.split('/').all(valid) {
        return Err(format!("invalid package name {}", d.package));
    }
    VersionReq::parse(&d.version).map_err(|e| e.to_string())
}
fn safe(n: &str) -> Result<()> {
    if n.is_empty()
        || n.contains(['\\', ':', '\0'])
        || n.split('/').any(|s| {
            s.is_empty()
                || s.starts_with('.')
                || matches!(s, "target" | "node_modules" | "ochre.lock")
        })
    {
        return Err(format!("unsafe package path {n}"));
    }
    Ok(())
}
fn collect(root: &Path, name: &str, all: bool, files: &mut Files) -> Result<()> {
    safe(name)?;
    let file = root.join(name);
    let meta = fs::symlink_metadata(&file).map_err(|e| format!("{name}: {e}"))?;
    if meta.file_type().is_symlink()
        || !file
            .canonicalize()
            .map_err(|e| e.to_string())?
            .starts_with(root)
    {
        return Err(format!("unsafe link {name}"));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(file).map_err(|e| e.to_string())? {
            let child = entry
                .map_err(|e| e.to_string())?
                .file_name()
                .into_string()
                .map_err(|_| "invalid filename")?;
            if child.starts_with('.') || (!all && child == "tests") {
                continue;
            }
            collect(root, &format!("{name}/{child}"), all, files)?;
        }
    } else if meta.is_file() && (all || name.ends_with(".och")) {
        if meta.len() > 4194304 || files.len() >= 1024 {
            return Err("package limit exceeded".into());
        }
        files.insert(
            name.into(),
            B64.encode(fs::read(file).map_err(|e| e.to_string())?),
        );
    }
    Ok(())
}
impl Project {
    pub fn bundle(&self) -> Result<(Vec<String>, Vec<u8>)> {
        let root = self.root.canonicalize().map_err(|e| e.to_string())?;
        let mut files = Files::new();
        let pkg = self.manifest.get("package").ok_or("missing package")?;
        let entry = pkg
            .get("entry")
            .and_then(|v| v.as_str())
            .ok_or("missing entry")?;
        for n in [
            "ochre.toml",
            "README.md",
            "LICENSE",
            "LICENSE.md",
            entry,
            "src",
        ] {
            if root.join(n).exists() {
                collect(&root, n, n != "src", &mut files)?;
            }
        }
        if let Some(include) = pkg.get("include") {
            for n in include.as_array().ok_or("include must be an array")? {
                collect(
                    &root,
                    n.as_str()
                        .ok_or("expected include path")?
                        .trim_end_matches('/'),
                    true,
                    &mut files,
                )?;
            }
        }
        if !files.contains_key(entry) {
            return Err("missing package entry".into());
        }
        let bytes = serde_json::to_vec(&files).map_err(|e| e.to_string())?;
        if bytes.len() > 4194304 {
            return Err("archive exceeds 4 MiB".into());
        }
        Ok((files.into_keys().collect(), bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_escapes() {
        for s in [
            "../x",
            "/root",
            "dir/.env",
            "a\\b",
            ".git/config",
            "a/./f",
            "target/out",
        ] {
            assert!(safe(s).is_err())
        }
    }
}
