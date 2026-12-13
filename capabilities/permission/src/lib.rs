//! Permission capability — the mode-aware tool-call approval gate, as a
//! capability.
//!
//! This is the authoritative interactive gate for the agent's tool lifecycle.
//! It is a mandatory `Slot("approval")` capability, so exactly one is always
//! loaded; the run loop's fail-safe backstop denies writable tools if none is
//! present, so there is no fail-open path.
//!
//! A caller's decision comes first. In a resumed run the run loop puts the
//! caller's answer for this exact call on
//! [`CallScope::decision`](capabilities_core::CallScope::decision);
//! `Approve` allows and `Deny` denies, in every mode, because the user already
//! answered this call and a laxer mode must never override a deny.
//! `ApproveWith` carries arguments the caller wrote, which no guard has read:
//! the edited call is judged like the model's, and runs unless a guard finds
//! something in it, which asks again (`judge_edited`).
//!
//! Otherwise the decision starts from one trivial fact — a tool is either
//! read-only (no writes, no shell, no side effects) or it isn't:
//!
//! - read-only tool → `Allow`, in any mode, unless a guard has a finding in
//!   the call (below).
//! - writable tool → in `Bypass`, `Allow`; in `Manual`, ask the user (bar a
//!   `bash` line that only reads inside the workspace, which runs; see below)
//!   via the interactive channel carried on
//!   [`RunScope::approval`](capabilities_core::RunScope::approval); in
//!   `Auto`, a separate classifier request (the `auto` module) decides between
//!   allowing outright and falling back to the `Manual` ask — with every
//!   classifier failure degrading to the ask, never to an allow.
//! - a `bash` call is judged by the shell guard first (the `policy` module,
//!   which holds the table of what each mode does with the findings and the
//!   line's effect): in `Manual` a safe line that only reads inside the
//!   workspace runs and any other asks; in `Auto` a safe line runs and a risky
//!   one asks, with the findings on the question, and `Bypass` denies a line
//!   with a finding of a few rules without asking.
//! - a tool that declared what a guard reads in its arguments
//!   (`model::ToolDef::guarded`, on the call's context as
//!   `CallScope::guarded`) is judged by that before its name
//!   says anything: each argument with the guard for what it holds, a path
//!   read or written, an address, a command or text that leaves the
//!   machine, every finding on one question. `web_fetch`
//!   declares its `url`, `describe_image` its
//!   `path` (read).
//! - a `web_fetch` call is judged by
//!   the URL guard before the read-only shortcut, and so is an MCP tool call's
//!   `url`, `uri` or `href` string argument: an address with a finding asks in
//!   `Manual` and `Auto`, with the findings on the question, and runs in
//!   `Bypass`; one with none is decided as before. An MCP tool call's `path`,
//!   `file`, `filename`, `dir` or `directory` argument that carries its own
//!   place (from the root, `~`, a drive or a share) is judged by the file
//!   guard the same way, as a read where the tool is read-only and a write
//!   otherwise, and its `command`, `cmd` or `script` argument by the shell
//!   guard, with `Bypass` denying the rules it denies a `bash` line for.
//! - a `text_search`, `ast_search` or `repo_map` rooted at a path is judged by
//!   the file guard as a `read` of that path is: inside a project the guard
//!   finds nothing and it runs as before; with the home directory as a
//!   workspace, a search rooted at a key asks.
//! - text that leaves the machine is read by the secrets guard as a `write`'s
//!   is: a `bash` line itself, every string argument of an MCP tool call and
//!   and the text a tool declares as text that leaves the machine. A credential in it asks in
//!   `Manual` and `Auto` with the findings, beside the other guards' for the
//!   call, and runs in `Bypass`.
//! - a `describe_image` call, which reads any path on the machine and sends
//!   the bytes to the model's provider, is judged by the file guard as a
//!   `read` of its `path`: a key asks in `Manual` and `Auto` with the
//!   finding; a safe path is decided as the writable tool it is.
//! - a `read`, `write` or `edit` call is judged by the file guard before the
//!   read-only shortcut: a `read` with no finding runs as before and one of a
//!   key asks in `Manual` and `Auto`; a safe `write` or `edit` asks in
//!   `Manual` and runs in `Auto` with no classifier request; a risky one asks
//!   with the findings, and `Bypass` runs them all.
//! - a call one of the session's allow-rules covers runs without asking,
//!   unless a guard found it risky. The user adds one by answering an ask
//!   with "for this session" ([`ApprovalDecision::AllowForSession`](model::ApprovalDecision::AllowForSession)); it
//!   lives in the session's state, keyed by tool and program
//!   (`capabilities_core::SessionRule`), and is never saved. The one risky
//!   call a rule covers is a file call whose only finding is that it reaches
//!   beyond the workspace, keyed by the kind of call and the folder; a call
//!   to a local address is asked every time.
//!
//! The ask has two routes. The agent's channel reaches the user inline and
//! answers allow or deny while the run waits. With no such channel the ask
//! answers `Defer`: the run ends with the call deferred, and the caller's
//! decision comes back on a follow-up run through the first rule above.
//!
//! The `read_only` bit is supplied per call by the run loop (from each tool's
//! [`model::Tool::read_only`] flag), so this capability holds no tool registry.

mod auto;
mod capability;
mod config_access;
mod modes;
mod policy;
mod session_rules;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::{PermissionCapability, MODE_SETTING};
pub use config_access::PermissionConfigExt;
pub use modes::Mode;
pub use policy::{denied_in_bypass, facts, on_finding, Guard, OnFinding};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "permission";

/// Build the permission capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(PermissionCapability::default())
}

#[cfg(test)]
mod tests;
