//! The inline approval route: a bridge from the run's approval gateway to the
//! frontend.
//!
//! The runner runs in a background tokio task and calls
//! `ApprovalProvider::approve` whenever a tool needs user confirmation.
//! That call must round-trip to the CLI, which surfaces a TUI prompt and
//! eventually returns an answer.
//!
//! Wire shape:
//!   1. `InlineApprovalProvider::approve` allocates a fresh `approval_id`,
//!      registers a `oneshot::Sender<ApprovalAnswer>` in `pending` under that
//!      id, and emits `AgentEvent::ApprovalRequest`, naming the session rule
//!      an allow for the session would keep and carrying what made the gate
//!      judge the call risky.
//!   2. The CLI receives the event, prompts the user, sends back
//!      `AgentOp::ApprovalResponse { approval_id, answer }`.
//!   3. The agent's main loop handles the op by looking up the sender
//!      in `pending` and firing it.
//!   4. The provider's `.approve` wakes from the oneshot await with the
//!      answer and returns an `ApprovalDecision`.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex, PoisonError,
};

use async_trait::async_trait;
use capabilities_core::SessionRule;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding, ToolLabel};
use serde_json::Value;
use std::collections::HashMap;
use tokio::sync::{mpsc, oneshot};

use super::events::AgentEvent;
use super::ops::ApprovalAnswer;

pub(super) type ApprovalSenders = Arc<Mutex<HashMap<u64, oneshot::Sender<ApprovalAnswer>>>>;

/// How a question names the call it asks about: the run's own labels, so
/// the card's title is what the step says (`Runner::tool_label`).
pub(super) type CallLabels = Arc<dyn Fn(&str, &Value) -> ToolLabel + Send + Sync>;

pub(super) struct InlineApprovalProvider {
    event_tx: mpsc::Sender<AgentEvent>,
    pending: ApprovalSenders,
    next_id: Arc<AtomicU64>,
    labels: CallLabels,
}

impl InlineApprovalProvider {
    pub(super) fn new(
        event_tx: mpsc::Sender<AgentEvent>,
        pending: ApprovalSenders,
        next_id: Arc<AtomicU64>,
        labels: CallLabels,
    ) -> Self {
        Self {
            event_tx,
            pending,
            next_id,
            labels,
        }
    }
}

#[async_trait]
impl ApprovalProvider for InlineApprovalProvider {
    async fn approve(
        &self,
        tool_name: &str,
        args: &Value,
        call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel::<ApprovalAnswer>();

        // Register the reply slot BEFORE emitting the event — otherwise a
        // very fast CLI response could race and hit an empty pending map.
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.insert(id, reply_tx);
        }

        let send_result = self
            .event_tx
            .send(AgentEvent::ApprovalRequest {
                approval_id: id,
                tool_name: tool_name.to_string(),
                args: args.clone(),
                // Named here, by the arguments asked about: a rewrite that
                // has not reached the frontend yet cannot leave it stale.
                label: (self.labels)(tool_name, args),
                call_id: call_id.to_string(),
                // A call the gate found risky is allowed once only: no rule
                // covers it, so the question offers none. The one exception
                // is a navigation to a local host (`SessionRule::for_asked`).
                session_rule: SessionRule::for_asked(tool_name, args, risks)
                    .map(|rule| rule.words().to_string()),
                findings: risks.to_vec(),
            })
            .await;
        if send_result.is_err() {
            // CLI has gone away; clean up our pending slot and deny.
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            return ApprovalDecision::Deny("approval channel closed (CLI not listening)".into());
        }

        match reply_rx.await {
            Ok(ApprovalAnswer::AllowOnce) => ApprovalDecision::Allow,
            Ok(ApprovalAnswer::AllowForSession) => ApprovalDecision::AllowForSession,
            Ok(ApprovalAnswer::Deny) => ApprovalDecision::Deny("user denied".into()),
            Err(_) => {
                ApprovalDecision::Deny("approval request dropped before the user answered".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider() -> (
        Arc<InlineApprovalProvider>,
        mpsc::Receiver<AgentEvent>,
        ApprovalSenders,
    ) {
        let (event_tx, event_rx) = mpsc::channel(4);
        let pending = ApprovalSenders::default();
        let provider = InlineApprovalProvider::new(
            event_tx,
            pending.clone(),
            Arc::default(),
            Arc::new(capabilities_core::tool_label),
        );
        (Arc::new(provider), event_rx, pending)
    }

    /// Ask about `args` with `risks`; return the event the frontend gets.
    async fn asked(args: Value, risks: Vec<RiskFinding>) -> AgentEvent {
        let (provider, mut events, _pending) = provider();
        tokio::spawn(async move { provider.approve("bash", &args, "call-1", &risks).await });
        events.recv().await.expect("the request")
    }

    /// A call with no findings carries the session rule that covers it.
    #[tokio::test]
    async fn a_safe_call_names_its_session_rule_and_carries_no_findings() {
        let event = asked(serde_json::json!({"command": "cargo test"}), Vec::new()).await;
        let AgentEvent::ApprovalRequest {
            session_rule,
            findings,
            ..
        } = event
        else {
            panic!("an approval request");
        };
        assert_eq!(session_rule.as_deref(), Some("cargo test"));
        assert!(findings.is_empty());
    }

    /// A navigation to a local host carries its finding and offers the rule
    /// of its host; a name that can resolve elsewhere, another finding and
    /// `web_fetch` offer none.
    #[tokio::test]
    async fn a_navigation_to_a_local_host_offers_a_rule_of_its_host() {
        let finding = |rule: &str, target: &str| RiskFinding {
            rule: rule.to_string(),
            reason: "fetches your own machine".to_string(),
            target: Some(target.to_string()),
            instead: None,
        };
        let (provider, mut events, _pending) = provider();
        async fn rule_of(
            provider: &Arc<InlineApprovalProvider>,
            events: &mut mpsc::Receiver<AgentEvent>,
            tool: &'static str,
            risk: RiskFinding,
        ) -> Option<String> {
            let provider = Arc::clone(provider);
            tokio::spawn(async move {
                let args = serde_json::json!({"url": "http://x/"});
                provider.approve(tool, &args, "call-1", &[risk]).await
            });
            let Some(AgentEvent::ApprovalRequest {
                session_rule,
                findings,
                ..
            }) = events.recv().await
            else {
                panic!("an approval request");
            };
            assert_eq!(findings.len(), 1);
            session_rule
        }
        assert_eq!(
            rule_of(
                &provider,
                &mut events,
                "browser_navigate",
                finding("local_address", "localhost")
            )
            .await
            .as_deref(),
            Some("fetches of localhost")
        );
        for (tool, risk) in [
            (
                "browser_navigate",
                finding("local_address", "127.0.0.1.nip.io"),
            ),
            ("browser_navigate", finding("metadata", "169.254.169.254")),
            ("web_fetch", finding("local_address", "localhost")),
        ] {
            assert_eq!(
                rule_of(&provider, &mut events, tool, risk.clone()).await,
                None,
                "{tool} {risk:?}"
            );
        }
    }

    /// A call the gate found risky carries its findings and, though its
    /// shape would have a rule (`git push`), offers none: it is allowed once.
    #[tokio::test]
    async fn a_risky_call_carries_its_findings_and_offers_no_session_rule() {
        let risk = RiskFinding {
            rule: "git_remote".to_string(),
            reason: "rewrites a branch on the remote".to_string(),
            target: Some("origin".to_string()),
            instead: None,
        };
        let event = asked(
            serde_json::json!({"command": "git push --force"}),
            vec![risk.clone()],
        )
        .await;
        let AgentEvent::ApprovalRequest {
            session_rule,
            findings,
            ..
        } = event
        else {
            panic!("an approval request");
        };
        assert_eq!(session_rule, None);
        assert_eq!(findings, [risk]);
    }

    /// The question names the call itself, by the run's label for the
    /// arguments it asks about: a rewrite whose event is still on its way
    /// cannot leave the card's title stale.
    #[tokio::test]
    async fn the_question_names_the_call_by_the_arguments_it_asks_about() {
        let (event_tx, mut events) = mpsc::channel(4);
        let labels: CallLabels = Arc::new(|name, args| ToolLabel {
            verb: format!("Run {name}"),
            target: model::LabelTarget::Text(args["path"].as_str().unwrap_or_default().to_string()),
        });
        let provider = Arc::new(InlineApprovalProvider::new(
            event_tx,
            ApprovalSenders::default(),
            Arc::default(),
            labels,
        ));
        tokio::spawn(async move {
            let args = serde_json::json!({"path": "docs/b.txt"});
            provider.approve("reader", &args, "c1", &[]).await
        });
        let Some(AgentEvent::ApprovalRequest { label, args, .. }) = events.recv().await else {
            panic!("an approval request");
        };
        assert_eq!(args["path"], "docs/b.txt");
        assert_eq!(label.text(), "Run reader docs/b.txt");
    }
}
