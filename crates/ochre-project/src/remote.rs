use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn unique_suffix() -> String {
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{seq}", std::process::id())
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Pin {
    registry: String,
    version: String,
    sha256: String,
}
type Lock = BTreeMap<String, Pin>;

pub(crate) fn fetch(url: &str) -> Result<Vec<u8>, String> {
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1:"))
        || url.contains(['?', '#', '@', '\\'])
        || url.chars().any(char::is_whitespace)
    {
        return Err("use an HTTPS registry URL without credentials, query or fragment".into());
    }
    if url.starts_with("http:")
        && url[17..]
            .split('/')
            .next()
            .unwrap_or("")
            .parse::<u16>()
            .is_err()
    {
        return Err("invalid loopback port".into());
    }
    let output = Command::new("curl")
        .args([
            "-q",
            "--globoff",
            "--fail",
            "--silent",
            "--show-error",
            "--max-time",
            "20",
            "--max-filesize",
            "4194304",
            "--write-out",
            "%{http_code}",
            "--url",
            url,
        ])
        .output()
        .map_err(|e| format!("cannot launch curl: {e}"))?;
    let status_code = if output.stdout.len() >= 3 {
        std::str::from_utf8(&output.stdout[output.stdout.len() - 3..]).ok()
    } else {
        None
    };
    if !output.status.success() || status_code != Some("200") {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = match (status_code, stderr.is_empty()) {
            (Some(code), false) if code != "000" => format!("HTTP {code} ({stderr})"),
            (Some(code), true) if code != "000" => format!("HTTP {code}"),
            (_, false) => stderr,
            (_, true) => format!("curl exited with {}", output.status),
        };
        return Err(format!("download failed for {url}: {detail}"));
    }
    let mut data = output.stdout;
    data.truncate(data.len() - 3);
    Ok(data)
}

fn choose(registry: &str, req: &VersionReq) -> Result<Pin, String> {
    let data = fetch(&format!("{registry}/index.toml"))?;
    let index = std::str::from_utf8(&data)
        .map_err(|e| e.to_string())?
        .parse::<toml::Table>()
        .map_err(|e| e.to_string())?;
    let versions = index
        .get("versions")
        .and_then(|v| v.as_table())
        .ok_or("expected [versions] in index.toml")?;
    let version = versions
        .keys()
        .filter_map(|s| Version::parse(s).ok())
        .filter(|v| req.matches(v) && v.build.is_empty())
        .max()
        .ok_or_else(|| format!("no version matches {req}"))?
        .to_string();
    let sha256 = versions[&version]
        .as_str()
        .ok_or("expected SHA-256 string")?
        .to_lowercase();
    Ok(Pin {
        registry: registry.into(),
        version,
        sha256,
    })
}

pub(crate) fn save(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("invalid target path {}", path.display()))?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = None;
    let mut file = None;
    for _ in 0..64 {
        let candidate = parent.join(format!(".{file_name}.tmp-{}", unique_suffix()));
        match fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&candidate)
        {
            Ok(f) => {
                tmp = Some(candidate);
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    let (tmp, mut file) = match (tmp, file) {
        (Some(t), Some(f)) => (t, f),
        _ => return Err(format!("{}: could not allocate temporary file", path.display())),
    };
    let result = file
        .write_all(data)
        .and_then(|_| file.sync_all())
        .and_then(|_| {
            drop(file);
            fs::rename(&tmp, path)
        });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn install(
    root: &Path,
    name: &str,
    spec: &toml::Value,
    online: bool,
    update: bool,
) -> Result<PathBuf, String> {
    let registry = spec
        .get("registry")
        .and_then(|v| v.as_str())
        .ok_or("expected registry URL")?
        .trim_end_matches('/');
    let req = VersionReq::parse(
        spec.get("version")
            .and_then(|v| v.as_str())
            .ok_or("missing version requirement")?,
    )
    .map_err(|e| e.to_string())?;
    // Serialize read/modify/write across CLI processes. Editors never write.
    let _guard = if online {
        fs::create_dir_all(root.join(".ochre")).map_err(|e| e.to_string())?;
        let guard = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(".ochre/install.lock"))
            .map_err(|e| e.to_string())?;
        guard.lock().map_err(|e| e.to_string())?;
        Some(guard)
    } else {
        None
    };
    let path = root.join("ochre.lock");
    let mut graph = None;
    let mut lock: Lock = match fs::read(&path) {
        Ok(data) => {
            let mut doc: serde_json::Value =
                serde_json::from_slice(&data).map_err(|e| format!("invalid ochre.lock: {e}"))?;
            graph = doc.as_object_mut().and_then(|m| m.remove("$packages"));
            serde_json::from_value(doc).map_err(|e| format!("invalid ochre.lock: {e}"))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Lock::new(),
        Err(e) => return Err(e.to_string()),
    };
    let prior = lock.get(name);
    let pin = match prior {
        Some(p)
            if !update
                && p.registry == registry
                && Version::parse(&p.version).is_ok_and(|v| req.matches(&v)) =>
        {
            p.clone()
        }
        _ if online => choose(registry, &req)?,
        _ => return Err(format!("run ochre deps to install @{name}")),
    };
    if pin.sha256.len() != 64 || !pin.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid SHA-256".into());
    }
    if prior.is_some_and(|p| {
        p.registry == registry && p.version == pin.version && p.sha256 != pin.sha256
    }) {
        return Err(format!("checksum changed for @{name} {}", pin.version));
    }
    let cache = root.join(".ochre/packages");
    let file = cache.join(format!("{}.src", pin.sha256));
    let verify = |data: &[u8]| -> Result<(), String> {
        if format!("{:x}", Sha256::digest(data)) != pin.sha256 {
            return Err(format!("checksum mismatch for @{name}"));
        }
        std::str::from_utf8(data).map_err(|e| e.to_string())?;
        Ok(())
    };
    match fs::read(&file) {
        Ok(data) => verify(&data)?,
        Err(e) if online && e.kind() == std::io::ErrorKind::NotFound => {
            let data = fetch(&format!("{registry}/{}.och", pin.version))?;
            verify(&data)?;
            fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            save(&file, &data)?;
        }
        Err(e) => return Err(format!("cache for @{name}: {e}. Run ochre deps")),
    }
    if prior != Some(&pin) {
        lock.insert(name.into(), pin);
        let mut doc = serde_json::to_value(lock).unwrap();
        if let Some(g) = graph {
            doc["$packages"] = g;
        }
        save(
            &path,
            &serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?,
        )?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    #[test]
    fn remote_roundtrip() {
        let root = std::env::temp_dir().join(format!("ochre-registry-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let spec = format!("registry='{url}'\nversion='^1.0'")
            .parse::<toml::Table>()
            .unwrap();
        let spec = toml::Value::Table(spec);
        let source = "fn count() => 2";
        let hash = format!("{:x}", Sha256::digest(source));
        let index = format!("[versions]\n'1.0.1'='{hash}'\n'1.2.0'='{hash}'\n'2.0.0'='{hash}'");
        let next = format!("{index}\n'1.3.0'='{hash}'");
        let worker = std::thread::spawn(move || {
            for (path, body) in [
                ("/index.toml", index.as_str()),
                ("/1.2.0.och", source),
                ("/index.toml", next.as_str()),
                ("/1.3.0.och", "bad"),
            ] {
                let (mut socket, _) = server.accept().unwrap();
                let mut buf = [0; 2048];
                let n = socket.read(&mut buf).unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).starts_with(&format!("GET {path} ")));
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let run = |online, update| install(&root, "team", &spec, online, update);
        assert!(run(false, false).is_err());
        let file = run(true, false).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
        assert_eq!(run(true, false).unwrap(), file);
        assert_eq!(run(false, false).unwrap(), file);
        run(true, true).unwrap();
        let lock = fs::read(root.join("ochre.lock")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Lock>(&lock).unwrap()["team"].version,
            "1.3.0"
        );
        fs::write(&file, "corrupt").unwrap();
        assert!(run(true, false).unwrap_err().contains("checksum"));
        fs::remove_file(file).unwrap();
        assert!(run(true, false).unwrap_err().contains("checksum"));
        worker.join().unwrap();
        assert_eq!(fs::read(root.join("ochre.lock")).unwrap(), lock);
        fs::remove_dir_all(root).unwrap();
    }
}
