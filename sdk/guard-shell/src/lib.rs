//! Reads a shell command line and says whether it is safe to run without
//! asking, or risky and why: [`classify`].
//!
//! It works in three steps:
//!
//! 1. **Split** the line into units, one per program it runs, with the
//!    grammar of the shell that runs it ([`Shell`]). Chains (`&&`, `;`),
//!    pipes, substitutions (`$(…)`), loops and blocks are walked, every
//!    branch whether or not it would run. Wrappers (`sudo`, `env`, `xargs`,
//!    `find -exec`, `Start-Process`, `start`) are taken off, and a shell
//!    started with a script (`bash -c`, `eval`, `cmd /c`,
//!    `powershell -Command`, `Invoke-Expression`) has that script split in
//!    its own grammar.
//! 2. **Detect** with rules that read a unit's program, flags, operands and
//!    redirects, never the raw text, and judge each path by where it
//!    resolves against [`Paths`].
//! 3. **Combine**: the line is safe only when no unit is risky, and a risky
//!    line carries every finding.
//!
//! What cannot be read is risky: a program or a script known only when it
//! runs, a line the grammar cannot parse, shells nested past a limit.
//! Nothing here touches the file system or the environment: paths are
//! resolved by their spelling, against the directories the caller passes,
//! the same way on every host, so a Windows line is judged on macOS as it
//! would be on Windows.

mod cmd;
mod detect;
mod launch;
mod path;
mod posix;
mod powershell;
mod unit;

use std::path::PathBuf;

/// The shell that runs the line, whose grammar splits it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shell {
    /// `sh`, `bash`, `zsh` and the shells that share their syntax.
    Posix,
    /// Windows PowerShell and PowerShell 7 (`pwsh`).
    PowerShell,
    /// The Windows command prompt (`cmd.exe`).
    Cmd,
}

impl Shell {
    /// The shell a program runs lines in, by its name or path (`$SHELL`,
    /// `/bin/zsh`, `pwsh.exe`): the POSIX shells, PowerShell and cmd.
    /// `None` for a shell with no grammar here (fish, csh); reading such a
    /// line as [`Shell::Posix`] is still fail-safe, since what the grammar
    /// cannot parse comes back risky.
    #[must_use]
    pub fn for_program(program: &str) -> Option<Self> {
        let name = program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(program)
            .to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        match name {
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "mksh" | "ash" | "yash" => Some(Self::Posix),
            "powershell" | "pwsh" => Some(Self::PowerShell),
            "cmd" => Some(Self::Cmd),
            _ => None,
        }
    }
}

/// The directories a command's paths are judged against.
///
/// Paths are judged by their spelling alone, so these must be spelled the
/// way the command's own paths will resolve: absolute, and either all
/// canonical or all as the user wrote them. A relative `cwd` puts every
/// relative path outside the workspace, and so does a `cwd` read through a
/// symlink (`/private/tmp/…`) when the workspace is spelled without it
/// (`/tmp/…`). With no workspace at all, every path is outside.
#[derive(Debug, Clone)]
pub struct Paths {
    /// Where the command runs: relative paths resolve from here.
    pub cwd: PathBuf,
    /// The user's home directory: `~`, `$HOME`, `%USERPROFILE%`.
    pub home: PathBuf,
    /// The workspace folders: what is inside them is the agent's to change.
    pub workspaces: Vec<PathBuf>,
}

/// What [`classify`] concluded about a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assessment {
    /// No rule found anything: it can run without asking.
    Safe,
    /// At least one rule found something; every finding, in the order the
    /// line reads.
    Risky(Vec<Finding>),
}

impl Assessment {
    /// Whether the line can run without asking.
    pub fn is_safe(&self) -> bool {
        matches!(self, Self::Safe)
    }

    /// What made the line risky; empty when it is safe.
    pub fn findings(&self) -> &[Finding] {
        match self {
            Self::Safe => &[],
            Self::Risky(findings) => findings,
        }
    }
}

/// One reason a line is risky.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Finding {
    /// The rule that found it.
    pub rule: Rule,
    /// What it would do, in a few words a permission prompt can show:
    /// `deletes your home directory`.
    pub reason: String,
    /// The argument it is about, as written, where there is one: `~`.
    pub target: Option<String>,
}

/// The rules a line is judged by. Each finding names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    /// Deletes files beyond the workspace, the workspace itself, a sensitive
    /// file, or a path known only when it runs.
    Delete,
    /// Formats, repartitions or writes over a disk.
    WipeDisk,
    /// Writes into a file beyond the workspace or a sensitive one.
    Overwrite,
    /// Throws away work git cannot give back: uncommitted changes,
    /// untracked files, stashes, unmerged branches.
    GitDiscard,
    /// Rewrites or deletes branches on a remote.
    GitRemote,
    /// Rewrites the repository's history or what git keeps to recover it.
    GitHistory,
    /// Changes permissions or ownership beyond the workspace, or opens files
    /// to everyone.
    Permissions,
    /// Changes how the system runs: the registry, boot settings, restore
    /// points, accounts, the firewall, antivirus, script policy.
    SystemSettings,
    /// Runs as root or administrator.
    Elevated,
    /// Runs a script it downloads.
    RunDownloaded,
    /// Runs commands read from its input (a pipe, a here-document), which
    /// the line does not show.
    RunInput,
    /// Shuts the computer down, restarts it, or stops every process.
    StopSystem,
    /// Runs a program or a script known only when it runs.
    Unknown,
    /// The line, or part of it, cannot be read.
    Unreadable,
}

/// Judge `command`, run by `shell` with the directories in `paths`.
pub fn classify(command: &str, shell: Shell, paths: &Paths) -> Assessment {
    let split = unit::split(command, shell);
    let findings = detect::findings(&split, &path::Resolver::new(paths));
    if findings.is_empty() {
        Assessment::Safe
    } else {
        Assessment::Risky(findings)
    }
}
