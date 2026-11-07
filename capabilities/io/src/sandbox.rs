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
/// the plan's nonce on stderr ([`failure_mark`]), so a command that exits 125
/// on its own, or prints a line like the launcher's, is never read as one.
pub(crate) const FAILURE_EXIT: i32 = 125;

/// What a failed launcher's line on stderr starts with, before the plan's
/// nonce and its reason ([`failure_mark`]).
pub(crate) const FAILURE_SENTINEL: &str = "\u{1e}lulu-sandbox ";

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

/// The plan format's version. The launcher refuses a plan of another version
/// or with a field it does not know: a lulu replaced on disk while a frontend
/// runs (`cargo install`) must not drop a restriction it cannot read.
pub(crate) const PLAN_VERSION: u32 = 1;

/// What one sandboxed command may do. Built by the io capability for each
/// command, serialized to the launcher, and turned into nono's capability set
/// there. Every granted path is absolute and exists when the plan is built; a
/// denied one need not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    pub(crate) version: u32,
    /// Random per command: the launcher's failure line carries it, and the
    /// command never sees it (the plan leaves the environment before `exec`),
    /// so a command cannot print a refusal that reads as the launcher's.
    pub(crate) nonce: String,
    /// The program the launcher `exec`s and its arguments.
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    /// Folders the command may read (with everything under them).
    pub(crate) read_dirs: Vec<PathBuf>,
    /// Folders the command may read and write.
    pub(crate) write_dirs: Vec<PathBuf>,
    /// Single files the command may read and write (`/dev/null` on Linux).
    pub(crate) write_files: Vec<PathBuf>,
    /// Paths under a writable folder that stay read-only, there or not: each
    /// source's `.lulu`, the Lulu home, and a repository's `.git/config` and
    /// `.git/hooks`, which lulu's own git and the user's later commit would run
    /// outside the sandbox. Seatbelt denies writes there; Landlock has no deny
    /// inside a grant, so on Linux the guards are what protect them.
    pub(crate) read_only: Vec<PathBuf>,
    /// Folders under which no `.lulu` folder may be written, at any depth: a
    /// project config in a subfolder is found by a lulu started there.
    pub(crate) no_lulu_below: Vec<PathBuf>,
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
}

impl PlanInput<'_> {
    /// The input for this process: `$HOME`, the Lulu home and the temp dir as
    /// the environment names them. Not `$CARGO_TARGET_DIR`: a variable is not
    /// the user's choice of what a command may write (the program under test
    /// can live there), so a target folder outside the workspace goes in
    /// `sandbox_writable`.
    pub(crate) fn current<'a>(sources: &'a [PathBuf], settings: &'a Settings) -> PlanInput<'a> {
        PlanInput {
            sources,
            settings,
            home: std::env::home_dir(),
            lulu_home: Some(config::StorageDirs::lulu_home().root().to_path_buf()),
            temp: std::env::temp_dir(),
        }
    }
}

/// Folders under `$HOME` a build writes, measured by running a build, `git`
/// and `npm` inside the sandbox (`docs/design/sandbox.md`, "Folders a build
/// writes"). Not `~/.cargo/bin` nor `~/.rustup`: a program written there runs
/// outside the sandbox later, which is the user's call (`!cmd`).
pub(crate) const HOME_CACHES: &[&str] = &[
    ".cargo/registry",
    ".cargo/git",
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
const SYSTEM_WRITE_FILES: &[&str] = &["/dev/null", "/dev/zero", "/dev/full"];

/// The parts of a git directory that make git run a program: its config
/// (`core.fsmonitor`, `core.hooksPath`, filters, aliases) and its hooks.
const GIT_RUNS: &[&str] = &["config", "hooks"];

/// A path as the file system names it, or as given when it is not there.
fn canonical(path: &std::path::Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The git directories behind `source`, each `(dir, writable)`: its own
/// `.git` folder (writable as part of the source), or, for a linked worktree
/// (`.git` is a file), its `gitdir` and the repository's common directory,
/// which lie outside the source and which git writes objects and refs to.
///
/// A `.git` file is text anyone can write, so it is trusted only when git's
/// own back-link agrees: the `gitdir` is `<common>/worktrees/<name>`, its
/// `commondir` names that `<common>`, a `.git` folder, and its `gitdir` file
/// names this very `.git` file. A command cannot make that link where it may
/// not already write (the repository is outside the sandbox), so a `.git`
/// file that points anywhere else grants nothing.
fn git_dirs(source: &std::path::Path) -> Vec<(PathBuf, bool)> {
    let dot_git = source.join(".git");
    if dot_git.is_dir() {
        return vec![(dot_git, false)];
    }
    linked_worktree(&dot_git)
        .map(|(gitdir, common)| vec![(gitdir, true), (common, true)])
        .unwrap_or_default()
}

/// The `(gitdir, common)` a `.git` file names, when git's back-link agrees.
fn linked_worktree(dot_git: &std::path::Path) -> Option<(PathBuf, PathBuf)> {
    let text = std::fs::read_to_string(dot_git).ok()?;
    let named = text.lines().find_map(|line| line.strip_prefix("gitdir:"))?;
    let gitdir = dot_git.parent()?.join(named.trim()).canonicalize().ok()?;
    let worktrees = gitdir.parent()?;
    let common = worktrees.parent()?;
    let shaped = worktrees.file_name()? == "worktrees" && common.file_name()? == ".git";
    let commondir = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let named_common = gitdir.join(commondir.trim()).canonicalize().ok()?;
    let back = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
    let back = PathBuf::from(back.trim()).canonicalize().ok()?;
    let linked = back == dot_git.canonicalize().ok()?;
    (shaped && named_common == common && common.is_dir() && linked)
        .then(|| (gitdir.clone(), common.to_path_buf()))
}

/// Each worktree's own config (`config.worktree`) of a common directory: it
/// can name a program too, once the repository allows it.
fn worktree_configs(git_dir: &std::path::Path) -> Vec<PathBuf> {
    let mut configs = vec![git_dir.join("config.worktree")];
    if let Ok(entries) = std::fs::read_dir(git_dir.join("worktrees")) {
        for entry in entries.flatten() {
            configs.push(entry.path().join("config.worktree"));
        }
    }
    configs
}

/// A fresh per-command nonce, from the process's random hasher keys, the
/// time and a counter.
fn nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos()),
    );
    format!("{:016x}", hasher.finish())
}

impl Plan {
    /// The plan for `program args…` under `input`'s sources and settings.
    /// Folders that do not exist are not granted (nono grants only existing
    /// paths); denied ones are listed whether they exist or not.
    pub(crate) fn new(program: String, args: Vec<String>, input: &PlanInput<'_>) -> Self {
        let settings = input.settings;
        let sources: Vec<PathBuf> = input.sources.iter().map(|path| canonical(path)).collect();
        let mut write_dirs: Vec<PathBuf> = Vec::new();
        let push_dir = |dirs: &mut Vec<PathBuf>, path: PathBuf| {
            if path.is_dir() && !dirs.contains(&path) {
                dirs.push(path);
            }
        };
        let mut read_only: Vec<PathBuf> = Vec::new();
        for source in &sources {
            push_dir(&mut write_dirs, source.clone());
            read_only.push(source.join(".lulu"));
            let dot_git = source.join(".git");
            if !dot_git.is_dir() {
                // A `.git` file (a worktree's pointer), or none yet: a
                // command may not write one, which would name the folder the
                // next command's plan grants.
                read_only.push(dot_git);
            }
            for (git_dir, writable) in git_dirs(source) {
                if writable {
                    push_dir(&mut write_dirs, git_dir.clone());
                }
                for part in GIT_RUNS {
                    read_only.push(git_dir.join(part));
                }
                read_only.push(git_dir.join("modules"));
                read_only.extend(worktree_configs(&git_dir));
            }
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
        for extra in &settings.writable {
            if extra.is_absolute() {
                push_dir(&mut write_dirs, canonical(extra));
            }
        }
        let write_files = SYSTEM_WRITE_FILES
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.exists())
            .collect();
        if let Some(lulu_home) = &input.lulu_home {
            read_only.push(canonical(lulu_home));
        }
        let hidden = if settings.secrets {
            hidden_paths(input)
        } else {
            Vec::new()
        };
        Self {
            version: PLAN_VERSION,
            nonce: nonce(),
            program,
            args,
            read_dirs: vec![PathBuf::from("/")],
            write_dirs,
            write_files,
            read_only,
            no_lulu_below: sources,
            hidden,
            network: settings.network,
            processes: settings.processes,
        }
    }

    /// Why this plan cannot sandbox anything, or `None`:
    /// - a source is the disk's root or holds the home folder, so writing it
    ///   is writing everything a sandbox is for (shell start-up files, launch
    ///   agents, `~/.cargo/bin`);
    /// - the launcher is a file the command may write, so a command could
    ///   replace the program that sandboxes the next one (lulu working on
    ///   lulu from its own `target`).
    pub(crate) fn refusal(
        &self,
        home: Option<&std::path::Path>,
        launcher: &std::path::Path,
    ) -> Option<String> {
        let home = home.map(canonical);
        for source in &self.no_lulu_below {
            let holds_home = home.as_ref().is_some_and(|home| home.starts_with(source));
            if source.parent().is_none() || holds_home {
                return Some(format!(
                    "the workspace {} holds your home folder, and a sandbox that may write it \
                     protects nothing; open a project folder",
                    source.display()
                ));
            }
        }
        let launcher = canonical(launcher);
        if self.write_dirs.iter().any(|dir| launcher.starts_with(dir))
            && !self.read_only.iter().any(|dir| launcher.starts_with(dir))
        {
            return Some(format!(
                "this program runs from {}, which its commands may write, so a command could \
                 replace the program that sandboxes the next one; run an installed lulu \
                 (`cargo install --path clients/cli`)",
                launcher.display()
            ));
        }
        None
    }

    /// Whether `path` is one this plan lets the command write.
    #[cfg(test)]
    pub(crate) fn writes(&self, path: &std::path::Path) -> bool {
        let lulu_below = self.no_lulu_below.iter().any(|source| {
            path.strip_prefix(source)
                .is_ok_and(|rest| rest.components().any(|part| part.as_os_str() == ".lulu"))
        });
        self.write_dirs.iter().any(|dir| path.starts_with(dir))
            && !self.read_only.iter().any(|dir| path.starts_with(dir))
            && !lulu_below
    }
}

/// The credential paths kept from a command when `sandbox_secrets` is on.
/// Filled by ticket #708; until then the environment scrub is the one
/// protection, as before.
fn hidden_paths(_input: &PlanInput<'_>) -> Vec<PathBuf> {
    Vec::new()
}

/// The start of the line a failed launcher writes on stderr for `nonce`.
pub(crate) fn failure_mark(nonce: &str) -> String {
    format!("{FAILURE_SENTINEL}{nonce}: ")
}

/// Why a launcher could not run its command, from the line it wrote on
/// stderr before it exited, marked with the plan's `nonce`. `None` when the
/// command ran, whatever it exited with or printed.
pub(crate) fn launcher_failure(exit_code: i32, stderr: &str, nonce: &str) -> Option<String> {
    if exit_code != FAILURE_EXIT {
        return None;
    }
    let mark = failure_mark(nonce);
    let unread = failure_mark("");
    stderr.lines().find_map(|line| {
        if let Some(reason) = line.strip_prefix(&mark) {
            Some(reason.trim().to_string())
        } else {
            // A launcher that could not read its plan has no nonce to show
            // (another version of lulu on disk). Its own words could be a
            // command's, so lulu says it in its own: nothing ran either way.
            line.starts_with(&unread).then(|| UNREAD_PLAN.to_string())
        }
    })
}

/// Why a command did not run when its launcher could not read the plan.
pub(crate) const UNREAD_PLAN: &str =
    "the launcher could not read its plan: the lulu on disk is another version than the one \
     running; restart lulu";

/// Why the sandbox cannot be applied to commands now, or `None` when it can.
/// Only on a platform that has a sandbox: Windows runs commands without one
/// and says so in `/status` ([`Support::Unavailable`]).
pub(crate) fn blocked() -> Option<String> {
    match support() {
        Support::Unavailable { reason } => Some(reason),
        Support::Available { .. } => platform::launcher().is_none().then(|| {
            "this program has no sandbox launcher: it must call \
             `capability_io::sandbox::enter()` first in `main`"
                .to_string()
        }),
    }
}

/// Whether this platform runs commands in a sandbox at all. Windows does not
/// (nono has no backend there), so the sandbox's settings change nothing.
pub(crate) const PLATFORM_HAS_SANDBOX: bool = cfg!(unix);

/// Point `cmd` at the launcher with `plan`. The caller checked [`blocked`].
pub(crate) fn launch(cmd: &mut tokio::process::Command, plan: &Plan) -> Result<(), String> {
    platform::launch(cmd, plan)
}

/// The program a sandboxed run starts: the launcher.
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
