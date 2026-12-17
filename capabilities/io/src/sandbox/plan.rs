//! The sandbox's plan: what one sandboxed command may do, built by the io
//! capability and read by the launcher.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::granted_paths::{
    canonical, git_dirs, worktree_configs, GIT_RUNS, HOME_CACHES, SYSTEM_WRITE_DIRS,
    SYSTEM_WRITE_FILES,
};
use super::read_rules::{hidden_paths, planted_link, reads_without};
use super::{platform, ProgramAccess, Refusal, Settings};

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
                Err(reason) => (Vec::new(), Vec::new(), Some(reason.to_string())),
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
                Err(reason) => (Vec::new(), Vec::new(), Some(reason.to_string())),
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
