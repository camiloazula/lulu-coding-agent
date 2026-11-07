//! The OS sandbox a `bash` child runs in (`docs/design/sandbox.md`).
//!
//! lulu never sandboxes its own process: applying a sandbox is irreversible,
//! and the frontend has to keep writing its sessions, its config and its logs.
//! The child is lulu's own program started again in launcher mode. The
//! launcher reads the [`Plan`] it was handed, applies it (Seatbelt on macOS,
//! Landlock on Linux, through the `nono` crate) and only then `exec`s the
//! shell, which replaces it: the pid, the process group, the pipes and the
//! working directory are the ones the io capability set up. This is what
//! `nono run` does itself, and it keeps the sandbox's setup out of a `fork` of
//! a multithreaded process, where Seatbelt's `sandbox_init` would allocate.
//!
//! A program built on the SDK calls [`enter`] first thing in `main`. That one
//! call both handles launcher mode (it never returns there) and records the
//! program as the launcher, so a program cannot be named the launcher without
//! being able to act as one. A program that never calls it has no launcher,
//! and with the sandbox on its commands are denied, not run bare
//! (fail-safe, `docs/design/approvals.md`).
//!
//! On Windows nothing here applies: nono has no backend there, the settings
//! are absent and commands run without a sandbox ([`Support::Unavailable`]).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The environment variable that carries the [`Plan`] to the launcher. The
/// launcher removes it before it `exec`s the shell, so no command sees it.
pub(crate) const PLAN_VAR: &str = "LULU_SANDBOX_PLAN";

/// Set in a sandboxed command's environment to the sandbox's mechanism
/// (`Seatbelt`, `Landlock`). A lulu started inside that command (lulu working
/// on lulu) reads it: macOS refuses a second, different Seatbelt profile in a
/// sandboxed process, so its launcher runs the command under the sandbox it is
/// already in rather than refusing it.
pub const INSIDE_VAR: &str = "LULU_SANDBOXED";

/// The exit code of a launcher that could not apply the sandbox. Paired with
/// [`FAILURE_SENTINEL`] at the start of stderr, so a command that exits 125 on
/// its own is never read as one.
pub(crate) const FAILURE_EXIT: i32 = 125;

/// What a failed launcher writes first on stderr, before its reason. The
/// record separator cannot start a line a shell prints by accident.
pub(crate) const FAILURE_SENTINEL: &str = "\u{1e}lulu-sandbox: ";

/// The sandbox's settings, the io capability's (`capabilities.io-local.configurations`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The master switch (`sandbox`).
    pub enabled: bool,
    /// Whether a command may use the network (`sandbox_network`).
    pub network: bool,
    /// Whether credentials are kept from a command (`sandbox_secrets`).
    pub secrets: bool,
    /// Whether a command may see and signal processes outside its sandbox
    /// (`sandbox_processes`).
    pub processes: bool,
    /// More folders a command may write (`sandbox_writable`).
    pub writable: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            network: true,
            secrets: true,
            processes: true,
            writable: Vec::new(),
        }
    }
}

/// Whether this platform has the sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Support {
    /// It can be applied; `mechanism` is the kernel's (`Seatbelt`, `Landlock`).
    Available { mechanism: &'static str },
    /// It cannot, and why (`unavailable on Windows`, or what the kernel lacks).
    Unavailable { reason: String },
}

impl Support {
    /// The words a frontend shows for a platform without the sandbox.
    pub const WINDOWS: &'static str = "unavailable on Windows";

    #[must_use]
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }
}

/// What this platform's kernel offers, asked once per process.
#[must_use]
pub fn support() -> Support {
    platform::support()
}

/// Start of every program built on the SDK: call it first in `main`, before
/// anything else runs. In launcher mode it applies the sandbox and becomes the
/// command (it never returns); otherwise it records this program as the
/// launcher and returns. Calling it later than first, or from a library, is a
/// bug: the launcher must not have done anything else before it applies the
/// sandbox.
pub fn enter() {
    platform::enter();
}

/// What one sandboxed command may do. Built by the io capability for each
/// command, serialized to the launcher, and turned into nono's capability set
/// there. Every path is absolute and exists when the plan is built.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Plan {
    /// The program the launcher `exec`s and its arguments.
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    /// Folders the command may read (with everything under them).
    pub(crate) read_dirs: Vec<PathBuf>,
    /// Folders the command may read and write.
    pub(crate) write_dirs: Vec<PathBuf>,
    /// Single files the command may read and write (`/dev/null` on Linux).
    pub(crate) write_files: Vec<PathBuf>,
    /// Folders under a writable one that stay read-only (each source's
    /// `.lulu`, the Lulu home). Seatbelt denies writes there; Landlock has no
    /// deny inside a grant, so on Linux the guards are what protect them.
    pub(crate) read_only: Vec<PathBuf>,
    /// Paths the command may not read at all (credentials, ticket #708).
    pub(crate) hidden: Vec<PathBuf>,
    pub(crate) network: bool,
    pub(crate) processes: bool,
}

/// What a plan is built from: the session's sources and the settings.
pub(crate) struct PlanInput<'a> {
    pub(crate) sources: &'a [PathBuf],
    pub(crate) settings: &'a Settings,
    pub(crate) home: Option<PathBuf>,
    pub(crate) lulu_home: Option<PathBuf>,
    pub(crate) temp: PathBuf,
    pub(crate) target_dir: Option<PathBuf>,
}

impl PlanInput<'_> {
    /// The input for this process: `$HOME`, the Lulu home, the temp dir and
    /// `$CARGO_TARGET_DIR` as the environment names them.
    pub(crate) fn current<'a>(sources: &'a [PathBuf], settings: &'a Settings) -> PlanInput<'a> {
        PlanInput {
            sources,
            settings,
            home: std::env::home_dir(),
            lulu_home: Some(config::StorageDirs::lulu_home().root().to_path_buf()),
            temp: std::env::temp_dir(),
            target_dir: std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from),
        }
    }
}

/// Folders under `$HOME` a build writes, measured by running a build, `git`
/// and `npm` inside the sandbox (`docs/design/sandbox.md`, "Folders a build
/// writes"). `~/.cargo/bin` is not one: `cargo install` writing a program that
/// later runs outside the sandbox is the user's call.
pub(crate) const HOME_CACHES: &[&str] = &[
    ".cargo/registry",
    ".cargo/git",
    ".rustup",
    ".npm",
    ".cache",
    #[cfg(target_os = "macos")]
    "Library/Caches",
    #[cfg(target_os = "macos")]
    "Library/Logs",
];

/// Folders outside `$HOME` every command may write: the temp folders.
#[cfg(target_os = "macos")]
const SYSTEM_WRITE_DIRS: &[&str] = &["/tmp", "/private/tmp", "/dev"];
#[cfg(not(target_os = "macos"))]
const SYSTEM_WRITE_DIRS: &[&str] = &["/tmp", "/dev/pts", "/dev/shm"];

/// Device files every command may write, where a folder grant is too wide.
#[cfg(target_os = "macos")]
const SYSTEM_WRITE_FILES: &[&str] = &[];
#[cfg(not(target_os = "macos"))]
const SYSTEM_WRITE_FILES: &[&str] = &["/dev/null", "/dev/zero", "/dev/full", "/dev/tty"];

impl Plan {
    /// The plan for `program args…` under `input`'s sources and settings.
    /// Folders that do not exist are left out (nono grants only existing
    /// paths); a source that does not exist was already refused as a
    /// workspace.
    pub(crate) fn new(program: String, args: Vec<String>, input: &PlanInput<'_>) -> Self {
        let settings = input.settings;
        let mut write_dirs: Vec<PathBuf> = Vec::new();
        let push_dir = |dirs: &mut Vec<PathBuf>, path: PathBuf| {
            if path.is_dir() && !dirs.contains(&path) {
                dirs.push(path);
            }
        };
        for source in input.sources {
            push_dir(&mut write_dirs, source.clone());
        }
        push_dir(&mut write_dirs, input.temp.clone());
        for dir in SYSTEM_WRITE_DIRS {
            push_dir(&mut write_dirs, PathBuf::from(dir));
        }
        if let Some(home) = &input.home {
            for cache in HOME_CACHES {
                push_dir(&mut write_dirs, home.join(cache));
            }
        }
        if let Some(target) = &input.target_dir {
            push_dir(&mut write_dirs, target.clone());
        }
        for extra in &settings.writable {
            if extra.is_absolute() {
                push_dir(&mut write_dirs, extra.clone());
            }
        }
        let write_files = SYSTEM_WRITE_FILES
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.exists())
            .collect();
        let mut read_only: Vec<PathBuf> = input
            .sources
            .iter()
            .map(|source| source.join(".lulu"))
            .filter(|path| path.is_dir())
            .collect();
        if let Some(lulu_home) = input.lulu_home.as_ref().filter(|path| path.is_dir()) {
            read_only.push(lulu_home.clone());
        }
        let hidden = if settings.secrets {
            hidden_paths(input)
        } else {
            Vec::new()
        };
        Self {
            program,
            args,
            read_dirs: vec![PathBuf::from("/")],
            write_dirs,
            write_files,
            read_only,
            hidden,
            network: settings.network,
            processes: settings.processes,
        }
    }

    /// Whether `path` is one this plan lets the command write.
    #[cfg(test)]
    pub(crate) fn writes(&self, path: &std::path::Path) -> bool {
        self.write_dirs.iter().any(|dir| path.starts_with(dir))
            && !self.read_only.iter().any(|dir| path.starts_with(dir))
    }
}

/// The credential paths kept from a command when `sandbox_secrets` is on.
/// Filled by ticket #708; until then the environment scrub is the one
/// protection, as before.
fn hidden_paths(_input: &PlanInput<'_>) -> Vec<PathBuf> {
    Vec::new()
}

/// Why a launcher could not run its command, from what it wrote on stderr
/// before it exited. `None` when the command ran (whatever it exited with).
pub(crate) fn launcher_failure(exit_code: i32, stderr: &str) -> Option<String> {
    if exit_code != FAILURE_EXIT {
        return None;
    }
    stderr
        .strip_prefix(FAILURE_SENTINEL)
        .map(|reason| reason.trim().to_string())
}

/// Why the sandbox cannot be applied to a command now, or `None` when it can.
pub(crate) fn blocked() -> Option<String> {
    match support() {
        Support::Unavailable { reason } => Some(reason),
        Support::Available { .. } => platform::launcher()
            .is_none()
            .then(|| "this program has no sandbox launcher: it must call `capability_io::sandbox::enter()` first in `main`".to_string()),
    }
}

/// Point `cmd` at the launcher with `plan`. The caller checked [`blocked`].
pub(crate) fn launch(cmd: &mut tokio::process::Command, plan: &Plan) -> Result<(), String> {
    platform::launch(cmd, plan)
}

/// The tokio command a sandboxed run starts: the launcher program, or the
/// shell itself where there is none.
pub(crate) fn program() -> Option<PathBuf> {
    platform::launcher()
}

#[cfg(unix)]
mod platform;

#[cfg(not(unix))]
mod platform {
    //! Windows: no backend. The signatures match the Unix ones so every
    //! caller compiles on both (`just check-windows`).
    use std::path::PathBuf;

    use super::{Plan, Support};

    pub(super) fn support() -> Support {
        Support::Unavailable {
            reason: Support::WINDOWS.to_string(),
        }
    }

    pub(super) fn enter() {}

    pub(super) fn launcher() -> Option<PathBuf> {
        None
    }

    pub(super) fn launch(_cmd: &mut tokio::process::Command, _plan: &Plan) -> Result<(), String> {
        Err(Support::WINDOWS.to_string())
    }
}

#[cfg(test)]
mod tests;
