use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::history;
use model::{Message, Part, Usage};

use super::capability_set::BeforeTurnAbort;
use super::lifecycle::{append_history_event, truncate_for_history, AfterTurnGuard};
use super::run_loop::Recovery;
use super::turn_history::{RunMessages, TurnHistory};
use super::{AgentError, RunEvent, Runner};

/// What opens a run's tail.
pub(super) enum TurnOpening<'a> {
    /// A new user message: the prompt and any attached images, and how it
    /// resumes an unfinished turn, if it does.
    Prompt {
        text: &'a str,
        images: Vec<Part>,
        recovery: Option<&'a Recovery>,
    },
    /// A resume of deferred tool calls. Nothing is appended here: the
    /// history already ends on those calls, and their results must be the
    /// next message. `summary` is journaled as the `TurnResumed` event.
    Resume { summary: String },
}

pub(super) enum TurnStart {
    Started {
        history: TurnHistory,
        after_turn_guard: AfterTurnGuard,
    },
    Aborted(RunMessages),
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    pub(super) async fn start_turn(
        &self,
        deps: &D,
        opening: TurnOpening<'_>,
        history: Vec<Message>,
        run_id: &str,
        tx: &mpsc::Sender<RunEvent<O>>,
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
        // A resumed turn's message leads with the recovery preamble and the
        // question's images; the journal keeps the user's own words.
        let mut resumed = None;
        let (kind, summary) = match opening {
            TurnOpening::Prompt {
                text,
                images,
                recovery,
            } => {
                let message = match recovery {
                    Some(recovery) => {
                        resumed = Some(recovery);
                        let mut all_images = recovery.images.clone();
                        all_images.extend(images);
                        // The note is lulu's own label; the user's words and
                        // what came with them are not (`user_message`).
                        crate::text::user_message(
                            &format!("{}\n\n", recovery.preamble),
                            text,
                            all_images,
                        )
                    }
                    None => crate::text::user_message("", text, images),
                };
                history.push(message);
                (
                    history::HistoryKind::UserRequest,
                    truncate_for_history(text, 260),
                )
            }
            TurnOpening::Resume { summary } => (history::HistoryKind::TurnResumed, summary),
        };
        if let Some(ctx) = self.hook_ctx(deps, 0, &Usage::default(), run_id) {
            let mut event = history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, 0, kind);
            event.summary = Some(summary);
            append_history_event(&ctx, event).await;
            if let Some(recovery) = resumed {
                let mut event = history::HistoryEvent::new(
                    &ctx.session_id,
                    &ctx.run_id,
                    0,
                    history::HistoryKind::TurnRecovered,
                );
                event.summary = Some(truncate_for_history(&recovery.question, 260));
                event.target = Some(recovery.resumes.clone());
                append_history_event(&ctx, event).await;
            }
        }

        // Arm the after_turn teardown guard FIRST (before before_turn), so a
        // before_turn failure still tears down any capability that opened
        // resources — after_turn runs exactly once and must tolerate running
        // without its before_turn. Disarmed when no typed capability adapter
        // is installed.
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
                let _ = tx.send(RunEvent::Error(err)).await;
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
