//! The shell a frontend may run one command in.
//!
//! The io capability's `bash` tool is the model's way to a shell. A frontend
//! (the desktop app's review pane running a `git commit`) reaches the same
//! shell through [`Shell`], so the command runs in the session's working
//! directory, under the same timeout and secret-scrubbing rules, and its
//! result is shaped as the model's would be.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::CapabilityContext;
use crate::RecoverPoisonedLock;

/// The owner of the session's shell state in its `SessionState`.
const STATE_OWNER: &str = "shell";
const CWD_KEY: &str = "cwd";

/// Where bash lives on the systems that have it in the standard place.
const BASH_PATH: &str = "/bin/bash";

/// The program every `bash` command line is run with: `/bin/bash` when it
/// exists, else `$SHELL`, else `/bin/sh`. The tool is called `bash` and the
/// model writes bash (`${PIPESTATUS[0]}`, `[[ ]]`); running the user's login
/// shell instead (zsh on a Mac) broke both, and made `*.rs` an error where
/// bash passes it on. The io capability runs it, and the permission gate
/// reads the line with the grammar of this same program, so the two cannot
/// disagree.
#[must_use]
pub fn shell_program() -> String {
    choose_shell(Path::new(BASH_PATH).is_file(), std::env::var("SHELL").ok())
}

/// [`shell_program`]'s rule on its inputs: whether `/bin/bash` exists, and
/// `$SHELL`. An unset or empty `$SHELL` is no shell.
fn choose_shell(bash_exists: bool, login_shell: Option<String>) -> String {
    if bash_exists {
        return BASH_PATH.to_string();
    }
    login_shell
        .filter(|shell| !shell.trim().is_empty())
        .unwrap_or_else(|| "/bin/sh".to_string())
}

/// The kind of program [`shell_program`] names, by its file name: how the
/// io capability reads a pipeline's exit codes back (`PIPESTATUS` in bash,
/// `pipestatus` in zsh, nothing in a shell with neither).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellFlavor {
    Bash,
    Zsh,
    Other,
}

impl ShellFlavor {
    #[must_use]
    pub fn of(program: &str) -> Self {
        match program.rsplit('/').next().unwrap_or(program) {
            "bash" => Self::Bash,
            "zsh" => Self::Zsh,
            _ => Self::Other,
        }
    }
}

/// The folder the session's next `bash` command runs in. It starts at
/// `root` (the first workspace folder) and the io capability moves it with
/// the `cd` a command ends on. Only the io capability starts it: a reader
/// uses [`shell_cwd_now`].
#[must_use]
pub fn shell_cwd(ctx: &CapabilityContext, root: &Path) -> Arc<Mutex<PathBuf>> {
    ctx.session
        .state
        .get_or_insert_with(STATE_OWNER, CWD_KEY, || Mutex::new(root.to_path_buf()))
}

/// The folder the session's next `bash` command runs in, when the io
/// capability has started the session's shell; `None` before its first
/// command, when it still runs in the first workspace folder. The permission
/// gate judges a command's relative paths from it.
#[must_use]
pub fn shell_cwd_now(ctx: &CapabilityContext) -> Option<PathBuf> {
    let cwd = ctx
        .session
        .state
        .get::<Mutex<PathBuf>>(STATE_OWNER, CWD_KEY)?;
    let cwd = cwd.lock().recover_poisoned();
    Some(cwd.clone())
}

/// The io capability's shell, as a frontend runs one command in it.
///
/// This trait is the io capability's side; a frontend never holds it. It asks
/// the session layer (`AgentOp::RunShell`), which calls this only after the
/// permission gate allowed the command as a `bash` call.
#[async_trait]
pub trait Shell: Send + Sync + 'static {
    /// Run `command` in the session's shell, as the `bash` tool would (same
    /// working directory that persists per session, same timeout/kill rules,
    /// same secret scrubbing, same output shaping), and return the tool's
    /// result string exactly as the model would receive it (the JSON of the
    /// `ToolResponse<BashData>`). Does NOT ask the permission gate: the SDK's
    /// `AgentBundle::run_shell` is the one caller, after the gate.
    async fn run(&self, ctx: &CapabilityContext, command: &str, timeout_secs: u32) -> String;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_is_the_shell_when_it_exists() {
        // The login shell is the user's, not the tool's: the model writes bash.
        assert_eq!(choose_shell(true, Some("/bin/zsh".into())), "/bin/bash");
        assert_eq!(choose_shell(true, None), "/bin/bash");
    }

    #[test]
    fn without_bash_the_login_shell_then_sh() {
        assert_eq!(choose_shell(false, Some("/bin/zsh".into())), "/bin/zsh");
        assert_eq!(choose_shell(false, None), "/bin/sh");
        assert_eq!(choose_shell(false, Some("  ".into())), "/bin/sh");
        assert_eq!(choose_shell(false, Some(String::new())), "/bin/sh");
    }

    #[test]
    fn the_flavor_is_read_from_the_file_name() {
        assert_eq!(ShellFlavor::of("/bin/bash"), ShellFlavor::Bash);
        assert_eq!(ShellFlavor::of("bash"), ShellFlavor::Bash);
        assert_eq!(ShellFlavor::of("/usr/bin/zsh"), ShellFlavor::Zsh);
        assert_eq!(ShellFlavor::of("/bin/sh"), ShellFlavor::Other);
        assert_eq!(ShellFlavor::of("/usr/local/bin/fish"), ShellFlavor::Other);
    }
}
