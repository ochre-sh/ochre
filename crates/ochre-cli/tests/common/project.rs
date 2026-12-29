use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

pub struct Project(pub PathBuf);
impl Project {
    pub fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ochre-cli-{label}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    pub fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }

    pub fn edition(&self, dependencies: &str) {
        self.write("ochre.toml",&format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nentry = \"main.och\"\n[dependencies]\n{dependencies}"));
    }

    pub fn json(&self, args: &[&str], success: bool) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_ochre"))
            .current_dir(&self.0)
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(if success { 0 } else { 1 }),
            "{args:?}: {out:?}"
        );
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], success);
        assert_eq!(v["schema_version"], 1);
        assert_eq!(v["compiler_version"], env!("CARGO_PKG_VERSION"));
        v
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
