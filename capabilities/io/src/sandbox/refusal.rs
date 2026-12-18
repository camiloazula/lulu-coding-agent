//! What a refusal says: a command's failure the sandbox caused, the
//! launcher's own failure, and why no command can run now.

use std::path::PathBuf;

use super::{
    platform, program, support, Plan, PlanInput, Refusal, Settings, Support, FAILURE_EXIT,
    FAILURE_SENTINEL, PLATFORM_HAS_SANDBOX,
};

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

/// What the sandbox let a command do: the sentence a refusal shows the
/// model, and whether the network was on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Allowed {
    /// What the sandbox lets a command do, for the model to read beside a
    /// refusal: one sentence, the same every time.
    pub(crate) words: String,
    /// Whether the command could use the network.
    pub(crate) network: bool,
}

/// What the sandbox `settings` make lets a command do.
#[must_use]
pub(crate) fn allowed(settings: &Settings) -> Allowed {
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
    let words = format!(
        "this command ran in the OS sandbox: it may write the workspace, the temp folders and the \
         build caches, {credentials}, and {network}; it may not write anywhere else. Do not retry \
         it as it is: ask the user to approve a write elsewhere, naming the path."
    );
    Allowed {
        words,
        network: settings.network,
    }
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
