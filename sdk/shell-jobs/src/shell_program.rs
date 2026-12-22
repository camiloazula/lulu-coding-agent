//! The program every command line is run with, and the kind of it.
//!
//! The model writes bash and the tool is called `bash`. On Unix that is
//! `/bin/bash`; on Windows it is Git for Windows' `bash.exe`, and no other:
//! PowerShell and cmd are never the shell.

use std::sync::OnceLock;

#[cfg(any(windows, test))]
mod git_bash;

/// Where bash lives on the systems that have it in the standard place.
#[cfg(any(not(windows), test))]
const BASH_PATH: &str = "/bin/bash";

/// There is no shell to run a command with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ShellProgramError {
    #[error("no bash was found: install Git for Windows, or set `LULU_BASH` to its `bash.exe`")]
    NoGitBash,
}

/// The program every `bash` command line is run with. On Unix `/bin/bash`
/// when it exists, else `$SHELL`, else `/bin/sh`: the tool is called `bash`
/// and the model writes bash (`${PIPESTATUS[0]}`, `[[ ]]`); running the
/// user's login shell instead (zsh on a Mac) broke both, and made `*.rs` an
/// error where bash passes it on. On Windows Git for Windows' `bash.exe`
/// (`git_bash`). The io capability runs it, and the permission gate reads the
/// line with the grammar of this same program, so the two cannot disagree.
/// Found once: it is a fact of the machine.
///
/// # Errors
///
/// [`ShellProgramError::NoGitBash`] on a Windows machine with no Git Bash.
pub fn shell_program() -> Result<String, ShellProgramError> {
    static FOUND: OnceLock<Result<String, ShellProgramError>> = OnceLock::new();
    FOUND.get_or_init(find_shell).clone()
}

#[cfg(not(windows))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "one signature with Windows, where there may be no shell"
)]
fn find_shell() -> Result<String, ShellProgramError> {
    let bash_exists = std::path::Path::new(BASH_PATH).is_file();
    Ok(choose_shell(bash_exists, std::env::var("SHELL").ok()))
}

#[cfg(windows)]
fn find_shell() -> Result<String, ShellProgramError> {
    git_bash::find(&git_bash::Machine::current(), std::path::Path::is_file)
        .and_then(|bash| bash.into_os_string().into_string().ok())
        .ok_or(ShellProgramError::NoGitBash)
}

/// The Unix rule of [`shell_program`] on its inputs: whether `/bin/bash`
/// exists, and `$SHELL`. An unset or empty `$SHELL` is no shell.
#[cfg(any(not(windows), test))]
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
        let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
        let lower = name.to_ascii_lowercase();
        match lower.strip_suffix(".exe").unwrap_or(name) {
            "bash" => Self::Bash,
            "zsh" => Self::Zsh,
            _ => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests;
