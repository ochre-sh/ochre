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

type Index = BTreeMap<String, Release>;
struct Solver<'a> {
    old: &'a Pins,
    registry: String,
    update: bool,
    online: bool,
    indices: BTreeMap<String, Index>,
    budget: usize,
}
impl Solver<'_> {
    fn solve(&mut self, mut pending: Vec<(Dep, Vec<String>)>, chosen: Pins) -> Result<Pins> {
        let Some((dep, mut chain)) = pending.pop() else {
            return Ok(chosen);
        };
        if self.budget == 0 || chain.len() > 64 || chosen.len() > 256 {
            return Err("dependency resolution limit reached".into());
        }
        self.budget -= 1;
        let req = check(&dep)?;
        let id = dep.package.clone();
        if chain.contains(&id) {
            chain.push(id);
            return Err(format!("dependency cycle: {}", chain.join(" -> ")));
        }
        chain.push(id.clone());
        if let Some(pin) = chosen.get(&id) {
            if !req.matches(&Version::parse(&pin.version).map_err(|e| e.to_string())?) {
                return Err(format!(
                    "{} needs {req}, selected {}",
                    chain.join(" -> "),
                    pin.version
                ));
            }
            // Walk shared edges again to detect cycles even when their other parent resolved first.
            for d in pin.info.dependencies.values() {
                pending.push((d.clone(), chain.clone()))
            }
            return self.solve(pending, chosen);
        }
        let previous = self.old.get(&id).filter(|p| {
            p.registry == self.registry && Version::parse(&p.version).is_ok_and(|v| req.matches(&v))
        });
        let mut reason = String::new();
        if !self.update {
            if let Some(p) = previous {
                match self.attempt(&id, p.clone(), &pending, &chain, &chosen) {
                    Ok(pins) => return Ok(pins),
                    Err(e) => reason = e,
                }
            }
        }
        if !self.online {
            return Err(format!("run ochre deps to install {id}: {reason}"));
        }
        if !self.indices.contains_key(&id) {
            let data = fetch(&format!("{}/api/index/{id}", self.registry))?;
            self.indices.insert(
                id.clone(),
                serde_json::from_slice(&data).map_err(|e| e.to_string())?,
            );
        }
        let mut candidates: Vec<_> = self.indices[&id]
            .iter()
            .filter_map(|(v, r)| {
                let ver = Version::parse(v).ok()?;
                (!r.yanked && req.matches(&ver) && ver.build.is_empty()).then_some((ver, r.clone()))
            })
            .collect();
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        for (ver, info) in candidates {
            let version = ver.to_string();
            if let Some(old) = previous.filter(|p| p.version == version) {
                if old.info.sha256 != info.sha256 {
                    return Err(format!("changed checksum for {id} {version}"));
                }
                if !self.update {
                    continue;
                }
            }
            let pin = Pin {
                registry: self.registry.clone(),
                version,
                info,
            };
            match self.attempt(&id, pin, &pending, &chain, &chosen) {
                Ok(pins) => return Ok(pins),
                Err(e) => reason = e,
            }
        }
        Err(format!(
            "{} cannot resolve {req}. {reason}",
            chain.join(" -> ")
        ))
    }
    fn attempt(
        &mut self,
        id: &str,
        pin: Pin,
        pending: &[(Dep, Vec<String>)],
        chain: &[String],
        chosen: &Pins,
    ) -> Result<Pins> {
        let mut rest = pending.to_vec();
        for d in pin.info.dependencies.values() {
            rest.push((d.clone(), chain.to_vec()))
        }
        let mut next = chosen.clone();
        next.insert(id.into(), pin);
        self.solve(rest, next)
            .map_err(|e| format!("{}: {e}", chain.join(" -> ")))
    }
}

fn unpack(root: &Path, id: &str, pin: &Pin, online: bool) -> Result<PathBuf> {
    let digest = &pin.info.sha256;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("bad package digest".into());
    }
    safe(&pin.info.entry)?;
    let cache = root.join(".ochre/store");
    let dir = cache.join(digest);
    let archive = cache.join(format!("{digest}.json"));
    let bytes = match fs::read(&archive) {
        Ok(data) => data,
        Err(_) if online => fetch(&format!(
            "{}/api/archive/{id}/{}",
            pin.registry, pin.version
        ))?,
        Err(_) => return Err(format!("missing cached {id}. Run ochre deps")),
    };
    if format!("{:x}", Sha256::digest(&bytes)) != *digest {
        return Err(format!("checksum mismatch: {id}"));
    }
    let files: Files = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if files.len() > 1024
        || !files.contains_key("ochre.toml")
        || !files.contains_key(&pin.info.entry)
    {
        return Err("invalid package contents".into());
    }
    let io = |e: std::io::Error| e.to_string();
    for (n, v) in files {
        safe(&n)?;
        let mut path = dir.clone();
        for part in n.split('/') {
            path.push(part);
            if path.is_symlink() {
                return Err("symlink in package cache".into());
            }
        }
        let data = B64.decode(v).map_err(|e| e.to_string())?;
        if let Ok(found) = fs::read(&path) {
            if found != data {
                return Err(format!("modified cached file {n}"));
            }
        } else if online {
            fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
            save(&path, &data)?;
        } else {
            return Err(format!("missing cached file {n}"));
        }
    }
    if online && !archive.exists() {
        save(&archive, &bytes)?
    }
    let pkg = Project::load(&dir)?;
    if pkg.entry()? != dir.join(&pin.info.entry) || pkg.graph_deps()? != pin.info.dependencies {
        return Err("package metadata mismatch".into());
    }
    Ok(dir.join(&pin.info.entry))
}

impl Project {
    fn graph_deps(&self) -> Result<Deps> {
        let mut out = Deps::new();
        if let Some(t) = self.dependencies()? {
            for (alias, v) in t {
                if let Some(package) = v.get("package").and_then(|n| n.as_str()) {
                    if !valid(alias) {
                        return Err("invalid alias".into());
                    }
                    out.insert(
                        alias.clone(),
                        Dep {
                            package: package.into(),
                            version: v
                                .get("version")
                                .and_then(|v| v.as_str())
                                .ok_or("missing version")?
                                .into(),
                        },
                    );
                }
            }
        }
        Ok(out)
    }
    pub(super) fn graph(&self, online: bool, update: bool) -> Result<BTreeMap<String, PathBuf>> {
        let deps = self.graph_deps()?;
        let mut paths = BTreeMap::new();
        let nested = self.root.parent().filter(|p| p.ends_with(".ochre/store"));
        let root = nested
            .and_then(|p| p.parent()?.parent())
            .unwrap_or(&self.root);
        let lock = root.join("ochre.lock");
        let io = |e: std::io::Error| e.to_string();
        let _guard = if online {
            fs::create_dir_all(root.join(".ochre")).map_err(io)?;
            let f = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(root.join(".ochre/install.lock"))
                .map_err(io)?;
            f.lock().map_err(io)?;
            Some(f)
        } else {
            None
        };
        let mut doc: serde_json::Value = if lock.exists() {
            serde_json::from_slice(&fs::read(&lock).map_err(io)?).map_err(|e| e.to_string())?
        } else {
            serde_json::json!({})
        };
        if !doc.is_object() {
            return Err("invalid lockfile".into());
        }
        let old: Pins = serde_json::from_value(
            doc.get("$packages")
                .cloned()
                .unwrap_or(serde_json::json!({})),
        )
        .map_err(|e| e.to_string())?;
        let pins = if nested.is_some() {
            old
        } else {
            let mut solver = Solver {
                old: &old,
                registry: registry(),
                update,
                online,
                indices: BTreeMap::new(),
                budget: 8192,
            };
            solver.solve(
                deps.values().map(|d| (d.clone(), vec![])).collect(),
                Pins::new(),
            )?
        };
        let mut installed = BTreeMap::new();
        for (id, pin) in &pins {
            if nested.is_none() {
                installed.insert(id.clone(), unpack(root, id, pin, online)?);
            }
        }
        for (alias, dep) in deps {
            let pin = pins.get(&dep.package).ok_or("missing transitive lock")?;
            let path = if let Some(p) = installed.get(&dep.package) {
                p.clone()
            } else {
                unpack(root, &dep.package, pin, false)?
            };
            paths.insert(alias, path);
        }
        if online && nested.is_none() {
            let value = serde_json::to_value(pins).unwrap();
            if doc.get("$packages") != Some(&value) {
                doc["$packages"] = value;
                save(&lock, &serde_json::to_vec_pretty(&doc).unwrap())?;
            }
        }
        Ok(paths)
    }
}
#[test]
fn solver_backtracks_and_reports_conflicts() {
    let dep = |id: &str, v: &str| Dep {
        package: id.into(),
        version: v.into(),
    };
    let release = |deps: Deps| Release {
        sha256: String::new(),
        entry: String::new(),
        dependencies: deps,
        yanked: false,
    };
    let mut s = Solver {
        old: &Pins::new(),
        registry: "test".into(),
        update: false,
        online: true,
        budget: 128,
        indices: BTreeMap::new(),
    };
    s.indices.insert(
        "a".into(),
        Index::from([
            (
                "1.0.0".into(),
                release(Deps::from([("b".into(), dep("b", "1"))])),
            ),
            (
                "1.1.0".into(),
                release(Deps::from([("b".into(), dep("b", "2"))])),
            ),
        ]),
    );
    s.indices.insert(
        "b".into(),
        Index::from([
            ("1.0.0".into(), release(Deps::new())),
            ("2.0.0".into(), release(Deps::new())),
        ]),
    );
    let mut solve = |v| {
        s.solve(
            vec![(dep("b", "1"), vec!["app".into()]), (dep("a", v), vec![])],
            Pins::new(),
        )
    };
    assert_eq!(solve("1").unwrap()["a"].version, "1.0.0");
    let e = solve("1.1").err().unwrap();
    assert!(e.contains("app -> b") && e.contains("a -> b"), "{e}");
}
