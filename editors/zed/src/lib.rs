use zed_extension_api as zed;

struct OchreExtension;

impl zed::Extension for OchreExtension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        _language_server_id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::Command> {
        let path = worktree.which("ochre").ok_or_else(|| {
            "ochre binary not found in PATH — install with: curl -fsSL https://raw.githubusercontent.com/ochre-sh/ochre/main/install.sh | sh"
                .to_string()
        })?;
        Ok(zed::Command {
            command: path,
            args: vec!["lsp".to_string()],
            env: Default::default(),
        })
    }
}

zed::register_extension!(OchreExtension);
