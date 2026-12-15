//! Approval gateway interface and the approval data a run exchanges with its
//! caller.
//!
//! Before dispatching each tool call, the `permission` capability's gate
//! consults an `ApprovalProvider` (if one is configured). The provider returns
//! `Allow`, `AllowForSession`, `Deny(reason)`, or `Defer`. A `Deny`
//! short-circuits dispatch — the denied tool's "result" becomes a JSON error
//! string that flows back through the model, so the model sees the rejection
//! and can adapt (e.g. switch strategies, ask the user, or stop). A `Defer`
//! ends the run: the result lists the call as a [`DeferredCall`], and a
//! follow-up run answers it with a [`CallDecision`].
//!
//! There are therefore two routes to one decision, and both go through the
//! same permission gate:
//! - **inline**: a provider that can reach the user (the terminal's prompt)
//!   answers `Allow`/`Deny` while the run waits;
//! - **as data**: a provider that cannot answers `Defer`; the run ends with
//!   the calls that need decisions, and the caller resumes with them.
//!
//! The trait is intentionally mode-agnostic. The decision of *what* mode
//! means — which calls are safe to auto-allow and what an unsafe call does
//! in each mode — lives one layer up (in the `permission` capability's
//! gate). This keeps the model crate free of any UI or policy.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone)]
pub enum ApprovalDecision {
    /// Allow this call only.
    Allow,
    /// Allow this call, and every later call the same session allow-rule
    /// covers for the rest of the session (see
    /// `capabilities_core::SessionRule`). A gate that keeps no rules treats it
    /// as `Allow`.
    AllowForSession,
    Deny(String),
    /// The provider cannot decide inside this run: hand the call to the
    /// caller. Only the run loop's tool gate can act on this (it ends the run
    /// with the call deferred); any other caller must treat it as a denial.
    Defer,
}

/// One reason the gate found a call risky, for the question to show under
/// the call: `deletes your home directory` · `~`. The gate's analysis stays
/// the gate's; what travels is these words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskFinding {
    /// The rule that found it, in a stable `snake_case` name (`delete`).
    pub rule: String,
    /// What the call would do, in a few words (`deletes your home
    /// directory`).
    pub reason: String,
    /// The argument it is about, as written, where there is one (`~`).
    pub target: Option<String>,
    /// What to do instead, in the same voice as `reason`, where the guard
    /// knows a real way out (`stash the changes first` beside `throws away
    /// uncommitted changes`); `None` where there is no safe general advice.
    /// A frontend from before this field reads a finding without it.
    #[serde(default)]
    pub instead: Option<String>,
}

#[async_trait]
pub trait ApprovalProvider: Send + Sync {
    /// Approve, deny, or defer a tool call. `call_id` is the id of the
    /// specific call being gated, so an interactive provider can name the
    /// exact call it is asking about (e.g. correlate a UI prompt with its
    /// tool). `risks` is what made the gate ask about a call it judged risky
    /// (empty when it found nothing): the provider shows it with the
    /// question, and a call with risks is allowed once, never for the
    /// session. The result is awaited inside the agent loop, so the
    /// implementation is free to block on a user prompt, an HTTP call, or any
    /// other async work.
    async fn approve(
        &self,
        tool_name: &str,
        args: &Value,
        call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision;
}

/// A tool call a run ended on, unanswered: the first one because it needs a
/// decision the run could not obtain, the rest because they come after it in
/// the same batch and wait for it. `args` are what would execute if the call
/// were approved as is: for the deferred call, the arguments the gate saw
/// after any pure-gate rewrite; for a call behind it, which no gate has seen
/// yet, the model's (or the caller's edit). `risks` is what made the gate
/// ask about the deferred call (empty when it found nothing, and always empty
/// for a call behind it), so the caller can show the question as an inline
/// frontend would, without judging the line itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeferredCall {
    pub call_id: String,
    pub tool_name: String,
    pub args: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<RiskFinding>,
}

/// The caller's answer to one deferred tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum ResumeDecision {
    /// Run the call with the arguments the model gave.
    Approve,
    /// Run the call with these arguments instead. Every gate phase sees the
    /// edited arguments, so they are checked exactly like the model's: the
    /// permission gate judges them again, and a finding in the edit asks again
    /// (an `Approve` of the model's own call is final, since the caller saw its
    /// findings). With nobody to ask, an edit that has a finding is denied, not
    /// deferred.
    ApproveWith { args: Value },
    /// Do not run the call; the model sees `reason` as the refusal.
    Deny { reason: String },
}

/// The name [`ResumeDecision`] had before it said which decision it is.
#[deprecated(since = "0.1.0", note = "renamed `ResumeDecision`")]
pub type Decision = ResumeDecision;

/// A [`ResumeDecision`] for the deferred call with id `call_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallDecision {
    pub call_id: String,
    #[serde(flatten)]
    pub decision: ResumeDecision,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_decision_round_trips_as_flat_json() {
        let decisions = vec![
            CallDecision {
                call_id: "c1".into(),
                decision: ResumeDecision::Approve,
            },
            CallDecision {
                call_id: "c2".into(),
                decision: ResumeDecision::ApproveWith {
                    args: serde_json::json!({"path": "b"}),
                },
            },
            CallDecision {
                call_id: "c3".into(),
                decision: ResumeDecision::Deny {
                    reason: "not now".into(),
                },
            },
        ];
        let json = serde_json::to_value(&decisions).expect("decisions serialize");
        assert_eq!(
            json,
            serde_json::json!([
                {"call_id": "c1", "decision": "approve"},
                {"call_id": "c2", "decision": "approve_with", "args": {"path": "b"}},
                {"call_id": "c3", "decision": "deny", "reason": "not now"},
            ])
        );
        let back: Vec<CallDecision> = serde_json::from_value(json).expect("decisions parse");
        assert_eq!(back, decisions);
    }

    /// A finding from before `instead` was on the wire still reads, with no
    /// way out; one with it round-trips.
    #[test]
    fn a_finding_reads_with_or_without_its_way_out() {
        let old: RiskFinding = serde_json::from_value(serde_json::json!({
            "rule": "delete", "reason": "deletes your home directory", "target": "~"
        }))
        .expect("a finding without instead parses");
        assert_eq!(old.instead, None);
        let new = RiskFinding {
            rule: "git_discard".into(),
            reason: "throws away uncommitted changes".into(),
            target: None,
            instead: Some("stash the changes first (`git stash`)".into()),
        };
        let json = serde_json::to_value(&new).expect("a finding serializes");
        let back: RiskFinding = serde_json::from_value(json).expect("a finding parses");
        assert_eq!(back, new);
    }
}
