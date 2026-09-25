use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::history;
use model::{Message, Part, Usage};

use super::capability_set::BeforeTurnAbort;
use super::lifecycle::{append_history_event, truncate_for_history, AfterTurnGuard};
use super::turn_history::{RunMessages, TurnHistory};
use super::{Agent, AgentError, AgentEvent};

pub(super) enum TurnStart {
    Started {
        history: TurnHistory,
        after_turn_guard: AfterTurnGuard,
    },
    Aborted(RunMessages),
}

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    pub(super) async fn start_turn(
        &self,
        deps: &D,
        user_prompt: &str,
        user_images: Vec<Part>,
        history: Vec<Message>,
        run_id: &str,
        tx: &mpsc::Sender<AgentEvent<O>>,
    ) -> TurnStart {
        // The conversation this run belongs to is the session on the hook
        // context; a generic agent without capability deps has none.
        let conversation_id = self
            .hook_ctx(deps, 0, &Usage::default(), run_id)
            .map(|ctx| ctx.session_id)
            .filter(|id| !id.is_empty());
        let mut history = TurnHistory::new(history, run_id, conversation_id.as_deref());
        // Append the user message. The caller-supplied prefix is frozen inside
        // `TurnHistory`; this turn can only append to or rewrite its own tail.
        // The base system prompt is injected per-request (see
        // [`TurnHistory::request_messages`]) and deliberately NOT stored in
        // history.
        // `user_with_images` is byte-identical to `Message::user` when there
        // are no images, so the text-only path is unchanged.
        history.push(Message::user_with_images(user_prompt, user_images));
        if let Some(ctx) = self.hook_ctx(deps, 0, &Usage::default(), run_id) {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                0,
                history::HistoryKind::UserRequest,
            );
            event.summary = Some(truncate_for_history(user_prompt, 260));
            append_history_event(&ctx, event).await;
        }

        // Arm the after_turn teardown guard FIRST (before before_turn), so a
        // before_turn failure still tears down any capability that opened
        // resources — after_turn is contracted idempotent/safe-to-run-without-
        // enter. Disarmed when no typed capability adapter is installed.
        let mut after_turn_guard = match self.hook_ctx(deps, 0, &Usage::default(), run_id) {
            Some(ctx) => AfterTurnGuard::new(self.capabilities.clone(), ctx),
            None => AfterTurnGuard::disarmed(),
        };

        // Capability before_turn: open per-turn resources. An Err — or a panic
        // (treated as a failed start, fail-safe) — aborts the turn cleanly (the
        // Error event makes the caller surface it).
        if let Some(ctx) = self.hook_ctx(deps, 0, &Usage::default(), run_id) {
            if let Err(BeforeTurnAbort { capability, reason }) =
                self.capabilities.before_turn(&ctx).await
            {
                let err = AgentError::Capability(format!(
                    "capability '{capability}' could not start the turn: {reason}"
                ));
                let _ = tx.send(AgentEvent::Error(err)).await;
                if let Some(ctx) = self.hook_ctx(deps, 0, &Usage::default(), run_id) {
                    let mut event = history::HistoryEvent::new(
                        &ctx.session_id,
                        &ctx.run_id,
                        ctx.step,
                        history::HistoryKind::TurnErrored,
                    );
                    event.summary = Some(format!(
                        "capability '{capability}' could not start: {reason}"
                    ));
                    append_history_event(&ctx, event).await;
                }
                after_turn_guard.run().await;
                return TurnStart::Aborted(history.snapshot());
            }
        }

        TurnStart::Started {
            history,
            after_turn_guard,
        }
    }
}
