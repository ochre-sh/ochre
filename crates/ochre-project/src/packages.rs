use super::{
    remote::{fetch, save, unique_suffix},
    Project,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const MAX_ARCHIVE_FILES: usize = 1024;
const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 16 * 1024 * 1024;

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
fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn safe(n: &str) -> Result<()> {
    if n.is_empty()
        || n.contains(['\\', ':', '\0'])
        || n.bytes().any(|b| b < 0x20 || b == 0x7f)
        || n.split('/').any(|s| {
            s.is_empty()
                || s.starts_with('.')
                || s.ends_with('.')
                || s.ends_with(' ')
                || matches!(s, "target" | "node_modules" | "ochre.lock")
                || is_windows_reserved(s)
        })
    {
        return Err(format!("unsafe package path {n}"));
    }
    Ok(())
}

fn decode_and_validate_archive(
    bytes: &[u8],
    expected_entry: &str,
) -> Result<BTreeMap<String, Vec<u8>>> {
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err("archive exceeds 4 MiB limit".into());
    }
    let files: Files = serde_json::from_slice(bytes).map_err(|e| format!("invalid archive JSON: {e}"))?;
    if files.len() > MAX_ARCHIVE_FILES
        || !files.contains_key("ochre.toml")
        || !files.contains_key(expected_entry)
    {
        return Err("invalid package contents".into());
    }
    let mut seen_lower = HashSet::with_capacity(files.len());
    let mut decoded = BTreeMap::new();
    let mut total_decoded: usize = 0;
    for (name, encoded) in files {
        safe(&name)?;
        if name.ends_with("/ochre.toml") {
            return Err("nested package manifests are not supported".into());
        }
        if !seen_lower.insert(name.to_ascii_lowercase()) {
            return Err(format!("case-insensitive path collision in archive: {name}"));
        }
        let data = B64
            .decode(encoded)
            .map_err(|e| format!("invalid base64 for {name}: {e}"))?;
        total_decoded = total_decoded
            .checked_add(data.len())
            .ok_or_else(|| "decoded archive size overflow".to_string())?;
        if total_decoded > MAX_DECODED_BYTES {
            return Err(format!(
                "decoded archive exceeds {} MiB limit",
                MAX_DECODED_BYTES / (1024 * 1024)
            ));
        }
        decoded.insert(name, data);
    }
    Ok(decoded)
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
            "CHANGELOG.md",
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
        for (name, data) in &files {
            if name.ends_with("/ochre.toml") {
                return Err("nested package manifest".into());
            }
            if !name.ends_with(".och") {
                continue;
            }
            let bytes = B64.decode(data).map_err(|e| e.to_string())?;
            let (program, errors) =
                ochre_syntax::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?);
            if let Some(error) = errors.first() {
                return Err(format!("{name}: {}", error.message));
            }
            for item in program.items {
                if let ochre_syntax::ast::Item::Import { path, .. } = item {
                    if let Some(alias) = path.strip_prefix('@') {
                        if !self.graph_deps()?.contains_key(alias) {
                            let is_local_path = self
                                .dependencies()?
                                .and_then(|t| t.get(alias))
                                .and_then(|v| v.get("path"))
                                .is_some();
                            if is_local_path {
                                return Err(format!(
                                    "{name}: local path dependency {path} cannot be published; publish it to the registry and declare a registry version in ochre.toml first"
                                ));
                            }
                            return Err(format!("{name}: undeclared registry dependency {path}"));
                        }
                    } else {
                        let local = root.join(name).parent().unwrap().join(&path);
                        let target = if local.is_file() {
                            local
                        } else {
                            local.with_extension("och")
                        };
                        let target = target.canonicalize().map_err(|e| format!("{path}: {e}"))?;
                        let rel = target
                            .strip_prefix(&root)
                            .map_err(|_| format!("{name}: import outside package"))?;
                        if !files.contains_key(&rel.to_string_lossy().replace('\\', "/")) {
                            return Err(format!("missing packaged module {path}"));
                        }
                    }
                }
            }
        }
        let bytes = serde_json::to_vec(&files).map_err(|e| e.to_string())?;
        decode_and_validate_archive(&bytes, entry)?;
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
            "src/CON.och",
            "src/nul",
            "src/file ",
            "src/file.",
            "src/bad\x01.och",
        ] {
            assert!(safe(s).is_err(), "expected {s:?} to be rejected");
        }
        // Case-insensitive collision in archive rejected
        let mut files = Files::new();
        files.insert("ochre.toml".into(), B64.encode(b""));
        files.insert("src/Lib.och".into(), B64.encode(b""));
        files.insert("src/lib.och".into(), B64.encode(b""));
        let bytes = serde_json::to_vec(&files).unwrap();
        let err = decode_and_validate_archive(&bytes, "src/lib.och").unwrap_err();
        assert!(err.contains("case-insensitive path collision"), "{err}");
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

fn acquire_install_lock(root: &Path) -> Result<fs::File> {
    let io = |e: std::io::Error| e.to_string();
    let ochre_dir = root.join(".ochre");
    if ochre_dir.is_symlink() {
        return Err("unexpected link in package cache".into());
    }
    fs::create_dir_all(&ochre_dir).map_err(io)?;
    let f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(ochre_dir.join("install.lock"))
        .map_err(io)?;
    f.lock().map_err(io)?;
    Ok(f)
}

fn validate_package_metadata(dir: &Path, id: &str, pin: &Pin) -> Result<()> {
    let pkg = Project::load(dir)?;
    let manifest = pkg
        .manifest
        .get("package")
        .ok_or("missing package metadata")?;
    let deps = pkg.graph_deps()?;
    if manifest.get("name").and_then(|v| v.as_str()) != Some(id)
        || manifest.get("edition").and_then(|v| v.as_str()) != Some("2026")
        || manifest.get("version").and_then(|v| v.as_str()) != Some(pin.version.as_str())
        || pkg.dependencies()?.is_some_and(|t| t.len() != deps.len())
        || pkg.entry()? != dir.join(&pin.info.entry)
        || deps != pin.info.dependencies
    {
        return Err("package metadata mismatch".into());
    }
    Ok(())
}

fn verify_extracted_dir(
    dir: &Path,
    id: &str,
    pin: &Pin,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    if !dir.is_dir() {
        return Err(format!(
            "missing extracted package {id}@{}. Run ochre cache repair",
            pin.version
        ));
    }
    for (n, data) in files {
        let mut path = dir.to_path_buf();
        for part in n.split('/') {
            path.push(part);
            if path.is_symlink() {
                return Err("symlink in package cache".into());
            }
        }
        match fs::read(&path) {
            Ok(found) if found == *data => {}
            Ok(_) => {
                return Err(format!(
                    "modified cached file {n} in {id}@{}. Run ochre cache repair",
                    pin.version
                ))
            }
            Err(_) => {
                return Err(format!(
                    "missing cached file {n} in {id}@{}. Run ochre cache repair",
                    pin.version
                ))
            }
        }
    }
    validate_package_metadata(dir, id, pin)
}

fn create_staging_dir(cache: &Path, digest: &str) -> Result<PathBuf> {
    let io = |e: std::io::Error| e.to_string();
    fs::create_dir_all(cache).map_err(io)?;
    for _ in 0..64 {
        let candidate = cache.join(format!(".staging-{digest}-{}", unique_suffix()));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("could not create package staging directory".into())
}

fn stage_and_promote(
    cache: &Path,
    dir: &Path,
    id: &str,
    pin: &Pin,
    files: &BTreeMap<String, Vec<u8>>,
    replace_existing: bool,
) -> Result<()> {
    let io = |e: std::io::Error| e.to_string();
    let staging = create_staging_dir(cache, &pin.info.sha256)?;
    let write_res: Result<()> = (|| {
        for (n, data) in files {
            let path = staging.join(n);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            save(&path, data)?;
        }
        validate_package_metadata(&staging, id, pin)
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    if replace_existing && dir.exists() {
        let backup = cache.join(format!(".corrupt-{}-{}", pin.info.sha256, unique_suffix()));
        fs::rename(dir, &backup).map_err(|e| {
            let _ = fs::remove_dir_all(&staging);
            e.to_string()
        })?;
        match fs::rename(&staging, dir) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&backup);
                return Ok(());
            }
            Err(e) => {
                let _ = fs::rename(&backup, dir);
                let _ = fs::remove_dir_all(&staging);
                return Err(e.to_string());
            }
        }
    }
    match fs::rename(&staging, dir) {
        Ok(()) => Ok(()),
        Err(_) if dir.is_dir() => {
            // Another process may have promoted the same content-addressed digest concurrently.
            let _ = fs::remove_dir_all(&staging);
            verify_extracted_dir(dir, id, pin, files)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            Err(e.to_string())
        }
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
    if root.join(".ochre").is_symlink()
        || cache.is_symlink()
        || dir.is_symlink()
        || archive.is_symlink()
    {
        return Err("unexpected link in package cache".into());
    }
    let bytes = match fs::read(&archive) {
        Ok(data) => data,
        Err(_) if online => {
            let fetched = fetch(&format!(
                "{}/api/archive/{id}/{}",
                pin.registry, pin.version
            ))?;
            if format!("{:x}", Sha256::digest(&fetched)) != *digest {
                return Err(format!("checksum mismatch: {id}"));
            }
            fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            save(&archive, &fetched)?;
            fetched
        }
        Err(_) => {
            return Err(format!(
                "missing cached {id}@{}. Run ochre deps or ochre cache repair",
                pin.version
            ))
        }
    };
    if format!("{:x}", Sha256::digest(&bytes)) != *digest {
        return Err(format!(
            "checksum mismatch: {id}@{}. Run ochre cache repair",
            pin.version
        ));
    }
    let files = decode_and_validate_archive(&bytes, &pin.info.entry)?;
    if dir.exists() {
        verify_extracted_dir(&dir, id, pin, &files)?;
    } else if online {
        stage_and_promote(&cache, &dir, id, pin, &files, false)?;
    } else {
        return Err(format!(
            "missing extracted package {id}@{}. Run ochre cache repair",
            pin.version
        ));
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
        if !out.is_empty()
            && self
                .manifest
                .get("package")
                .and_then(|p| p.get("edition"))
                .and_then(|e| e.as_str())
                != Some("2026")
        {
            return Err(r#"Registry packages require edition = "2026" under [package]. Migrate merged imports to explicit exports and qualified or selective imports first."#.into());
        }
        Ok(out)
    }
    pub(super) fn graph(&self, online: bool, update: bool) -> Result<BTreeMap<String, PathBuf>> {
        let nested = self.root.parent().filter(|p| p.ends_with(".ochre/store"));
        let root = nested
            .and_then(|p| p.parent()?.parent())
            .unwrap_or(&self.root);
        let _guard = if online {
            Some(acquire_install_lock(root)?)
        } else {
            None
        };
        self.graph_unlocked(online, update)
    }

    fn graph_unlocked(&self, online: bool, update: bool) -> Result<BTreeMap<String, PathBuf>> {
        let deps = self.graph_deps()?;
        let mut paths = BTreeMap::new();
        let nested = self.root.parent().filter(|p| p.ends_with(".ochre/store"));
        let root = nested
            .and_then(|p| p.parent()?.parent())
            .unwrap_or(&self.root);
        let lock = root.join("ochre.lock");
        let io = |e: std::io::Error| e.to_string();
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

impl Project {
    fn read_locked_pins(&self) -> Result<Pins> {
        let lock = self.root.join("ochre.lock");
        if !lock.exists() {
            return Ok(Pins::new());
        }
        let doc: serde_json::Value =
            serde_json::from_slice(&fs::read(&lock).map_err(|e| e.to_string())?)
                .map_err(|e| format!("invalid ochre.lock: {e}"))?;
        if !doc.is_object() {
            return Err("invalid lockfile".into());
        }
        serde_json::from_value(
            doc.get("$packages")
                .cloned()
                .unwrap_or(serde_json::json!({})),
        )
        .map_err(|e| format!("invalid $packages in ochre.lock: {e}"))
    }

    /// Read-only verification of all locked registry packages in `.ochre/store`.
    pub fn cache_verify(&self) -> Result<String> {
        let pins = self.read_locked_pins()?;
        let mut issues = Vec::new();
        for (id, pin) in &pins {
            if let Err(err) = unpack(&self.root, id, pin, false) {
                issues.push(format!("{id}@{}: {err}", pin.version));
            }
        }
        if issues.is_empty() {
            Ok(format!("Verified {} locked package(s); cache is healthy", pins.len()))
        } else {
            Err(format!(
                "cache verification failed ({} issue(s)):\n  - {}\nRun `ochre cache repair` to recover.",
                issues.len(),
                issues.join("\n  - ")
            ))
        }
    }

    /// Repair missing or corrupted cached packages for the exact versions and digests
    /// pinned in `ochre.lock` without modifying `ochre.toml` or `ochre.lock`.
    pub fn cache_repair(&self, offline: bool) -> Result<String> {
        let _guard = acquire_install_lock(&self.root)?;
        let pins = self.read_locked_pins()?;
        if pins.is_empty() {
            return Ok("No locked packages to repair".into());
        }
        let cache = self.root.join(".ochre/store");
        if self.root.join(".ochre").is_symlink() || cache.is_symlink() {
            return Err("unexpected link in package cache".into());
        }
        let mut repaired = 0usize;
        let mut intact = 0usize;
        for (id, pin) in &pins {
            let digest = &pin.info.sha256;
            if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("{id}@{}: bad package digest in ochre.lock", pin.version));
            }
            safe(&pin.info.entry)?;
            let dir = cache.join(digest);
            let archive = cache.join(format!("{digest}.json"));
            if dir.is_symlink() || archive.is_symlink() {
                return Err(format!("{id}@{}: unexpected symlink in package cache", pin.version));
            }
            let mut needs_repair = false;
            let bytes = match fs::read(&archive) {
                Ok(data) if format!("{:x}", Sha256::digest(&data)) == *digest => data,
                _ if !offline => {
                    needs_repair = true;
                    let fetched = fetch(&format!(
                        "{}/api/archive/{id}/{}",
                        pin.registry, pin.version
                    ))?;
                    if format!("{:x}", Sha256::digest(&fetched)) != *digest {
                        return Err(format!(
                            "cannot repair {id}@{}: registry archive digest does not match ochre.lock",
                            pin.version
                        ));
                    }
                    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
                    save(&archive, &fetched)?;
                    fetched
                }
                _ => {
                    return Err(format!(
                        "cannot repair {id}@{} offline: verified archive missing or corrupted",
                        pin.version
                    ));
                }
            };
            let files = decode_and_validate_archive(&bytes, &pin.info.entry)?;
            let dir_ok = dir.is_dir() && verify_extracted_dir(&dir, id, pin, &files).is_ok();
            if !dir_ok {
                needs_repair = true;
                stage_and_promote(&cache, &dir, id, pin, &files, true)?;
            }
            if needs_repair {
                repaired += 1;
            } else {
                intact += 1;
            }
        }
        Ok(format!(
            "Repaired {repaired} package(s) ({intact} already verified)"
        ))
    }

    pub fn edit_dependency(
        &self,
        add: Option<&str>,
        alias: Option<&str>,
        version: &str,
    ) -> Result<String> {
        let _guard = acquire_install_lock(&self.root)?;
        let file = self.root.join("ochre.toml");
        let mut doc = fs::read_to_string(&file)
            .map_err(|e| e.to_string())?
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| e.to_string())?;
        let key = alias
            .or_else(|| add?.rsplit('/').next())
            .ok_or("missing alias")?;
        if !valid(key) {
            return Err("invalid alias".into());
        }
        if !doc.contains_key("dependencies") {
            doc["dependencies"] = toml_edit::Item::Table(Default::default());
        }
        let table = doc["dependencies"]
            .as_table_mut()
            .ok_or("invalid dependencies table")?;
        if let Some(package) = add {
            check(&Dep {
                package: package.into(),
                version: version.into(),
            })?;
            if table.contains_key(key) {
                return Err(format!(
                    "@{key} already exists. Try ochre add {package} --as my_{key}"
                ));
            }
            let mut spec = toml_edit::InlineTable::new();
            spec.insert("package", package.into());
            spec.insert("version", version.into());
            table.insert(key, toml_edit::value(spec));
        } else if table.remove(key).is_none() {
            return Err(format!("unknown alias {key}"));
        }
        let text = doc.to_string();
        let changed = Project {
            root: self.root.clone(),
            manifest: text.parse().map_err(|e: toml::de::Error| e.to_string())?,
        };
        changed.graph_unlocked(true, false)?;
        save(&file, text.as_bytes())?;
        Ok(format!(
            "{} @{key}",
            if add.is_some() { "Added" } else { "Removed" }
        ))
    }
}

fn credential() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("missing home directory")?;
    Ok(PathBuf::from(home)
        .join(".ochre")
        .join(format!("token-{:x}", Sha256::digest(registry()))))
}
fn request(endpoint: &str, data: Option<&[u8]>, token: &str) -> Result<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let base = registry();
    if !(base.starts_with("https://")
        || base
            .strip_prefix("http://127.0.0.1:")
            .is_some_and(|p| p.parse::<u16>().is_ok()))
        || base.contains(['@', '#', '?', '\\'])
    {
        return Err("expected HTTPS or loopback registry".into());
    }
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected registry token".into());
    }
    let mut command = Command::new("curl");
    command.args([
        "-q",
        "--globoff",
        "-sS",
        "--max-time",
        "30",
        "--fail-with-body",
        "--config",
        "-",
        "--url",
        &format!("{base}/api/{endpoint}"),
    ]);
    let mut cfg = format!("header = \"Authorization: Bearer {token}\"\n");
    if let Some(data) = data {
        // Send the body and credentials over stdin, never through the process arguments.
        let body = String::from_utf8(data.to_vec()).map_err(|e| e.to_string())?;
        cfg.push_str(&format!(
            "data-binary = {}\n",
            serde_json::to_string(&body).unwrap()
        ));
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(cfg.as_bytes())
        .map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("registry request failed: {text}"))
    }
}
pub fn login() -> Result<String> {
    use std::io::Write;
    eprintln!(
        "Create a CLI token in {}/dashboard and supply it through stdin.",
        registry()
    );
    let mut t = String::new();
    std::io::stdin()
        .read_line(&mut t)
        .map_err(|e| e.to_string())?;
    let me = request("me", None, t.trim())?;
    let path = credential()?;
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let tmp = path.with_extension(format!("new-{}", unique_suffix()));
    let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(t.trim().as_bytes())
        .map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(tmp, path).map_err(|e| e.to_string())?;
    Ok(me)
}
pub fn submit(endpoint: &str, data: &[u8]) -> Result<String> {
    let token = std::env::var("OCHRE_TOKEN").or_else(|_| {
        fs::read_to_string(credential()?).map_err(|_| "run ochre login first".to_string())
    })?;
    request(endpoint, Some(data), token.trim())
}
pub fn yank(spec: &str) -> Result<String> {
    let (name, ver) = spec.rsplit_once('@').ok_or("expected package@version")?;
    check(&Dep {
        package: name.into(),
        version: ver.into(),
    })?;
    let ver = Version::parse(ver).map_err(|e| e.to_string())?;
    submit(&format!("yank/{name}/{ver}"), b"")
}

#[test]
fn legacy_projects_keep_paths_but_need_an_edition_for_registry_imports() {
    let mut project = Project {
        root: PathBuf::new(),
        manifest: "[dependencies]\nteam={path='team.och'}".parse().unwrap(),
    };
    assert!(project.graph_deps().unwrap().is_empty());
    project.manifest = "[dependencies]\nteam={package='elorm/team',version='1'}"
        .parse()
        .unwrap();
    assert!(project.graph_deps().err().unwrap().contains("2026"));
}
