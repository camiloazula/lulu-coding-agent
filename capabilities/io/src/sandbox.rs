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
pub(crate) use launch::{launch, program};
pub use launch::{Launch, ProgramAccess};
pub use launch_error::LaunchError;
pub(crate) use plan::{Plan, PlanInput};
pub use refusal::refusal_now;
pub(crate) use refusal::{
    allowed, blocked, failure_mark, launcher_failure, refused_by_sandbox, Allowed,
};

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

mod granted_paths;
mod launch;
mod launch_error;
mod plan;
mod read_rules;
mod refusal;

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
