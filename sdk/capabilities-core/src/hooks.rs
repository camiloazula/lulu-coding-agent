//! Capability lifecycle-hook surface: the types a capability uses to
//! participate in a turn beyond contributing static tools. The hooks
//! themselves are the methods of the hook traits a capability names in
//! [`crate::Hooks`]; this module defines the values they exchange with the
//! agent run loop.
//!
//! The run loop fires these at fixed points in a turn, in the order and with
//! the combining rules tabled under "Hook ordering" on [`crate::Hooks`].
//! Each is defaulted to a no-op so existing capabilities are unaffected.

use async_trait::async_trait;
use model::{ApprovalDecision, ApprovalProvider, Message, Part, RiskFinding, Role, ToolDef};
use serde_json::Value;

/// Bounded edit surface handed to [`crate::RequestHooks::before_request`]. It
/// exposes the messages, an appendable system-prompt suffix, and the tool list
/// for *this* request only — never a raw `CompletionRequest` — so a capability
/// can trim/redact history, inject per-turn guidance, or filter tools. The run
/// loop applies the edits to a per-request working copy; the durable
/// conversation is untouched. (Durable compaction goes through
/// [`crate::HistoryMaintainer`], not this facade.) Capability authors are still
/// responsible for preserving provider transcript invariants (roles and
/// `ToolCall` / `ToolResult` pairing); the run loop validates the working copy
/// before serialization and repairs only mechanically obvious orphaned tool
/// halves.
pub struct RequestEdit<'a> {
    /// The messages for this request (a working copy). Trim or redact in place.
    pub messages: &'a mut Vec<Message>,
    /// Text appended to this request's system prompt. Use for context that
    /// does not change within a turn (today's date, the project guide) and
    /// should not live in history; add it with [`RequestEdit::append_system_context`].
    /// What grows or changes as the turn goes on belongs at the end instead
    /// ([`RequestEdit::append_tail_context`]): a local engine reuses the
    /// evaluated start of the last request, and a system prompt that changes
    /// drops all of it.
    pub system_suffix: &'a mut String,
    /// The tool schemas advertised for this request (a working copy). Filter to
    /// hide tools for this step.
    pub tool_defs: &'a mut Vec<ToolDef>,
}

/// What opens the per-request context appended to the last user message: the
/// label ([`crate::lulu_notice`]) of a note lulu wrote, of kind `context`. A
/// constant cannot be built from [`crate::NOTICE_TAG`], so a test holds it to
/// what `lulu_notice` writes.
pub const TAIL_CONTEXT_OPEN: &str = "<lulu_notice kind=\"context\">";

/// What closes it.
pub const TAIL_CONTEXT_CLOSE: &str = "</lulu_notice>";

impl RequestEdit<'_> {
    /// Append `block` to this request's system prompt, after what other
    /// capabilities added (registration order), separated by a blank line.
    /// For text that is the same on every request of a turn. A blank block is
    /// ignored.
    pub fn append_system_context(&mut self, block: &str) {
        if block.trim().is_empty() {
            return;
        }
        if !self.system_suffix.is_empty() {
            self.system_suffix.push_str("\n\n");
        }
        self.system_suffix.push_str(block);
    }

    /// Append `block` to this request's tail context: text attached to the
    /// last user message inside one `<lulu_notice kind="context">` block
    /// ([`TAIL_CONTEXT_OPEN`] and [`TAIL_CONTEXT_CLOSE`]), or a new user
    /// message when the request does not end with one. Several capabilities
    /// may call this in one request; later blocks join the same label, before
    /// its close, in registration order. A blank block is ignored, and a
    /// marker tag the block holds is neutralised ([`crate::defang`]).
    pub fn append_tail_context(&mut self, block: &str) {
        if block.trim().is_empty() {
            return;
        }
        let block = crate::defang(block);
        let opening = format!("\n\n{TAIL_CONTEXT_OPEN}\n");
        let closing = format!("\n{TAIL_CONTEXT_CLOSE}");
        if let Some(last) = self.messages.last_mut() {
            if last.role == Role::User {
                if let Some(Part::Text { content }) = last.parts.last_mut() {
                    if content.starts_with(&opening) {
                        if let Some(open) = content.strip_suffix(closing.as_str()) {
                            *content = format!("{open}\n\n{block}{closing}").into();
                            return;
                        }
                    }
                }
                last.parts.push(Part::Text {
                    content: format!("{opening}{block}{closing}").into(),
                });
                return;
            }
        }
        self.messages.push(Message::user(format!(
            "{TAIL_CONTEXT_OPEN}\n{block}{closing}"
        )));
    }
}

/// A capability's verdict on a tool call from [`crate::ToolGates::before_tool`].
///
/// The run loop combines verdicts across all capabilities (phase by phase, see
/// "Hook ordering" on [`crate::Hooks`]): any [`ToolGate::Deny`]
/// short-circuits (first wins); otherwise any [`ToolGate::Allow`] authorizes the
/// call; otherwise (all [`ToolGate::Proceed`]) a read-only tool runs and a
/// writable tool is denied for lack of an authorizing gate (fail-safe).
#[derive(Debug, Clone)]
pub enum ToolGate {
    /// Abstain — this capability takes no position on the call. The default.
    Proceed,
    /// Explicitly authorize the call (e.g. the permission capability allowing a
    /// writable tool). Distinct from `Proceed` so the run loop can tell
    /// "authorized" from "nobody adjudicated".
    Allow,
    /// Block the call. `reason` is surfaced to the model as the denial
    /// reason. `risks` is what a guard found in the call, whoever said no
    /// (the mode, or the person asked); empty for a refusal no guard had a
    /// finding for, which is what [`ToolGate::deny`] builds. The model reads
    /// the reason alone; the findings go to the records of the run (the
    /// session journal and the `tool.call` span), so a reader of either can
    /// name the rule without running the guard again. One variant for every
    /// refusal, so no code can take a refusal with findings for anything
    /// but a refusal. `held` names the guard of lulu's own that refused
    /// ([`ToolGate::hold`]), so a frontend shows lulu's notice and not a
    /// failure; `None` for every other refusal, the permission gate's and a
    /// plugin's among them. The model reads the same reason either way.
    Deny {
        reason: String,
        risks: Vec<RiskFinding>,
        held: Option<crate::Held>,
    },
    /// The call needs a decision this run cannot obtain (no interactive
    /// approval channel reached the user). Stops every gate phase like `Deny`,
    /// but instead of refusing, the run ends with the call deferred and the
    /// caller resumes it with a [`model::ResumeDecision`]. Carries what made the
    /// gate ask (empty when it found nothing), for the caller to show with
    /// the question.
    Defer(Vec<RiskFinding>),
}

impl ToolGate {
    /// A refusal with no guard's finding behind it: the reason alone.
    #[must_use]
    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
            risks: Vec::new(),
            held: None,
        }
    }

    /// A refusal by one of lulu's own guards (a weak-model gate), not the
    /// user's: the model reads `reason`, a person reads `held`'s notice.
    #[must_use]
    pub fn hold(held: crate::Held, reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
            risks: Vec::new(),
            held: Some(held),
        }
    }
}

/// A capability's verdict on the final turn output from
/// [`crate::FinishHooks::before_finish`].
#[derive(Debug, Clone)]
pub enum OutputVerdict {
    /// Let the turn finish with this output.
    Accept,
    /// Reject and send the model back for another pass; the string is the
    /// feedback message. Bounded by a per-run budget in the run loop so a
    /// capability cannot loop the turn forever.
    Retry(String),
}

/// Fail-closed approval channel: denies every request. For callers that must
/// refuse rather than defer, such as a one-shot run nobody can resume.
pub struct DeniedApproval;

#[async_trait]
impl ApprovalProvider for DeniedApproval {
    async fn approve(
        &self,
        _tool_name: &str,
        _args: &Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        ApprovalDecision::Deny("no approval handler installed".into())
    }
}

/// The approval channel of a run with nobody to ask: defers every request.
/// The default [`crate::RunScope::approval`] until an interactive
/// provider is injected (by the agent, per turn). A deferred call never
/// runs: the run ends listing it, and only a caller's decision on a
/// follow-up run can let it through the gate. Deferring, like denying, keeps
/// the gate fail-safe if a wiring step is ever missed.
pub struct DeferredApproval;

#[async_trait]
impl ApprovalProvider for DeferredApproval {
    async fn approve(
        &self,
        _tool_name: &str,
        _args: &Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        ApprovalDecision::Defer
    }
}

#[cfg(test)]
mod tests {
    use crate::{lulu_notice, NOTICE_TAG};

    /// The two hand-written halves of the context label (a constant cannot be
    /// built from the tag) are what `lulu_notice` writes for kind `context`.
    #[test]
    fn the_tail_context_label_is_the_notice_label() {
        let notice = lulu_notice("context", "body");
        assert_eq!(
            notice,
            format!(
                "{}\nbody\n{}",
                crate::TAIL_CONTEXT_OPEN,
                crate::TAIL_CONTEXT_CLOSE
            )
        );
        assert!(crate::TAIL_CONTEXT_OPEN.starts_with(&format!("<{NOTICE_TAG} ")));
        assert_eq!(crate::TAIL_CONTEXT_CLOSE, format!("</{NOTICE_TAG}>"));
    }
}
