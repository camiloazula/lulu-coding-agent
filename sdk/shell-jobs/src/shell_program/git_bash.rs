//! Where Git for Windows' `bash.exe` is: the rule on what it reads of the
//! machine. Paths are compared by their text, with either separator and in any
//! case, as Windows reads them, so the rule is tested on every platform.
//!
//! `%SystemRoot%\System32\bash.exe` is WSL's launcher and the one under
//! `\WindowsApps\` a store stub, so neither is ever taken.

use std::path::{Path, PathBuf};

/// What the rule reads of the machine.
#[derive(Debug, Default)]
pub(super) struct Machine {
    /// `LULU_BASH`: the user's own choice, taken first.
    pub(super) chosen: Option<PathBuf>,
    /// The folders of `PATH`.
    pub(super) path: Vec<PathBuf>,
    /// The folders Git for Windows installs under.
    pub(super) program_folders: Vec<PathBuf>,
    /// `%SystemRoot%`.
    pub(super) system_root: PathBuf,
}

impl Machine {
    #[cfg(windows)]
    pub(super) fn current() -> Self {
        let folder = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let program_folders = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(folder)
            .chain(folder("LocalAppData").map(|data| data.join("Programs")))
            .collect();
        Self {
            chosen: folder("LULU_BASH"),
            path: std::env::var_os("PATH")
                .map(|path| std::env::split_paths(&path).collect())
                .unwrap_or_default(),
            program_folders,
            system_root: folder("SystemRoot").unwrap_or_else(|| PathBuf::from(r"C:\Windows")),
        }
    }
}

/// The first `bash.exe` of: `LULU_BASH`; `bin\bash.exe` of the installation
/// a `git.exe` on `PATH` belongs to; `Git\bin\bash.exe` of the program
/// folders; a `bash.exe` on `PATH`. A candidate is a file named `bash.exe`,
/// spelled from a drive or a share (a relative one would be looked up in the
/// project), and outside `%SystemRoot%` and `\WindowsApps\`.
pub(super) fn find(machine: &Machine, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let beside_git = machine
        .path
        .iter()
        .filter(|folder| is_rooted(folder) && is_file(&folder.join("git.exe")))
        .filter_map(|folder| installation(folder))
        .map(|root| root.join("bin").join("bash.exe"));
    let installed = machine
        .program_folders
        .iter()
        .map(|folder| folder.join("Git").join("bin").join("bash.exe"));
    let on_path = machine.path.iter().map(|folder| folder.join("bash.exe"));
    machine
        .chosen
        .iter()
        .cloned()
        .chain(beside_git)
        .chain(installed)
        .chain(on_path)
        .find(|candidate| {
            is_rooted(candidate)
                && is_named(candidate, "bash.exe")
                && !is_refused(candidate, &machine.system_root)
                && is_file(candidate)
        })
}

/// The Git for Windows folder whose `git.exe` sits in `folder`: its `cmd`,
/// its `bin` or its `mingw64\bin`.
fn installation(folder: &Path) -> Option<&Path> {
    let parent = folder.parent()?;
    if is_named(folder, "cmd") {
        Some(parent)
    } else if !is_named(folder, "bin") {
        None
    } else if is_named(parent, "mingw64") {
        parent.parent()
    } else {
        Some(parent)
    }
}

fn is_named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|found| found.eq_ignore_ascii_case(name))
}

/// `path` as Windows compares it: lower case, with `/`.
fn spelled(path: &Path) -> String {
    path.to_string_lossy()
        .to_ascii_lowercase()
        .replace('\\', "/")
}

/// Whether `path` starts at a drive or a share.
fn is_rooted(path: &Path) -> bool {
    let text = spelled(path);
    text.starts_with("//") || text.get(1..3) == Some(":/")
}

fn is_refused(candidate: &Path, system_root: &Path) -> bool {
    let text = spelled(candidate);
    let system = spelled(system_root);
    text.contains("/windowsapps/")
        || text
            .strip_prefix(system.trim_end_matches('/'))
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests;
