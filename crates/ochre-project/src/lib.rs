pub mod modules;
pub mod packages;
mod remote;
use std::path::{Path, PathBuf};

/// A literal file always wins, including extensionless alpha.7 modules.
pub fn resolve(base: &Path, name: &str) -> Result<PathBuf, String> {
    resolve_with(base, name, true, Path::is_file)
}

/// Editors can include open buffers and record candidates for change notifications.
pub fn resolve_with(
    base: &Path,
    name: &str,
    online: bool,
    mut available: impl FnMut(&Path) -> bool,
) -> Result<PathBuf, String> {
    let exact = base.join(name);
    if available(&exact) || exact.extension().is_some() {
        return Ok(exact);
    }
    if let Some(alias) = name.strip_prefix('@') {
        return Project::find(base)?.dependency(alias, online, false);
    }
    let source = exact.with_extension("och");
    Ok(if available(&source) { source } else { exact })
}

pub struct Project {
    root: PathBuf,
    manifest: toml::Table,
}

impl Project {
    pub fn find(base: &Path) -> Result<Self, String> {
        // A bare filename such as main.och has an empty parent.
        let base = if base.as_os_str().is_empty() {
            Path::new(".")
        } else {
            base
        };
        let dir = std::path::absolute(base).map_err(|e| e.to_string())?;
        let root = dir
            .ancestors()
            .find(|p| p.join("ochre.toml").is_file())
            .ok_or_else(|| {
                format!(
                    "no ochre.toml above {}. Run ochre init to start a project",
                    dir.display()
                )
            })?;
        Self::load(root)
    }

    fn load(root: &Path) -> Result<Self, String> {
        let file = root.join("ochre.toml");
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let manifest = text
            .parse::<toml::Table>()
            .map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(Self {
            root: root.into(),
            manifest,
        })
    }

    pub fn entry(&self) -> Result<PathBuf, String> {
        let name = self
            .manifest
            .get("package")
            .and_then(|p| p.get("entry"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                format!(
                    "{}: expected [package] entry string",
                    self.root.join("ochre.toml").display()
                )
            })?;
        existing(self.root.join(name))
    }

    fn dependencies(&self) -> Result<Option<&toml::Table>, String> {
        self.manifest
            .get("dependencies")
            .map(|v| {
                v.as_table()
                    .ok_or_else(|| "expected a [dependencies] table".to_string())
            })
            .transpose()
    }

    pub fn list(&self, update: bool) -> Result<Vec<(String, PathBuf)>, String> {
        self.list_with(true, update)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn list_offline(&self) -> Result<Vec<(String, PathBuf)>, String> {
        self.list_with(false, false)
    }

    fn list_with(&self, online: bool, update: bool) -> Result<Vec<(String, PathBuf)>, String> {
        let mut result = Vec::new();
        if let Some(table) = self.dependencies()? {
            let paths = if table.values().any(|v| v.get("package").is_some()) {
                self.graph(online, update)?
            } else {
                Default::default()
            };
            for name in table.keys() {
                if let Some(path) = paths.get(name) {
                    result.push((name.clone(), path.clone()));
                    continue;
                }
                result.push((name.clone(), self.dependency(name, online, update)?));
            }
        }
        Ok(result)
    }

    fn dependency(&self, alias: &str, online: bool, update: bool) -> Result<PathBuf, String> {
        if alias.is_empty()
            || !alias
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("invalid dependency alias `{alias}`"));
        }
        let spec = self
            .dependencies()?
            .and_then(|t| t.get(alias))
            .ok_or_else(|| {
                format!(
                    "unknown dependency `@{alias}` in {}",
                    self.root.join("ochre.toml").display()
                )
            })?;
        if spec.get("package").is_some() {
            return self
                .graph(online, update)?
                .remove(alias)
                .ok_or("missing dependency".into());
        }
        if spec.get("registry").is_some() && spec.get("path").is_none() {
            return remote::install(&self.root, alias, spec, online, update);
        }
        let path = spec
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                format!("expected {alias} = {{ path = \"...\" }} under [dependencies]")
            })?;
        let target = self.root.join(path);
        if target.is_dir() {
            Self::load(&target)?.entry()
        } else {
            existing(target)
        }
    }
}

fn existing(path: PathBuf) -> Result<PathBuf, String> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("missing project file `{}`", path.display()))
    }
}
