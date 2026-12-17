use base64::{engine::general_purpose::STANDARD as B64, Engine};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ochre-pkg-rel-{name}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct MockRegistry {
    url: String,
    routes: Arc<Mutex<BTreeMap<String, (u16, Vec<u8>)>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockRegistry {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let routes: Arc<Mutex<BTreeMap<String, (u16, Vec<u8>)>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let routes_bg = Arc::clone(&routes);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 4096];
                        if let Ok(n) = stream.read(&mut buf) {
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let path = req
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/");
                            let (status, body) = routes_bg
                                .lock()
                                .unwrap()
                                .get(path)
                                .cloned()
                                .unwrap_or((404, b"not found".to_vec()));
                            let reason = if status == 200 { "OK" } else { "Not Found" };
                            let header = format!(
                                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(&body);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{addr}"),
            routes,
            stop,
            handle: Some(handle),
        }
    }

    fn set_route(&self, path: &str, status: u16, body: Vec<u8>) {
        self.routes
            .lock()
            .unwrap()
            .insert(path.to_string(), (status, body));
    }

    fn publish_pkg(
        &self,
        name: &str,
        version: &str,
        src: &str,
        deps: &[(&str, &str, &str)], // (alias, pkg, ver)
        yanked: bool,
    ) -> String {
        let mut dep_toml = String::new();
        let mut dep_json = serde_json::Map::new();
        if !deps.is_empty() {
            dep_toml.push_str("\n[dependencies]\n");
            for (alias, pkg, ver) in deps {
                dep_toml.push_str(&format!(
                    "{alias} = {{ package = \"{pkg}\", version = \"{ver}\" }}\n"
                ));
                dep_json.insert(
                    (*alias).to_string(),
                    serde_json::json!({ "package": pkg, "version": ver }),
                );
            }
        }
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2026\"\nentry = \"src/lib.och\"\n{dep_toml}"
        );
        let mut files = BTreeMap::new();
        files.insert("ochre.toml".to_string(), B64.encode(manifest.as_bytes()));
        files.insert("src/lib.och".to_string(), B64.encode(src.as_bytes()));
        let archive_bytes = serde_json::to_vec(&files).unwrap();
        let digest = format!("{:x}", Sha256::digest(&archive_bytes));

        self.set_route(
            &format!("/api/archive/{name}/{version}"),
            200,
            archive_bytes,
        );

        let index_path = format!("/api/index/{name}");
        let mut index: serde_json::Map<String, serde_json::Value> = self
            .routes
            .lock()
            .unwrap()
            .get(&index_path)
            .and_then(|(_, b)| serde_json::from_slice(b).ok())
            .unwrap_or_default();
        index.insert(
            version.to_string(),
            serde_json::json!({
                "sha256": digest,
                "entry": "src/lib.och",
                "dependencies": dep_json,
                "yanked": yanked,
            }),
        );
        self.set_route(&index_path, 200, serde_json::to_vec(&index).unwrap());
        digest
    }
}

impl Drop for MockRegistry {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_ochre(dir: &Path, registry: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ochre"))
        .current_dir(dir)
        .env("OCHRE_REGISTRY", registry)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cache_verify_and_repair_preserve_exact_locked_digest_and_offline_contract() {
    let reg = MockRegistry::start();
    let d1 = reg.publish_pkg("alpha", "1.0.0", "export fn val() => 100\n", &[], false);

    let dir = TempDir::new("cache_repair");
    fs::write(
        dir.0.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.och\"\n\n[dependencies]\nalpha = { package = \"alpha\", version = \"^1.0\" }\n",
    )
    .unwrap();
    fs::create_dir_all(dir.0.join("src")).unwrap();
    fs::write(
        dir.0.join("src/main.och"),
        "import \"@alpha\"\nsay(alpha.val())\n",
    )
    .unwrap();

    // Install initial locked 1.0.0
    let out = run_ochre(&dir.0, &reg.url, &["deps"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let lock_before = fs::read_to_string(dir.0.join("ochre.lock")).unwrap();
    let manifest_before = fs::read_to_string(dir.0.join("ochre.toml")).unwrap();

    // Publish a newer 1.1.0 on the registry — repair MUST NOT upgrade to 1.1.0!
    let _d2 = reg.publish_pkg("alpha", "1.1.0", "export fn val() => 110\n", &[], false);

    // 1. Healthy cache verify passes (read-only)
    let v_ok = run_ochre(&dir.0, &reg.url, &["cache", "verify"]);
    assert!(v_ok.status.success(), "{}", String::from_utf8_lossy(&v_ok.stderr));

    // 2. Corrupt an extracted source file -> verify fails, run refuses corrupted source
    let cached_src = dir.0.join(".ochre/store").join(&d1).join("src/lib.och");
    fs::write(&cached_src, "export fn val() => 999\n").unwrap();
    let v_bad = run_ochre(&dir.0, &reg.url, &["cache", "verify"]);
    assert!(!v_bad.status.success());
    assert!(String::from_utf8_lossy(&v_bad.stderr).contains("modified cached file"));
    let r_bad = run_ochre(&dir.0, &reg.url, &["run"]);
    assert!(!r_bad.status.success());

    // 3. Offline repair succeeds because verified <digest>.json archive is still intact!
    let rep_off = run_ochre(&dir.0, "http://127.0.0.1:1", &["cache", "repair", "--offline"]);
    assert!(rep_off.status.success(), "{}", String::from_utf8_lossy(&rep_off.stderr));
    assert_eq!(fs::read_to_string(dir.0.join("ochre.lock")).unwrap(), lock_before);
    assert_eq!(fs::read_to_string(dir.0.join("ochre.toml")).unwrap(), manifest_before);

    // Run uses the locked cached package without needing registry access (even if index returns 503)
    reg.set_route("/api/index/alpha", 503, b"offline".to_vec());
    let r_ok = run_ochre(&dir.0, &reg.url, &["run"]);
    assert!(r_ok.status.success(), "{}", String::from_utf8_lossy(&r_ok.stderr));
    assert_eq!(String::from_utf8_lossy(&r_ok.stdout).trim(), "100");

    // 4. Corrupt the archive JSON itself -> offline repair must fail clearly
    let archive_path = dir.0.join(".ochre/store").join(format!("{d1}.json"));
    fs::write(&archive_path, b"corrupted-json").unwrap();
    let rep_off_fail = run_ochre(&dir.0, &reg.url, &["cache", "repair", "--offline"]);
    assert!(!rep_off_fail.status.success());
    assert!(String::from_utf8_lossy(&rep_off_fail.stderr).contains("offline"));

    // 5. Online repair re-fetches exact locked 1.0.0 digest (not 1.1.0) and leaves lockfile untouched
    let rep_on = run_ochre(&dir.0, &reg.url, &["cache", "repair"]);
    assert!(rep_on.status.success(), "{}", String::from_utf8_lossy(&rep_on.stderr));
    assert_eq!(fs::read_to_string(dir.0.join("ochre.lock")).unwrap(), lock_before);
    let r_ok2 = run_ochre(&dir.0, &reg.url, &["run"]);
    assert!(r_ok2.status.success());
    assert_eq!(String::from_utf8_lossy(&r_ok2.stdout).trim(), "100");
}

#[test]
fn concurrent_deps_and_repair_coordinate_without_corruption() {
    let reg = MockRegistry::start();
    reg.publish_pkg("base", "1.0.0", "export fn b() => 7\n", &[], false);
    reg.publish_pkg(
        "mid",
        "1.0.0",
        "import \"@base\"\nexport fn m() => base.b() * 6\n",
        &[("base", "base", "^1.0")],
        false,
    );

    let dir = TempDir::new("concurrent");
    fs::write(
        dir.0.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.och\"\n\n[dependencies]\nmid = { package = \"mid\", version = \"^1.0\" }\n",
    )
    .unwrap();
    fs::create_dir_all(dir.0.join("src")).unwrap();
    fs::write(
        dir.0.join("src/main.och"),
        "import \"@mid\"\nsay(mid.m())\n",
    )
    .unwrap();

    // Launch 6 concurrent `ochre deps` processes on a cold cache
    let handles: Vec<_> = (0..6)
        .map(|_| {
            let p = dir.0.clone();
            let u = reg.url.clone();
            thread::spawn(move || run_ochre(&p, &u, &["deps"]))
        })
        .collect();
    for h in handles {
        let out = h.join().unwrap();
        assert!(
            out.status.success(),
            "concurrent deps failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let v = run_ochre(&dir.0, &reg.url, &["cache", "verify"]);
    assert!(v.status.success(), "{}", String::from_utf8_lossy(&v.stderr));
    let r = run_ochre(&dir.0, &reg.url, &["run"]);
    assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), "42");
}

#[test]
fn failed_resolution_preserves_manifest_and_lockfile_and_local_dep_publish_diagnostic() {
    let reg = MockRegistry::start();
    reg.publish_pkg("good", "1.0.0", "export fn ok() => 1\n", &[], false);
    // Cycle: cyc_a -> cyc_b -> cyc_a
    reg.publish_pkg(
        "cyc_a",
        "1.0.0",
        "export fn a() => 1\n",
        &[("b", "cyc_b", "^1.0")],
        false,
    );
    reg.publish_pkg(
        "cyc_b",
        "1.0.0",
        "export fn b() => 2\n",
        &[("a", "cyc_a", "^1.0")],
        false,
    );

    let dir = TempDir::new("rollback");
    fs::write(
        dir.0.join("ochre.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"src/main.och\"\n\n[dependencies]\ngood = { package = \"good\", version = \"^1.0\" }\n",
    )
    .unwrap();
    fs::create_dir_all(dir.0.join("src")).unwrap();
    fs::write(dir.0.join("src/main.och"), "import \"@good\"\nsay(good.ok())\n").unwrap();

    assert!(run_ochre(&dir.0, &reg.url, &["deps"]).status.success());
    let manifest_before = fs::read_to_string(dir.0.join("ochre.toml")).unwrap();
    let lock_before = fs::read_to_string(dir.0.join("ochre.lock")).unwrap();

    // Adding a cyclic package must fail without modifying ochre.toml or ochre.lock
    let add_cyc = run_ochre(&dir.0, &reg.url, &["add", "cyc_a"]);
    assert!(!add_cyc.status.success());
    assert!(String::from_utf8_lossy(&add_cyc.stderr).contains("dependency cycle"));
    assert_eq!(fs::read_to_string(dir.0.join("ochre.toml")).unwrap(), manifest_before);
    assert_eq!(fs::read_to_string(dir.0.join("ochre.lock")).unwrap(), lock_before);

    // Local path dependency publish dry-run produces clear diagnostic
    let lp = TempDir::new("local_pub");
    fs::write(lp.0.join("helper.och"), "export fn h() => 1\n").unwrap();
    fs::write(
        lp.0.join("ochre.toml"),
        "[package]\nname = \"pub_test\"\nversion = \"1.0.0\"\nedition = \"2026\"\nentry = \"src/lib.och\"\n\n[dependencies]\nhelper = { path = \"helper.och\" }\n",
    )
    .unwrap();
    fs::create_dir_all(lp.0.join("src")).unwrap();
    fs::write(lp.0.join("src/lib.och"), "import \"@helper\"\nexport fn f() => helper.h()\n").unwrap();
    let pub_out = run_ochre(&lp.0, &reg.url, &["publish", "--dry-run"]);
    assert!(!pub_out.status.success());
    assert!(
        String::from_utf8_lossy(&pub_out.stderr).contains("local path dependency @helper cannot be published"),
        "{}",
        String::from_utf8_lossy(&pub_out.stderr)
    );
}
