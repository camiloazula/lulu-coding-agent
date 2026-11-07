//! macOS and Linux: the launcher and nono.

use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::sync::OnceLock;

use nono::{AccessMode, CapabilitySet, ProcessInfoMode, Sandbox, SignalMode};

use super::{Plan, Support, FAILURE_EXIT, FAILURE_SENTINEL, INSIDE_VAR, PLAN_VAR};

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

pub(super) fn launcher() -> Option<PathBuf> {
    LAUNCHER.get().cloned()
}

pub(super) fn enter() {
    if let Some(plan) = std::env::var_os(PLAN_VAR) {
        let code = run_launcher(&plan.to_string_lossy());
        #[allow(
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

pub(super) fn launch(cmd: &mut tokio::process::Command, plan: &Plan) -> Result<(), String> {
    let json = serde_json::to_string(plan).map_err(|error| error.to_string())?;
    cmd.env(PLAN_VAR, json);
    Ok(())
}

/// Launcher mode: apply `plan` and become its program. Returns only on a
/// failure, with the exit code; the reason is on stderr after the sentinel.
fn run_launcher(plan: &str) -> i32 {
    let reason = match serde_json::from_str::<Plan>(plan) {
        Err(error) => format!("the launcher could not read its plan ({error})"),
        Ok(plan) => apply_and_exec(&plan),
    };
    let _ = writeln!(std::io::stderr(), "{FAILURE_SENTINEL}{reason}");
    FAILURE_EXIT
}

/// Apply `plan`, then `exec` its program. Returns why it could not: on
/// success `exec` replaces this process and nothing returns.
fn apply_and_exec(plan: &Plan) -> String {
    let applied = capability_set(plan).and_then(|caps| quietly(|| apply(&caps)));
    if let Err(error) = applied {
        if !nested_refusal(&error, std::env::var_os(INSIDE_VAR).is_some()) {
            return error;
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
    format!("the sandboxed shell could not start ({error})")
}

fn apply(caps: &CapabilitySet) -> Result<(), String> {
    Sandbox::apply_auto(caps)
        .map(|_fallback| ())
        .map_err(|error| error.to_string())
}

/// Run `f` with stderr pointed at `/dev/null`, then put it back. macOS's
/// `sandbox_init` prints its own refusal there (`sandbox initialization
/// failed: …`), which would reach the command's output; the launcher says why
/// in its own words instead. Where stderr cannot be moved, `f` runs as is.
fn quietly<T>(f: impl FnOnce() -> T) -> T {
    let saved = nix::unistd::dup(std::io::stderr());
    let null = std::fs::OpenOptions::new().write(true).open("/dev/null");
    let (Ok(saved), Ok(null)) = (saved, null) else {
        return f();
    };
    if nix::unistd::dup2_stderr(&null).is_err() {
        return f();
    }
    let result = f();
    let _ = nix::unistd::dup2_stderr(&saved);
    result
}

/// Whether a refused sandbox is macOS refusing to nest one in a lulu sandbox
/// this launcher already runs in: the command then runs under that one, which
/// the outer lulu applied and nothing inside can lift. Any other refusal, or a
/// refusal outside a lulu sandbox, stays a refusal (the command does not run).
pub(super) fn nested_refusal(error: &str, inside_lulu_sandbox: bool) -> bool {
    inside_lulu_sandbox && cfg!(target_os = "macos") && error.contains("Operation not permitted")
}

/// nono's capability set for `plan`.
pub(super) fn capability_set(plan: &Plan) -> Result<CapabilitySet, String> {
    let fail = |error: nono::NonoError| error.to_string();
    let mut caps = CapabilitySet::new();
    for dir in &plan.read_dirs {
        caps = caps.allow_path(dir, AccessMode::Read).map_err(fail)?;
    }
    for dir in &plan.write_dirs {
        caps = caps.allow_path(dir, AccessMode::ReadWrite).map_err(fail)?;
    }
    for file in &plan.write_files {
        caps = caps.allow_file(file, AccessMode::ReadWrite).map_err(fail)?;
    }
    caps = if plan.network {
        caps.set_network_mode(nono::NetworkMode::AllowAll)
    } else {
        caps.block_network()
    };
    let (signals, process_info) = if plan.processes {
        (SignalMode::AllowAll, ProcessInfoMode::AllowAll)
    } else {
        (SignalMode::Isolated, ProcessInfoMode::Isolated)
    };
    caps = caps
        .set_signal_mode(signals)
        .set_process_info_mode(process_info)
        .set_ipc_mode(nono::IpcMode::Full);
    #[cfg(target_os = "macos")]
    {
        // Seatbelt: the last matching rule wins, and nono writes these after
        // its grants, so a deny here takes a path back out of a grant above.
        for dir in &plan.read_only {
            caps = caps
                .platform_rule(seatbelt_deny("file-write*", dir)?)
                .map_err(fail)?;
        }
        for path in &plan.hidden {
            caps = caps
                .platform_rule(seatbelt_deny("file-read* file-write*", path)?)
                .map_err(fail)?;
        }
    }
    Ok(caps)
}

/// `(deny <operations> (subpath "<path>"))`, for the path as given and as the
/// file system resolves it (`/tmp` is `/private/tmp` on macOS).
#[cfg(target_os = "macos")]
fn seatbelt_deny(operations: &str, path: &std::path::Path) -> Result<String, String> {
    let mut filters = Vec::new();
    for spelling in [Some(path.to_path_buf()), path.canonicalize().ok()]
        .into_iter()
        .flatten()
    {
        let text = spelling
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", spelling.display()))?;
        if text.chars().any(char::is_control) {
            return Err(format!("{text:?} holds a control character"));
        }
        let quoted = text.replace('\\', "\\\\").replace('"', "\\\"");
        let filter = format!("(subpath \"{quoted}\")");
        if !filters.contains(&filter) {
            filters.push(filter);
        }
    }
    Ok(format!("(deny {operations} {})", filters.join(" ")))
}
