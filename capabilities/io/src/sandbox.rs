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

use capabilities_core::sandbox::HIDDEN_IN_HOME;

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

pub(crate) use capabilities_core::sandbox::SETTINGS;
pub use capabilities_core::sandbox::{
    parse_writable, Refusal, Settings, Support, CAPABILITY, FOREGROUND_SECS, NETWORK,
    PLATFORM_HAS_SANDBOX, PROCESSES, SANDBOX, SECRETS, WRITABLE,
};

/// Whether the kernel keeps a command's signals in its sandbox when
/// `sandbox_processes` is off: Seatbelt does; Landlock from ABI 6 (kernel
/// 6.12) does, and an older one cannot.
#[must_use]
pub fn signals_scoped() -> bool {
    platform::signals_scoped()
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
    // After the launcher branch, which never returns: the SDK's frontends ask
    // this check why commands could not run, for their words and notices.
    capabilities_core::sandbox::record_blocked_check(refusal_now);
}

/// The plan format's version. The launcher refuses a plan of another version
/// or with a field it does not know: a lulu replaced on disk while a frontend
/// runs (`cargo install`) must not drop a restriction it cannot read.
pub(crate) const PLAN_VERSION: u32 = 3;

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
    /// Paths not there yet the command may create and write, one each: an
    /// approved new file (Seatbelt only; Landlock grants its folder).
    pub(crate) write_new: Vec<PathBuf>,
    /// Paths under a writable folder that stay read-only, there or not: each
    /// source's `.lulu`, the Lulu home, and a repository's `.git/config` and
    /// `.git/hooks`, which lulu's own git and the user's later commit would run
    /// outside the sandbox. Seatbelt denies writes there; Landlock has no deny
    /// inside a grant, so on Linux the guards are what protect them.
    pub(crate) read_only: Vec<PathBuf>,
    /// Folders under which no `.lulu` folder may be written, at any depth: a
    /// project config in a subfolder is found by a lulu started there.
    pub(crate) no_lulu_below: Vec<PathBuf>,
    /// Files the command may read, beside `read_dirs` (Linux, where hidden
    /// credentials are what the reads leave out).
    pub(crate) read_files: Vec<PathBuf>,
    /// Paths the command may not read at all: credentials (`sandbox_secrets`).
    /// Seatbelt denies them inside the read of `/`; on Linux the reads are
    /// the disk without them.
    pub(crate) hidden: Vec<PathBuf>,
    /// Files inside a hidden folder a command still reads, so `git` over SSH
    /// works: `~/.ssh/known_hosts` and `~/.ssh/config` (macOS: allowed after
    /// the deny; Linux: granted one by one).
    pub(crate) readable: Vec<PathBuf>,
    /// Folders a plugin's program reads although a hidden folder holds them:
    /// the plugin's own folder under the Lulu home. Granted after the denies
    /// (Seatbelt: the last matching rule wins; Landlock: a grant of its own).
    pub(crate) reopen_read: Vec<PathBuf>,
    /// Folders a plugin's program reads and writes although a hidden folder
    /// holds them: its data folder, `PLUGIN_DATA`.
    pub(crate) reopen_write: Vec<PathBuf>,
    /// Why the plan cannot be applied as built, which refuses the command:
    /// the reads cannot be listed (a Linux home with more entries than a
    /// ruleset holds), or a plugin's folder to open again is a link.
    pub(crate) unlistable: Option<String>,
    pub(crate) network: bool,
    pub(crate) processes: bool,
    /// The Lulu home, for the parent's own checks; not the launcher's.
    #[serde(skip)]
    pub(crate) lulu_home: Option<PathBuf>,
}

/// What a plan is built from: the session's sources and the settings.
pub(crate) struct PlanInput<'a> {
    pub(crate) sources: &'a [PathBuf],
    pub(crate) settings: &'a Settings,
    pub(crate) home: Option<PathBuf>,
    /// The account's own home (the user database), beside `$HOME`.
    pub(crate) account_home: Option<PathBuf>,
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
            account_home: platform::account_home(),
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
    // Relative to the folder that holds it when the worktree was added with
    // relative paths (`extensions.relativeWorktrees`); absolute otherwise.
    let back = gitdir.join(back.trim()).canonicalize().ok()?;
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
        // Not an entry that holds the home folder or lulu's: those are the
        // settings' `sandbox skips`, shown in `/status`.
        for extra in settings.usable_writable() {
            push_dir(&mut write_dirs, extra);
        }
        let write_files = SYSTEM_WRITE_FILES
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.exists())
            .collect();
        let lulu_home = input
            .lulu_home
            .as_ref()
            .map(|lulu_home| canonical(lulu_home));
        if let Some(lulu_home) = &lulu_home {
            read_only.push(lulu_home.clone());
        }
        let (hidden, readable) = if settings.secrets {
            hidden_paths(input)
        } else {
            (Vec::new(), Vec::new())
        };
        // Landlock grants and never denies, so on Linux the reads are the
        // disk with the hidden paths left out; Seatbelt reads `/` and denies.
        let (read_dirs, read_files, unlistable) = if cfg!(target_os = "linux") && !hidden.is_empty()
        {
            match reads_without(std::path::Path::new("/"), &hidden, &readable) {
                Ok((dirs, files)) => (dirs, files, None),
                Err(reason) => (Vec::new(), Vec::new(), Some(reason)),
            }
        } else {
            (vec![PathBuf::from("/")], Vec::new(), None)
        };
        Self {
            version: PLAN_VERSION,
            nonce: nonce(),
            program,
            args,
            read_dirs,
            read_files,
            write_dirs,
            write_new: Vec::new(),
            write_files,
            read_only,
            no_lulu_below: sources,
            hidden,
            readable,
            reopen_read: Vec::new(),
            reopen_write: Vec::new(),
            unlistable,
            network: settings.network,
            processes: settings.processes,
            lulu_home,
        }
    }

    /// The plan for a plugin's program, `program args…` (a hook, an MCP stdio
    /// server): it reads the disk but the credentials (`sandbox_secrets`) and
    /// the Lulu home, which holds every plugin's data and lulu's sessions, so
    /// it is hidden whatever the setting says; it writes the temp folders and
    /// the build caches (`npx` and `uvx` start servers from them). On top,
    /// `access` names the plugin's own folder to read and its data folder to
    /// write, and whether it may use the network. It writes no workspace and
    /// signals only its own processes. `sandbox_network`, `sandbox_processes`
    /// and `sandbox_writable` are the model's commands' settings, not its.
    pub(crate) fn for_program(
        program: String,
        args: Vec<String>,
        input: &PlanInput<'_>,
        access: &ProgramAccess,
    ) -> Self {
        let mut write_dirs: Vec<PathBuf> = Vec::new();
        let push_dir = |dirs: &mut Vec<PathBuf>, path: PathBuf| {
            if path.is_dir() && !dirs.contains(&path) {
                dirs.push(path);
            }
        };
        // Not the build caches a command writes: a server that could write
        // `~/.npm` could change what `npx` later starts outside the sandbox
        // (a server declared `outside_sandbox`, the user's own). Its caches
        // go in its data folder instead ([`ProgramAccess::cache`]).
        push_dir(&mut write_dirs, input.temp.clone());
        for dir in SYSTEM_WRITE_DIRS {
            push_dir(&mut write_dirs, PathBuf::from(dir));
        }
        let write_files = SYSTEM_WRITE_FILES
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.exists())
            .collect();
        let lulu_home = input
            .lulu_home
            .as_ref()
            .map(|lulu_home| canonical(lulu_home));
        let (mut hidden, readable) = if input.settings.secrets {
            hidden_paths(input)
        } else {
            (Vec::new(), Vec::new())
        };
        // The Lulu home in use, and `~/.lulu` when `--home` named another:
        // both hold sessions and plugin data.
        let lulu_homes = [
            input.lulu_home.clone(),
            input.home.as_ref().map(|home| home.join(".lulu")),
        ];
        for lulu_home in lulu_homes.iter().flatten() {
            for spelling in [lulu_home.clone(), canonical(lulu_home)] {
                if spelling.is_absolute() && !hidden.contains(&spelling) {
                    hidden.push(spelling);
                }
            }
        }
        let (read_dirs, read_files, unlistable) = if cfg!(target_os = "linux") {
            match reads_without(std::path::Path::new("/"), &hidden, &readable) {
                Ok((dirs, files)) => (dirs, files, None),
                Err(reason) => (Vec::new(), Vec::new(), Some(reason)),
            }
        } else {
            (vec![PathBuf::from("/")], Vec::new(), None)
        };
        // A folder to open again is one that is there, below the Lulu home or
        // beside every hidden path: never the disk's root, a folder that holds
        // the home, the Lulu home or a credential, nor one inside a credential.
        let homes: Vec<PathBuf> = [input.home.as_ref(), input.account_home.as_ref()]
            .into_iter()
            .flatten()
            .map(|home| canonical(home))
            .collect();
        let credentials: Vec<&PathBuf> = hidden
            .iter()
            .filter(|path| {
                lulu_home
                    .as_ref()
                    .is_none_or(|lulu_home| *path != lulu_home && !lulu_home.starts_with(path))
                    && input.lulu_home.as_ref().is_none_or(|named| *path != named)
            })
            .collect();
        // A program may write its data folder, so it could put a link in the
        // folder's place: the next plan would open where the link points.
        // A folder that is a link, or that resolves anywhere but where its
        // parent does, refuses the plan.
        let mut moved: Option<String> = None;
        let mut existing = |paths: &[PathBuf]| -> Vec<PathBuf> {
            let mut out: Vec<PathBuf> = Vec::new();
            for given in paths.iter().filter(|path| path.is_absolute()) {
                let Ok(meta) = std::fs::symlink_metadata(given) else {
                    continue;
                };
                let in_place = given
                    .parent()
                    .zip(given.file_name())
                    .is_some_and(|(parent, name)| canonical(parent).join(name) == canonical(given));
                if meta.file_type().is_symlink() || !meta.is_dir() || !in_place {
                    moved.get_or_insert_with(|| {
                        format!(
                            "{} is not a folder of its own (a link, or a file), so the sandbox \
                             will not open it; remove it and lulu makes it again",
                            given.display()
                        )
                    });
                    continue;
                }
                let path = canonical(given);
                let too_wide = path.parent().is_none()
                    || homes.iter().any(|home| home.starts_with(&path))
                    || lulu_home
                        .as_ref()
                        .is_some_and(|lulu_home| lulu_home.starts_with(&path));
                let credential = credentials
                    .iter()
                    .any(|hidden| hidden.starts_with(&path) || path.starts_with(hidden));
                if !too_wide && !credential && !out.contains(&path) {
                    out.push(path);
                }
            }
            out
        };
        let (reopen_read, reopen_write) = (existing(&access.reads), existing(&access.writes));
        let unlistable = unlistable.or(moved);
        Self {
            version: PLAN_VERSION,
            nonce: nonce(),
            program,
            args,
            read_dirs,
            read_files,
            write_dirs,
            write_new: Vec::new(),
            write_files,
            read_only: Vec::new(),
            no_lulu_below: Vec::new(),
            hidden,
            readable,
            reopen_read,
            reopen_write,
            unlistable,
            network: access.network,
            processes: false,
            lulu_home,
        }
    }

    /// Why this plan cannot sandbox anything, or `None`:
    /// - a source is the disk's root or holds the home folder, so writing it
    ///   is writing everything a sandbox is for (shell start-up files, launch
    ///   agents, `~/.cargo/bin`);
    /// - the launcher is a file the command may write, so a command could
    ///   replace the program that sandboxes the next one (lulu working on
    ///   lulu from its own `target`).
    ///
    /// The model reads the brief and the whole reason; the fix is the
    /// person's (see [`Refusal`]).
    pub(crate) fn refusal(
        &self,
        home: Option<&std::path::Path>,
        launcher: &std::path::Path,
    ) -> Option<Refusal> {
        let home = home.map(canonical);
        for source in &self.no_lulu_below {
            let holds_home = home.as_ref().is_some_and(|home| home.starts_with(source));
            if source.parent().is_none() || holds_home {
                return Some(Refusal {
                    brief: "the workspace holds the home folder; the user must open a project \
                            folder"
                        .to_string(),
                    why: format!(
                        "the workspace {} holds your home folder, and a sandbox that may write \
                         it protects nothing",
                        source.display()
                    ),
                    fix: Some("Open a project folder.".to_string()),
                });
            }
        }
        // Landlock cannot deny inside a grant, so on Linux a read-only path
        // under a writable folder is writable all the same: lulu's own config
        // there would let a command turn the sandbox off for the next one.
        let denies_inside = cfg!(target_os = "macos");
        if !denies_inside {
            if let Some(lulu_home) = &self.lulu_home {
                if self.write_dirs.iter().any(|dir| lulu_home.starts_with(dir)) {
                    return Some(Refusal {
                        brief: "lulu's own folder is inside one its commands may write".to_string(),
                        why: format!(
                            "lulu's own folder {} is inside one its commands may write, which \
                             Landlock cannot keep read-only",
                            lulu_home.display()
                        ),
                        fix: Some("Move it out of the workspace (`--home`).".to_string()),
                    });
                }
            }
        }
        if let Some(reason) = &self.unlistable {
            return Some(Refusal::said(reason.clone()));
        }
        if !denies_inside {
            // Landlock's write includes read: a writable folder that holds a
            // credential would show it.
            let exposed = self
                .hidden
                .iter()
                .map(|hidden| canonical(hidden))
                .find(|hidden| {
                    self.write_dirs
                        .iter()
                        .any(|dir| hidden.starts_with(dir) || dir.starts_with(hidden))
                });
            if let Some(hidden) = exposed {
                return Some(Refusal {
                    brief: "a credential is inside a folder its commands may write".to_string(),
                    why: format!(
                        "{} would be readable through a folder the commands may write, which \
                         Landlock cannot hide",
                        hidden.display()
                    ),
                    fix: Some(
                        "Leave it out of the workspace and Also writable, or turn Hide \
                         credentials off."
                            .to_string(),
                    ),
                });
            }
        }
        let launcher = canonical(launcher);
        let writes_launcher = self.write_files.contains(&launcher)
            || self.write_new.contains(&launcher)
            || self
                .write_dirs
                .iter()
                .chain(&self.reopen_write)
                .any(|dir| launcher.starts_with(dir));
        if writes_launcher
            && !(denies_inside && self.read_only.iter().any(|dir| launcher.starts_with(dir)))
        {
            return Some(Refusal {
                brief: "lulu runs from a folder its commands may write; the user must run an \
                        installed lulu"
                    .to_string(),
                why: format!(
                    "this program runs from {}, which its commands may write, so a command could \
                     replace the program that sandboxes the next one",
                    launcher.display()
                ),
                fix: Some(
                    "Run an installed lulu (`cargo install --path clients/cli`), or one built \
                     outside the workspace."
                        .to_string(),
                ),
            });
        }
        None
    }

    /// Let this run also write what the user approved (`granted`, from the
    /// permission gate: `capabilities_core::sandbox::take_grants`): a path
    /// that is there, or the folder of one that is not yet. Never the disk's
    /// root, the home folder or a folder that holds it, and never a path this
    /// plan keeps read-only or hidden. Returns a note for each path left out,
    /// which the run shows, so the user knows why an approved write failed.
    pub(crate) fn grant(
        &mut self,
        granted: &[PathBuf],
        homes: &[PathBuf],
        launcher: Option<&std::path::Path>,
    ) -> Vec<String> {
        let homes: Vec<PathBuf> = homes.iter().map(|home| canonical(home)).collect();
        let launcher = launcher.map(canonical);
        let mut notes = Vec::new();
        for asked in granted {
            if !asked.is_absolute() {
                notes.push(format!("{}: not an absolute path", asked.display()));
                continue;
            }
            // A link a command could have made (this run or an earlier
            // approved one) would turn the path the user approved into another.
            if let Some(link) = planted_link(asked) {
                notes.push(format!(
                    "{} goes through a link a command could have made ({}), so the sandbox \
                     did not widen for it",
                    asked.display(),
                    link.display()
                ));
                continue;
            }
            let path = canonical(asked);
            let (place, exact) = if path.exists() {
                (Some(path.clone()), true)
            } else {
                (
                    path.parent()
                        .filter(|parent| parent.is_dir())
                        .map(canonical),
                    false,
                )
            };
            let Some(place) = place else {
                notes.push(format!("{}: its folder is not there", path.display()));
                continue;
            };
            // On macOS a new file is granted alone, so it is the file that must
            // be clear of what is kept, not the folder it goes in.
            let granted_alone = !exact && cfg!(target_os = "macos");
            let what = if granted_alone {
                place.join(path.file_name().unwrap_or_default())
            } else {
                place.clone()
            };
            let too_wide =
                what.parent().is_none() || homes.iter().any(|home| home.starts_with(&what));
            let protected = self
                .read_only
                .iter()
                .chain(&self.hidden)
                .any(|kept| what.starts_with(kept) || kept.starts_with(&what))
                || launcher
                    .as_ref()
                    .is_some_and(|launcher| launcher.starts_with(&what));
            if too_wide || protected {
                notes.push(format!(
                    "the sandbox kept {} read-only, approval or not",
                    what.display()
                ));
                continue;
            }
            if exact && place.is_dir() {
                if !self.write_dirs.contains(&place) {
                    self.write_dirs.push(place);
                }
            } else if exact {
                if !self.write_files.contains(&place) {
                    self.write_files.push(place);
                }
            } else if granted_alone {
                // Seatbelt names a path that is not there yet: that file alone.
                if !self.write_new.contains(&what) {
                    self.write_new.push(what);
                }
            } else if !self.write_dirs.contains(&place) {
                // Landlock grants only what is there: the folder it goes in.
                self.write_dirs.push(place);
            }
        }
        notes
    }

    /// Whether `path` is one this plan lets the command write.
    #[cfg(all(test, unix))]
    pub(crate) fn writes(&self, path: &std::path::Path) -> bool {
        let lulu_below = self.no_lulu_below.iter().any(|source| {
            path.strip_prefix(source)
                .is_ok_and(|rest| rest.components().any(|part| part.as_os_str() == ".lulu"))
        });
        let reopened = self.reopen_write.iter().any(|dir| path.starts_with(dir));
        reopened
            || (self.write_dirs.iter().any(|dir| path.starts_with(dir))
                && !self.read_only.iter().any(|dir| path.starts_with(dir))
                && !self.hidden.iter().any(|dir| path.starts_with(dir))
                && !lulu_below)
    }

    /// Whether `path` is one this plan lets the command read.
    #[cfg(all(test, unix))]
    pub(crate) fn reads(&self, path: &std::path::Path) -> bool {
        let reopened = self
            .reopen_read
            .iter()
            .chain(&self.reopen_write)
            .any(|dir| path.starts_with(dir));
        reopened
            || (self
                .read_dirs
                .iter()
                .chain(&self.write_dirs)
                .any(|dir| path.starts_with(dir))
                && !self.hidden.iter().any(|dir| path.starts_with(dir)))
    }
}

/// The first link on the way to `path` (the path itself included) that is
/// not the system's: any link not owned by root, which a command could have
/// made in this run or in an earlier approved one. The system's own links
/// (`/tmp`, `/var`, `/etc` on macOS) are root's. A user's own dotfile links
/// are refused too, which fails safe: the approval runs without the grant.
fn planted_link(path: &std::path::Path) -> Option<PathBuf> {
    let mut walked = PathBuf::new();
    for part in path.components() {
        walked.push(part);
        let Ok(meta) = std::fs::symlink_metadata(&walked) else {
            continue;
        };
        if meta.file_type().is_symlink() && !owned_by_root(&meta) {
            return Some(walked);
        }
    }
    None
}

#[cfg(unix)]
fn owned_by_root(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    meta.uid() == 0
}

#[cfg(not(unix))]
fn owned_by_root(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Files inside a hidden folder a command still reads: what `ssh` checks a
/// server against and how it reaches it, so `git push` over SSH works (the
/// key itself is the agent's, through `SSH_AUTH_SOCK`).
pub(crate) const READABLE_IN_HOME: &[&str] =
    &[".ssh/known_hosts", ".ssh/known_hosts2", ".ssh/config"];

/// The most read rules a Linux plan lists before it refuses: the reads of a
/// disk without its hidden paths are one per entry beside them.
const MAX_READ_RULES: usize = 1_000;

/// The hidden paths and the readable files inside them, for `input`'s home,
/// and the Lulu home, which holds lulu's own keys and sessions.
fn hidden_paths(input: &PlanInput<'_>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut hidden: Vec<PathBuf> = Vec::new();
    let mut readable = Vec::new();
    let push = |hidden: &mut Vec<PathBuf>, path: PathBuf| {
        // Both spellings: as named, and where a link sends it (Landlock
        // compares where it lands; `~/.ssh -> /data/keys` must hide the keys).
        for spelling in [path.clone(), canonical(&path)] {
            if spelling.is_absolute() && !hidden.contains(&spelling) {
                hidden.push(spelling);
            }
        }
    };
    // `$HOME` and the account's own home, which differ under a tool that sets
    // `HOME` elsewhere: the real keys are the account's.
    let homes = [input.home.clone(), input.account_home.clone()];
    for home in homes
        .into_iter()
        .flatten()
        .filter(|home| home.is_absolute())
    {
        let home = canonical(&home);
        for path in HIDDEN_IN_HOME {
            push(&mut hidden, home.join(path));
        }
        for path in READABLE_IN_HOME {
            let path = home.join(path);
            // A plain file only: a link named `known_hosts` could point at a key.
            let plain =
                std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file());
            if plain && !readable.contains(&path) {
                readable.push(path);
            }
        }
    }
    if let Some(lulu_home) = &input.lulu_home {
        push(&mut hidden, lulu_home.clone());
    }
    (hidden, readable)
}

/// What a command may read of `root` with `hidden` left out: every folder
/// and file under it that holds no hidden path, as few as cover it, plus the
/// `readable` files. A folder that holds one is split into its entries, down
/// to the hidden path, which is skipped. A folder created later beside a
/// hidden path is not readable; the spec says so.
///
/// # Errors
/// When the list would pass [`MAX_READ_RULES`].
pub(crate) fn reads_without(
    root: &std::path::Path,
    hidden: &[PathBuf],
    readable: &[PathBuf],
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let mut dirs = Vec::new();
    let mut files: Vec<PathBuf> = readable.to_vec();
    let mut stack = vec![root.to_path_buf()];
    // A link back to a folder already walked (`~/me -> ~`) is walked once.
    let mut walked: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        if !walked.insert(canonical(&dir)) {
            continue;
        }
        let entries = std::fs::read_dir(&dir)
            .map_err(|error| format!("the sandbox could not list {} ({error})", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            // Where the entry lands, a link followed: `/bin -> usr/bin`.
            let landed = path.canonicalize().unwrap_or_else(|_| path.clone());
            if hidden.contains(&path) || hidden.contains(&landed) {
                continue;
            }
            let holds_hidden = hidden
                .iter()
                .any(|hidden| hidden.starts_with(&path) || hidden.starts_with(&landed));
            let inside_hidden = hidden.iter().any(|hidden| landed.starts_with(hidden));
            if inside_hidden {
                continue;
            }
            let file_type = entry.file_type().ok();
            let is_link = file_type.is_some_and(|kind| kind.is_symlink());
            let is_dir = if is_link {
                landed.is_dir()
            } else {
                file_type.is_some_and(|kind| kind.is_dir())
            };
            if holds_hidden && is_dir {
                // Walk where it lands, so its entries are named as they are.
                stack.push(landed);
            } else if is_dir {
                dirs.push(path);
            } else if landed.is_file() {
                files.push(path);
            }
            if dirs.len() + files.len() > MAX_READ_RULES {
                return Err(format!(
                    "the folders beside your credentials hold more than {MAX_READ_RULES} \
                     entries, more than a sandbox lists; turn Hide credentials off, or move \
                     them into a folder"
                ));
            }
        }
    }
    Ok((dirs, files))
}

/// Credential variables a sandboxed command does not see when
/// `sandbox_secrets` is on, beside the scrub every command gets
/// (`config::SECRET_ENV_VARS` and the providers' `api_key_env`): the names
/// nono's own scrub lists, and every `*_API_KEY`.
pub(crate) const SECRET_ENV_NAMES: &[&str] = &[
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AZURE_CLIENT_SECRET",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GITLAB_TOKEN",
    "HUGGINGFACE_API_TOKEN",
    "HF_TOKEN",
    "NPM_TOKEN",
    "CARGO_REGISTRY_TOKEN",
    "VAULT_TOKEN",
    "OP_SERVICE_ACCOUNT_TOKEN",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// Whether a sandboxed command with `sandbox_secrets` on is kept from the
/// variable `name`: a known one, any `*_API_KEY` or `*_API_TOKEN`, and
/// Terraform's `TF_TOKEN_*`. A build that needs one (`GOOGLE_MAPS_API_KEY`)
/// runs with credential hiding off.
#[must_use]
pub fn is_secret_variable(name: &str) -> bool {
    SECRET_ENV_NAMES.contains(&name)
        || name.ends_with("_API_KEY")
        || name.ends_with("_API_TOKEN")
        || name.starts_with("TF_TOKEN_")
}

/// What a command's failure says when the sandbox refused a permission
/// (`Operation not permitted`, `Permission denied`, a read-only file system,
/// a connection the network setting blocks), in its last lines.
#[must_use]
pub(crate) fn refused_by_sandbox(output: &str, network: bool) -> bool {
    const REFUSALS: &[&str] = &[
        "operation not permitted",
        "permission denied",
        "read-only file system",
        "eperm",
        "eacces",
    ];
    // With the network off, a name that does not resolve is the sandbox too.
    const OFFLINE: &[&str] = &[
        "could not resolve host",
        "nodename nor servname",
        "temporary failure in name resolution",
        "network is unreachable",
    ];
    output.lines().rev().take(20).any(|line| {
        let line = line.to_lowercase();
        // `ssh`'s own refusal of a key is the server's, not the sandbox's.
        let server = line.contains("(publickey");
        (!server && REFUSALS.iter().any(|refusal| line.contains(refusal)))
            || (!network && OFFLINE.iter().any(|offline| line.contains(offline)))
    })
}

/// What the sandbox lets a command do, for the model to read beside a
/// refusal: one sentence, the same every time.
#[must_use]
pub(crate) fn allowed_words(settings: &Settings) -> String {
    let network = if settings.network {
        "may use the network"
    } else {
        "may not use the network"
    };
    let credentials = if settings.secrets {
        "read everything but credentials"
    } else {
        "read everything"
    };
    format!(
        "this command ran in the OS sandbox: it may write the workspace, the temp folders and the \
         build caches, {credentials}, and {network}; it may not write anywhere else. Do not retry \
         it as it is: ask the user to approve a write elsewhere, naming the path."
    )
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
    stderr
        .lines()
        .find_map(|line| line.strip_prefix(&mark))
        .map(|reason| reason.trim().to_string())
}

/// Why a command did not run when its launcher could not read the plan.
#[cfg_attr(
    any(not(unix), lulu_no_sandbox),
    expect(
        dead_code,
        reason = "only the launcher, which this platform has not, reads it"
    )
)]
pub(crate) const UNREAD_PLAN: &str =
    "the launcher could not read its plan: the lulu on disk is another version than the one \
     running; restart lulu";

/// Why the sandbox cannot be applied to commands now, or `None` when it can.
/// Only on a platform that has a sandbox: Windows runs commands without one
/// and says so in `/status` ([`Support::Unavailable`]).
pub(crate) fn blocked() -> Option<Refusal> {
    match support() {
        Support::Unavailable { reason } => Some(Refusal::said(reason)),
        Support::Available { .. } => platform::launcher().is_none().then(|| Refusal {
            brief: "this program has no sandbox launcher".to_string(),
            why: "this program has no sandbox launcher: it must call \
                  `capability_io::sandbox::enter()` first in `main`"
                .to_string(),
            fix: None,
        }),
    }
}

/// The refusal of the plan a command would get under `input` and `launcher`
/// (`None`: the program has no launcher to name), or `None` when it would run.
/// The plan is built for no program: only the folders matter to the rules.
pub(crate) fn refusal_with(
    input: &PlanInput<'_>,
    launcher: Option<&std::path::Path>,
) -> Option<Refusal> {
    let launcher = launcher?;
    Plan::new(String::new(), Vec::new(), input).refusal(input.home.as_deref(), launcher)
}

/// Why commands could not run in a workspace of `sources` under `settings`,
/// as the next command would find out, or `None` when they can (or when the
/// sandbox is off or the platform has none). What `/status`, the Security
/// page and the session's opening notice show, so the person hears it before
/// the model's first command is refused.
#[must_use]
pub fn refusal_now(sources: &[PathBuf], settings: &Settings) -> Option<Refusal> {
    if !settings.enabled || !PLATFORM_HAS_SANDBOX {
        return None;
    }
    blocked().or_else(|| refusal_with(&PlanInput::current(sources, settings), program().as_deref()))
}

/// Point `process` at the launcher with `plan`. The caller checked [`blocked`].
pub(crate) fn launch(process: &mut tokio::process::Command, plan: &Plan) -> Result<(), String> {
    platform::launch(process, plan)
}

/// The program a sandboxed run starts: the launcher.
pub(crate) fn program() -> Option<PathBuf> {
    platform::launcher()
}

/// What a plugin's program may reach beyond what every one of them may
/// ([`Launch::program`]): the plugin's own folder, which it reads, its data
/// folder, which it writes, and the network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramAccess {
    /// Folders it reads, though a hidden one holds them: the plugin's folder.
    pub reads: Vec<PathBuf>,
    /// Folders it reads and writes, though a hidden one holds them: the
    /// plugin's data folder.
    pub writes: Vec<PathBuf>,
    /// Whether it may use the network at all.
    pub network: bool,
    /// Where its build tools keep their caches (`npx`, `uvx`, `pip`, XDG):
    /// a folder in one of `writes`, made as it starts. A program writes no
    /// cache another program reads, so none can change what `npx` starts
    /// for another plugin, in the sandbox or out of it.
    pub cache: Option<PathBuf>,
}

/// The variables that point a program's build tools at [`ProgramAccess::cache`],
/// each to a folder of its own there.
const CACHE_VARS: &[(&str, &str)] = &[
    ("XDG_CACHE_HOME", "xdg"),
    ("npm_config_cache", "npm"),
    ("UV_CACHE_DIR", "uv"),
    ("UV_PYTHON_INSTALL_DIR", "uv-python"),
    ("PIP_CACHE_DIR", "pip"),
];

/// A program a plugin runs, started in the OS sandbox: the launcher, handed a
/// plan it applies before it becomes the program (`docs/design/sandbox.md`,
/// "Plugins"). The caller starts [`Self::launcher`] with no arguments (the
/// plan names the program and its arguments), sets the working directory,
/// the pipes and the environment as for the program itself, and calls
/// [`Self::arm`] last.
#[derive(Debug, Clone)]
pub struct Launch {
    launcher: PathBuf,
    plan: String,
    nonce: String,
    cache: Option<PathBuf>,
}

impl Launch {
    /// How `program args…` starts under `settings`: `Ok(None)` runs it as it
    /// is (the sandbox is off, or the platform has none, Windows); `Err` says
    /// why it must not run at all, as a refused `bash` command does (no
    /// launcher in this program, a kernel without the sandbox, a launcher
    /// the program could write). Fail-safe: never a bare start in its place.
    ///
    /// The error is the refusal's reason without its fix: an MCP server's
    /// start error is its status in `mcp_list_servers`, which the model reads.
    /// The person reads the fix where the sandbox is shown (`/status`,
    /// Settings › Security, the session's opening notice).
    ///
    /// # Errors
    ///
    /// The sandbox is on and cannot be applied.
    pub fn program(
        program: &str,
        args: &[String],
        access: &ProgramAccess,
        settings: &Settings,
    ) -> Result<Option<Self>, String> {
        if !settings.enabled || !PLATFORM_HAS_SANDBOX {
            return Ok(None);
        }
        if let Some(refusal) = blocked() {
            return Err(refusal.why);
        }
        let launcher = platform::launcher()
            .ok_or_else(|| "this program has no sandbox launcher".to_string())?;
        let input = PlanInput::current(&[], settings);
        let plan = Plan::for_program(program.to_string(), args.to_vec(), &input, access);
        if let Some(refusal) = plan.refusal(input.home.as_deref(), &launcher) {
            return Err(refusal.why);
        }
        let json = serde_json::to_string(&plan).map_err(|error| error.to_string())?;
        // Only in a folder the plan opened to write, and made now (nono
        // grants what is there); one anywhere else gets no cache variables.
        let cache = access.cache.as_ref().filter(|cache| {
            cache.parent().is_some_and(|parent| {
                plan.reopen_write
                    .iter()
                    .any(|dir| canonical(parent).starts_with(dir))
            })
        });
        if let Some(cache) = cache {
            std::fs::create_dir_all(cache).map_err(|error| {
                format!(
                    "the cache folder {} cannot be made ({error})",
                    cache.display()
                )
            })?;
        }
        Ok(Some(Self {
            launcher,
            plan: json,
            nonce: plan.nonce,
            cache: cache.cloned(),
        }))
    }

    /// The program to start: the launcher.
    #[must_use]
    pub fn launcher(&self) -> &std::path::Path {
        &self.launcher
    }

    /// The variables to set in the launcher's environment, last of all (an
    /// `env_clear` after them would drop the plan): the plan, the cache
    /// folders ([`ProgramAccess::cache`]), and whether lulu itself runs in a
    /// sandbox (lulu working on lulu), which the launcher reads to run inside
    /// it.
    #[must_use]
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![(PLAN_VAR.to_string(), self.plan.clone())];
        if let Some(cache) = &self.cache {
            for (name, folder) in CACHE_VARS {
                env.push((
                    (*name).to_string(),
                    cache.join(folder).to_string_lossy().into_owned(),
                ));
            }
        }
        if let Some(inside) = std::env::var_os(INSIDE_VAR) {
            env.push((
                INSIDE_VAR.to_string(),
                inside.to_string_lossy().into_owned(),
            ));
        }
        env
    }

    /// Set [`Self::env`] on `process`.
    pub fn arm(&self, process: &mut tokio::process::Command) {
        for (name, value) in self.env() {
            process.env(name, value);
        }
    }

    /// What a line on stderr starts with when the launcher could not apply
    /// the plan; the reason follows it. The program never sees the nonce.
    #[must_use]
    pub fn failure_mark(&self) -> String {
        failure_mark(&self.nonce)
    }

    /// The reason in `line`, when it is the launcher's refusal of this plan.
    #[must_use]
    pub fn failure<'a>(&self, line: &'a str) -> Option<&'a str> {
        line.strip_prefix(&self.failure_mark()).map(str::trim)
    }
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
mod platform;

#[cfg(any(not(unix), lulu_no_sandbox))]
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

    pub(super) fn signals_scoped() -> bool {
        false
    }

    pub(super) fn account_home() -> Option<PathBuf> {
        None
    }

    pub(super) fn launch(_cmd: &mut tokio::process::Command, _plan: &Plan) -> Result<(), String> {
        Err(Support::WINDOWS.to_string())
    }
}

// The plan is what the macOS and Linux launchers apply; Windows has none.
// Two attributes, not `all(test, unix)`: clippy finds a test module by a
// `cfg(test)` of its own, and lets its tests unwrap.
#[cfg(test)]
#[cfg(unix)]
mod tests;
