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
pub use launch_error::LaunchError;
pub(crate) use plan::{Plan, PlanInput, PLAN_VERSION};

use granted_paths::canonical;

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
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), LaunchError> {
    let mut dirs = Vec::new();
    let mut files: Vec<PathBuf> = readable.to_vec();
    let mut stack = vec![root.to_path_buf()];
    // A link back to a folder already walked (`~/me -> ~`) is walked once.
    let mut walked: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        if !walked.insert(canonical(&dir)) {
            continue;
        }
        let entries = std::fs::read_dir(&dir).map_err(|error| LaunchError::Unlistable {
            dir: dir.clone(),
            error,
        })?;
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
                return Err(LaunchError::TooManyReads);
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
pub(crate) fn launch(
    process: &mut tokio::process::Command,
    plan: &Plan,
) -> Result<(), LaunchError> {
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
    ) -> Result<Option<Self>, LaunchError> {
        if !settings.enabled || !PLATFORM_HAS_SANDBOX {
            return Ok(None);
        }
        if let Some(refusal) = blocked() {
            return Err(LaunchError::Refused { refusal });
        }
        let launcher = platform::launcher().ok_or(LaunchError::NoLauncher)?;
        let input = PlanInput::current(&[], settings);
        let plan = Plan::for_program(program.to_string(), args.to_vec(), &input, access);
        if let Some(refusal) = plan.refusal(input.home.as_deref(), &launcher) {
            return Err(LaunchError::Refused { refusal });
        }
        let json = serde_json::to_string(&plan)?;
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
            std::fs::create_dir_all(cache).map_err(|error| LaunchError::Cache {
                cache: cache.clone(),
                error,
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

mod granted_paths;
mod launch_error;
mod plan;

#[cfg(all(unix, not(lulu_no_sandbox)))]
mod platform;

#[cfg(any(not(unix), lulu_no_sandbox))]
mod platform {
    //! Windows: no backend. The signatures match the Unix ones so every
    //! caller compiles on both (`just check-windows`).
    use std::path::PathBuf;

    use super::{LaunchError, Plan, Support};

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

    pub(super) fn launch(
        _cmd: &mut tokio::process::Command,
        _plan: &Plan,
    ) -> Result<(), LaunchError> {
        Err(LaunchError::NoBackend)
    }
}

// The plan is what the macOS and Linux launchers apply; Windows has none.
// Two attributes, not `all(test, unix)`: clippy finds a test module by a
// `cfg(test)` of its own, and lets its tests unwrap.
#[cfg(test)]
#[cfg(unix)]
mod tests;
