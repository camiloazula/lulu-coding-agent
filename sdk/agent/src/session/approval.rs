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

use super::record::{EventOut, EventSink};
use super::Agent;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::SessionRule;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding, ToolLabel};
use serde_json::Value;
use std::collections::HashMap;
#[cfg(test)]
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use super::events::AgentEvent;
use super::ops::ApprovalAnswer;
use crate::denial;

pub(super) type ApprovalSenders = Arc<Mutex<HashMap<u64, oneshot::Sender<ApprovalAnswer>>>>;

/// How a question names the call it asks about: the run's own labels, so
/// the card's title is what the step says (`Runner::tool_label`).
pub(super) type CallLabels = Arc<dyn Fn(&str, &Value) -> ToolLabel + Send + Sync>;

pub(super) struct InlineApprovalProvider {
    event_tx: EventSink,
    pending: ApprovalSenders,
    next_id: Arc<AtomicU64>,
    labels: CallLabels,
    /// Who reads the reason of a denial: the model for a turn's calls, a
    /// person for a frontend's own gated action.
    reader: denial::Reader,
}

impl InlineApprovalProvider {
    /// The channel of a model's turn: a denial reads to the model.
    pub(super) fn new(
        event_tx: impl Into<EventSink>,
        pending: ApprovalSenders,
        next_id: Arc<AtomicU64>,
        labels: CallLabels,
    ) -> Self {
        Self {
            event_tx: event_tx.into(),
            pending,
            next_id,
            labels,
            reader: denial::Reader::Model,
        }
    }

    /// The channel of a frontend's own gated action (its shell run, a
    /// revert): a denial is shown to the person who started it, in short.
    pub(super) fn for_frontend(mut self) -> Self {
        self.reader = denial::Reader::Frontend;
        self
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
            let mut guard = self.pending.lock().recover_poisoned();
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
                // is a file call beyond the workspace, covered by its folder
                // (`SessionRule::for_asked`).
                session_rule: SessionRule::for_asked(tool_name, args, risks)
                    .map(|rule| rule.words().to_string()),
                findings: risks.to_vec(),
            })
            .await;
        // Every way the question can end without an allow is a deny, and
        // the words the model reads for each are built in `denial::reason`
        // from the findings the gate had: a person's no, and the three ways
        // nobody could be asked (a frontend with no one to ask, the channel
        // closed, the request dropped) which read the same to the model.
        let nobody = || {
            ApprovalDecision::Deny(denial::reason(
                self.reader,
                denial::Refusal::NobodyToAsk,
                tool_name,
                risks,
            ))
        };
        if send_result.is_err() {
            // CLI has gone away; clean up our pending slot and deny.
            self.pending.lock().recover_poisoned().remove(&id);
            return nobody();
        }

        let answer = reply_rx.await;
        // The record of a model's turn hears the answer as a frontend's
        // reducer does; a frontend's own run (a revert, a commit) is not
        // recorded.
        if let (Ok(answer), denial::Reader::Model) = (&answer, self.reader) {
            if !matches!(answer, ApprovalAnswer::Unattended) {
                self.event_tx.answered(
                    call_id,
                    tool_name,
                    &(self.labels)(tool_name, args),
                    args,
                    *answer,
                );
            }
        }
        match answer {
            Ok(ApprovalAnswer::AllowOnce) => ApprovalDecision::Allow,
            Ok(ApprovalAnswer::AllowForSession) => ApprovalDecision::AllowForSession,
            Ok(ApprovalAnswer::Deny) => ApprovalDecision::Deny(denial::reason(
                self.reader,
                denial::Refusal::PersonSaidNo,
                tool_name,
                risks,
            )),
            Ok(ApprovalAnswer::Unattended) | Err(_) => nobody(),
        }
    }
}

/// Build the interactive approval channel for a turn: an
/// [`InlineApprovalProvider`] that turns a gate's Ask into
/// `AgentEvent::ApprovalRequest` and waits for the matching op response.
/// Injected onto each turn's [`CapabilityContext`] (the permission
/// capability calls it), so a bundle rebuild needs no re-install — the
/// channel is rebuilt fresh per turn from the agent's stable `event_tx`
/// and pending map.
pub(super) fn approval_channel(
    agent: &Agent,
    event_tx: &impl EventOut,
) -> Arc<dyn ApprovalProvider> {
    Arc::new(inline_approval(agent, event_tx))
}

/// [`approval_channel`] for a frontend's own gated action (its
/// shell run, a revert), where a denial is shown to the person who
/// started it and not read by the model.
pub(super) fn frontend_approval_channel(
    agent: &Agent,
    event_tx: &impl EventOut,
) -> Arc<dyn ApprovalProvider> {
    Arc::new(inline_approval(agent, event_tx).for_frontend())
}

fn inline_approval(agent: &Agent, event_tx: &impl EventOut) -> InlineApprovalProvider {
    let runner = Arc::clone(&agent.bundle.runner);
    InlineApprovalProvider::new(
        event_tx.sink(),
        agent.approval_pending.clone(),
        agent.approval_next_id.clone(),
        Arc::new(move |name, args| runner.tool_label(name, args)),
    )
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

    /// A call to a local address carries its finding and offers no rule, for
    /// an MCP server's tool as for `web_fetch`: it is asked every time. No
    /// other address finding offers one either.
    #[tokio::test]
    async fn a_call_to_a_local_address_offers_no_rule() {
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
        for (tool, risk) in [
            ("mcp__pages__open", finding("local_address", "localhost")),
            ("mcp__pages__open", finding("local_address", "127.0.0.1")),
            (
                "mcp__pages__open",
                finding("local_address", "127.0.0.1.nip.io"),
            ),
            ("mcp__pages__open", finding("metadata", "169.254.169.254")),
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

    /// How the question about a `bash` call ended, as the decision the gate
    /// gets: `answer` is what the frontend sent, `None` when the request is
    /// dropped before an answer. `frontend` asks on the channel of a
    /// frontend's own action instead of a model's turn.
    async fn decided(
        frontend: bool,
        answer: Option<ApprovalAnswer>,
        risks: Vec<RiskFinding>,
    ) -> ApprovalDecision {
        let (provider, mut events, pending) = provider();
        let provider = if frontend {
            Arc::new(Arc::into_inner(provider).expect("one owner").for_frontend())
        } else {
            provider
        };
        let args = serde_json::json!({"command": "rm -rf build"});
        let call = tokio::spawn(async move { provider.approve("bash", &args, "c1", &risks).await });
        let Some(AgentEvent::ApprovalRequest { approval_id, .. }) = events.recv().await else {
            panic!("an approval request");
        };
        let sender = pending
            .lock()
            .unwrap()
            .remove(&approval_id)
            .expect("waiting");
        match answer {
            Some(answer) => sender.send(answer).expect("the run is waiting"),
            None => drop(sender),
        }
        call.await.expect("the gate is answered")
    }

    fn deleting() -> RiskFinding {
        RiskFinding {
            rule: "delete".to_string(),
            reason: "deletes files".to_string(),
            target: Some("build".to_string()),
            instead: None,
        }
    }

    fn denial(decision: ApprovalDecision) -> String {
        match decision {
            ApprovalDecision::Deny(reason) => reason,
            other => panic!("a denial, got {other:?}"),
        }
    }

    /// An answer that means nobody can be asked, a request dropped before an
    /// answer and a channel that closed are one situation to the model: the
    /// words say nobody could be asked and why the call needed asking. A
    /// person's no is another, and none of them allows the call.
    #[tokio::test]
    async fn every_way_nobody_is_asked_reads_the_same_and_a_persons_no_reads_otherwise() {
        let risks = vec![deleting()];
        let expected = denial::reason(
            denial::Reader::Model,
            denial::Refusal::NobodyToAsk,
            "bash",
            &risks,
        );
        assert!(expected.contains("deletes files (`build`)"), "{expected}");

        let unattended = decided(false, Some(ApprovalAnswer::Unattended), risks.clone()).await;
        assert_eq!(denial(unattended), expected);

        let dropped = decided(false, None, risks.clone()).await;
        assert_eq!(denial(dropped), expected);

        // The frontend went away before the question reached it.
        let (provider, events, pending) = provider();
        drop(events);
        let args = serde_json::json!({"command": "rm -rf build"});
        let closed = provider.approve("bash", &args, "c1", &risks).await;
        assert_eq!(denial(closed), expected);
        assert!(pending.lock().unwrap().is_empty(), "the slot is cleaned up");

        let said_no = decided(false, Some(ApprovalAnswer::Deny), risks).await;
        assert_eq!(
            denial(said_no),
            denial::reason(
                denial::Reader::Model,
                denial::Refusal::PersonSaidNo,
                "bash",
                &[],
            )
        );
    }

    /// The words of a frontend's own gated action are short: a person reads
    /// them in a step, and the model never does.
    #[tokio::test]
    async fn a_frontends_own_action_reads_a_short_reason() {
        let said_no = decided(true, Some(ApprovalAnswer::Deny), vec![deleting()]).await;
        assert_eq!(denial(said_no), "user denied");
        let nobody = decided(true, Some(ApprovalAnswer::Unattended), vec![deleting()]).await;
        assert_eq!(denial(nobody), "nobody was there to answer");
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
