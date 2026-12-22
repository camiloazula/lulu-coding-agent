//! macOS and Linux: the launcher and nono.

use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;

use nono::{AccessMode, CapabilitySet, ProcessInfoMode, Sandbox, SignalMode};

use super::plan::PLAN_VERSION;
use super::{failure_mark, LaunchError, Plan, Support, FAILURE_EXIT, INSIDE_VAR, PLAN_VAR};

/// This program, once [`enter`] recorded it as the launcher.
static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();

/// The kernel's answer, asked once: it does not change while lulu runs.
static SUPPORT: OnceLock<Support> = OnceLock::new();

pub(super) fn support() -> Support {
    SUPPORT
        .get_or_init(|| {
            let info = Sandbox::support_info();
            if info.is_supported {
                Support::Available {
                    mechanism: if cfg!(target_os = "macos") {
                        "Seatbelt"
                    } else {
                        "Landlock"
                    },
                }
            } else {
                Support::Unavailable {
                    reason: info.details,
                }
            }
        })
        .clone()
}

pub(super) fn signals_scoped() -> bool {
    #[cfg(target_os = "linux")]
    {
        Sandbox::detect_abi().is_ok_and(|detected| detected.has_scoping())
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// The home folder of the account lulu runs as, from the user database, not
/// `$HOME` (which a tool may set elsewhere).
pub(super) fn account_home() -> Option<PathBuf> {
    nix::unistd::User::from_uid(nix::unistd::getuid())
        .ok()
        .flatten()
        .map(|user| user.dir)
}

pub(super) fn launcher() -> Option<PathBuf> {
    LAUNCHER.get().cloned()
}

pub(super) fn enter() {
    if let Some(plan) = std::env::var_os(PLAN_VAR) {
        let code = run_launcher(&plan.to_string_lossy());
        #[expect(
            clippy::exit,
            reason = "launcher mode: the sandbox could not be applied and nothing of the \
                      program may run after it, so the process ends here with its code"
        )]
        std::process::exit(code);
    }
    if let Ok(program) = std::env::current_exe() {
        let _ = LAUNCHER.set(program);
    }
}

pub(super) fn launch(
    process: &mut tokio::process::Command,
    plan: &Plan,
) -> Result<(), LaunchError> {
    let json = serde_json::to_string(plan)?;
    process.env(PLAN_VAR, json);
    Ok(())
}

/// Launcher mode: apply `plan` and become its program. Returns only on a
/// failure, with the exit code; the reason is on stderr after the plan's
/// nonce, which a plan this launcher cannot read (another lulu's) still
/// carries, so the line is never one a command could print.
fn run_launcher(plan: &str) -> i32 {
    let (nonce, reason) = match serde_json::from_str::<Plan>(plan) {
        Err(error) => (
            nonce_of(plan),
            format!("{} ({error})", super::refusal::UNREAD_PLAN),
        ),
        Ok(plan) if plan.version != PLAN_VERSION => (
            plan.nonce.clone(),
            format!(
                "the launcher reads plans of version {PLAN_VERSION}, not {}: lulu was \
                 replaced while it ran; restart it",
                plan.version
            ),
        ),
        Ok(plan) => (plan.nonce.clone(), apply_and_exec(&plan)),
    };
    let _ = writeln!(std::io::stderr(), "{}{reason}", failure_mark(&nonce));
    FAILURE_EXIT
}

/// The nonce of a plan this launcher cannot read as a `Plan`: any JSON
/// object's `nonce`, or none when it is not JSON at all.
fn nonce_of(plan: &str) -> String {
    serde_json::from_str::<serde_json::Value>(plan)
        .ok()
        .and_then(|value| value.get("nonce")?.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Apply `plan`, then `exec` its program. Returns why it could not: on
/// success `exec` replaces this process and nothing returns.
fn apply_and_exec(plan: &Plan) -> String {
    // A session of its own, so the command has no controlling terminal: it
    // cannot open `/dev/tty` and type into lulu's own (TIOCSTI). The new
    // session's group is this pid, so a kill of the group still reaches all
    // it starts. The io capability does not make the child a group leader
    // first, which `setsid` would refuse.
    if let Err(error) = nix::unistd::setsid() {
        return format!("the launcher could not leave the terminal's session ({error})");
    }
    if let Err(error) = confine(plan) {
        if !(nested_refusal(&error, std::env::var_os(INSIDE_VAR).is_some())
            && already_confined(plan))
        {
            return error.to_string();
        }
    }
    let mechanism = match support() {
        Support::Available { mechanism } => mechanism,
        Support::Unavailable { .. } => "none",
    };
    let error = std::process::Command::new(&plan.program)
        .args(&plan.args)
        .env_remove(PLAN_VAR)
        .env(INSIDE_VAR, mechanism)
        .exec();
    format!("{} could not start in the sandbox ({error})", plan.program)
}

/// How many times [`confine`] builds and applies `plan`'s set while a read
/// grant goes away under it.
const CONFINE_TRIES: u32 = 8;

/// Build `plan`'s capability set and apply it. On Linux nono opens each
/// granted path only as it applies the set, after the set was built, and a
/// path gone by then refuses the whole set: the reads list every entry beside
/// a hidden path, and one removed in between (a build's or a test's scratch
/// folder beside the Lulu home) would refuse the command. Nothing is applied
/// before every path is open, so when a read path the set held is gone the
/// set is built again, which leaves it out. A write grant gone is still a
/// refusal: building the set again fails on it.
fn confine(plan: &Plan) -> Result<(), LaunchError> {
    let mut tries = 0;
    loop {
        tries += 1;
        let present = present_reads(plan);
        let capabilities = capability_set(plan)?;
        match quietly(|| apply(&capabilities)) {
            Ok(()) => return Ok(()),
            Err(_) if tries < CONFINE_TRIES && present.iter().any(|path| !path.exists()) => {}
            Err(error) => return Err(error),
        }
    }
}

/// The read paths of `plan` there now: the ones [`capability_set`] grants.
fn present_reads(plan: &Plan) -> Vec<&PathBuf> {
    plan.read_dirs
        .iter()
        .chain(&plan.read_files)
        .filter(|path| path.exists())
        .collect()
}

fn apply(capabilities: &CapabilitySet) -> Result<(), LaunchError> {
    Sandbox::apply_auto(capabilities)
        .map(|_fallback| ())
        .map_err(LaunchError::Nono)
}

/// Run `work` with stderr pointed at `/dev/null`, then put it back. macOS's
/// `sandbox_init` prints its own refusal there (`sandbox initialization
/// failed: …`), which would reach the command's output; the launcher says why
/// in its own words instead. Where stderr cannot be moved, `work` runs as is.
fn quietly<T>(work: impl FnOnce() -> T) -> T {
    let saved = nix::unistd::dup(std::io::stderr());
    let null = std::fs::OpenOptions::new().write(true).open("/dev/null");
    let (Ok(saved), Ok(null)) = (saved, null) else {
        return work();
    };
    if nix::unistd::dup2_stderr(&null).is_err() {
        return work();
    }
    let result = work();
    let _ = nix::unistd::dup2_stderr(&saved);
    result
}

/// Whether a refused sandbox is macOS refusing to nest one in a lulu sandbox
/// this launcher already runs in: `apply`'s own refusal (nono's
/// `SandboxInit`, not a path nono could not read), inside a command a lulu
/// launcher started (`LULU_SANDBOXED`). The OS's words in it are not typed.
pub(super) fn nested_refusal(error: &LaunchError, inside_lulu_sandbox: bool) -> bool {
    let LaunchError::Nono(nono::NonoError::SandboxInit(words)) = error else {
        return false;
    };
    inside_lulu_sandbox && cfg!(target_os = "macos") && words.contains("Operation not permitted")
}

/// Whether this process is in a sandbox already, proven by a write it must
/// not be able to make: a new file in the home folder, which no lulu plan
/// grants (a workspace that holds the home is refused). Were it made, the
/// probe is removed and the command does not run.
fn already_confined(plan: &Plan) -> bool {
    let Some(home) = std::env::home_dir() else {
        return false;
    };
    let probe = home.join(format!(".lulu-sandbox-probe-{}", plan.nonce));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            false
        }
        Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
    }
}

/// The Mach services that start a program outside the sandbox on the user's
/// behalf: Launch Services (`open`, `open -a`) and Apple Events (`osascript`
/// telling Terminal to run a script).
#[cfg(target_os = "macos")]
const LAUNCHING_SERVICES: &[&str] = &[
    "com.apple.coreservices.launchservicesd",
    "com.apple.coreservices.appleevents",
];

/// nono's capability set for `plan`.
pub(super) fn capability_set(plan: &Plan) -> Result<CapabilitySet, LaunchError> {
    let fail = LaunchError::Nono;
    let mut capabilities = CapabilitySet::new();
    // A folder or file gone since the plan was made (or a link to nothing)
    // is not read; nono grants only existing paths. On Linux the reads list
    // every entry beside a hidden path, and one removed meanwhile (a build's
    // scratch folder in the home) would otherwise refuse the command. A path
    // can go between a check and nono's grant, so it is the grant that fails
    // and the path then gone that leave it out.
    for dir in &plan.read_dirs {
        match nono::FsCapability::new_dir(dir, AccessMode::Read) {
            Ok(capability) => capabilities.add_fs(capability),
            Err(_) if !dir.exists() => {}
            Err(error) => return Err(fail(error)),
        }
    }
    for file in &plan.read_files {
        match nono::FsCapability::new_file(file, AccessMode::Read) {
            Ok(capability) => capabilities.add_fs(capability),
            Err(_) if !file.exists() => {}
            Err(error) => return Err(fail(error)),
        }
    }
    for dir in &plan.write_dirs {
        capabilities = capabilities
            .allow_path(dir, AccessMode::ReadWrite)
            .map_err(fail)?;
    }
    for file in &plan.write_files {
        capabilities = capabilities
            .allow_file(file, AccessMode::ReadWrite)
            .map_err(fail)?;
    }
    // A plugin's own folders, under the hidden Lulu home. Landlock grants
    // them as any folder; on macOS the allows after the denies below are what
    // let them through.
    for dir in &plan.reopen_read {
        capabilities = capabilities
            .allow_path(dir, AccessMode::Read)
            .map_err(fail)?;
    }
    for dir in &plan.reopen_write {
        capabilities = capabilities
            .allow_path(dir, AccessMode::ReadWrite)
            .map_err(fail)?;
    }
    capabilities = if plan.network {
        capabilities.set_network_mode(nono::NetworkMode::AllowAll)
    } else {
        capabilities.block_network()
    };
    let (signals, process_info) = if plan.processes {
        (SignalMode::AllowAll, ProcessInfoMode::AllowAll)
    } else {
        (SignalMode::Isolated, ProcessInfoMode::Isolated)
    };
    capabilities = capabilities
        .set_signal_mode(signals)
        .set_process_info_mode(process_info)
        .set_ipc_mode(nono::IpcMode::Full);
    #[cfg(target_os = "macos")]
    {
        // Seatbelt: the last matching rule wins, and nono writes these after
        // its grants, so a deny here takes a path back out of a grant above.
        for path in &plan.read_only {
            capabilities = capabilities
                .platform_rule(seatbelt_deny("file-write*", path)?)
                .map_err(fail)?;
        }
        for source in &plan.no_lulu_below {
            capabilities = capabilities
                .platform_rule(seatbelt_deny_lulu_below(source)?)
                .map_err(fail)?;
        }
        for path in &plan.hidden {
            capabilities = capabilities
                .platform_rule(seatbelt_deny("file-read* file-write*", path)?)
                .map_err(fail)?;
        }
        // An approved new file, that path alone (`Plan::grant` left out any
        // under a protected path).
        for path in &plan.write_new {
            capabilities = capabilities
                .platform_rule(format!(
                    "(allow file-write* (require-all (literal \"{}\") (vnode-type REGULAR-FILE)))",
                    quoted(path)?
                ))
                .map_err(fail)?;
        }
        // After the denies, so these win: the files `ssh` reads to check a
        // server, read-only.
        for path in &plan.readable {
            capabilities = capabilities
                .platform_rule(format!(
                    "(allow file-read* (literal \"{}\"))",
                    quoted(path)?
                ))
                .map_err(fail)?;
        }
        // After the denies, so these win: a plugin's folder (read) and its
        // data folder (read and write). The folders on the way to them stay
        // unlistable; nono's own rules let a program look at each one, so a
        // path resolves (`realpath`, Node's).
        for (dirs, operations) in [
            (&plan.reopen_read, "file-read*"),
            (&plan.reopen_write, "file-read* file-write*"),
        ] {
            for dir in dirs {
                capabilities = capabilities
                    .platform_rule(seatbelt_allow(operations, dir)?)
                    .map_err(fail)?;
            }
        }
        // The data folder itself stays where it is: a program that could
        // remove it could put a link in its place, which the next plan
        // would open. Its entries are written as above.
        for dir in &plan.reopen_write {
            for spelling in spellings(dir) {
                capabilities = capabilities
                    .platform_rule(format!(
                        "(deny file-write* (literal \"{}\"))",
                        quoted(&spelling)?
                    ))
                    .map_err(fail)?;
            }
        }
        for service in LAUNCHING_SERVICES {
            capabilities = capabilities
                .platform_rule(format!("(deny mach-lookup (global-name \"{service}\"))"))
                .map_err(fail)?;
        }
    }
    Ok(capabilities)
}

/// A path as Seatbelt's string syntax quotes it.
#[cfg(target_os = "macos")]
fn quoted(path: &Path) -> Result<String, LaunchError> {
    let text = path.to_str().ok_or_else(|| LaunchError::NotUtf8 {
        path: path.to_path_buf(),
    })?;
    if text.chars().any(char::is_control) {
        return Err(LaunchError::ControlCharacter {
            text: text.to_owned(),
        });
    }
    Ok(text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The spellings of `path` a rule names: as given and as the file system
/// resolves it (`/tmp` is `/private/tmp` on macOS), or, for a path not there
/// yet, its parent resolved.
#[cfg(target_os = "macos")]
fn spellings(path: &Path) -> Vec<PathBuf> {
    let resolved = dunce::canonicalize(&path).ok().or_else(|| {
        let parent = dunce::canonicalize(&path.parent()?).ok()?;
        Some(parent.join(path.file_name()?))
    });
    let mut all = vec![path.to_path_buf()];
    if let Some(resolved) = resolved.filter(|resolved| resolved != path) {
        all.push(resolved);
    }
    all
}

/// `(deny <operations> (subpath "<path>") …)` for each spelling of `path`.
#[cfg(target_os = "macos")]
fn seatbelt_deny(operations: &str, path: &Path) -> Result<String, LaunchError> {
    let filters = spellings(path)
        .iter()
        .map(|spelling| quoted(spelling).map(|text| format!("(subpath \"{text}\")")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("(deny {operations} {})", filters.join(" ")))
}

/// `(allow <operations> (subpath "<path>") …)` for each spelling of `path`.
#[cfg(target_os = "macos")]
fn seatbelt_allow(operations: &str, path: &Path) -> Result<String, LaunchError> {
    let filters = spellings(path)
        .iter()
        .map(|spelling| quoted(spelling).map(|text| format!("(subpath \"{text}\")")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("(allow {operations} {})", filters.join(" ")))
}

/// `(deny file-write* (regex …))` of every `.lulu` at any depth under
/// `source`, and every path below one.
#[cfg(target_os = "macos")]
fn seatbelt_deny_lulu_below(source: &Path) -> Result<String, LaunchError> {
    let filters = spellings(source)
        .iter()
        .map(|spelling| {
            quoted(spelling).map(|text| {
                let escaped: String = text
                    .chars()
                    .flat_map(|ch| {
                        let special = ".^$*+?()[]{}|/".contains(ch);
                        special.then_some('\\').into_iter().chain([ch])
                    })
                    .collect();
                format!("(regex #\"^{escaped}(/.*)?/\\.lulu(/|$)\")")
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("(deny file-write* {})", filters.join(" ")))
}
