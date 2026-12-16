// Browser files live only for one invocation of run_ochre.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static FILES: std::cell::RefCell<std::collections::BTreeMap<String,String>> = Default::default();
}

#[cfg(target_arch = "wasm32")]
pub fn reset() {
    FILES.with_borrow_mut(|files| files.clear());
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn read(path: &str) -> std::io::Result<String> {
    FILES.with_borrow(|files| {
        files.get(path).cloned().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no file `{path}` in this run"),
            )
        })
    })
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn write(path: &str, text: &str, append: bool) -> std::io::Result<()> {
    FILES.with_borrow_mut(|files| {
        let data = files.entry(path.to_owned()).or_default();
        if !append {
            data.clear();
        }
        data.push_str(text);
    });
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read(path: &str) -> std::io::Result<String> {
    std::fs::read_to_string(path)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write(path: &str, text: &str, append: bool) -> std::io::Result<()> {
    use std::io::Write;
    if !append {
        return std::fs::write(path, text);
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(text.as_bytes())
}
