//! How a run opens: its tail started (`start_turn`: the prompt or the resume
//! appended, the before-turn hooks asked), and the [`OpenRun`](open_run::OpenRun)
//! its stages share from there to its end.

use capabilities_core::history;
use model::{Message, Part, Usage};

use super::api::context::hook_ctx;
use super::close::{Ending, FailedAt, JournalLine};
use super::hooks::lifecycle::{append_history_event, truncate_for_history, AfterTurnGuard};
use super::hooks::BeforeTurnAbort;
use super::run_history::RunHistory;
use super::{Deps, RunError, RunnerCore};
use open_run::Recovery;

pub(super) mod open_run;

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
        history: RunHistory,
        after_turn_guard: AfterTurnGuard,
    },
    /// A capability refused to start the turn: the run ends on `ending`
    /// at once, its teardown still to run.
    Aborted {
        history: RunHistory,
        after_turn_guard: AfterTurnGuard,
        ending: Ending,
    },
}

pub(super) async fn start_turn<D: Deps>(
    runner: &RunnerCore<D>,
    deps: &D,
    opening: TurnOpening<'_>,
    history: Vec<Message>,
    run_id: &str,
) -> TurnStart {
    // The conversation this run belongs to is the session on the hook
    // context; a generic agent without capability deps has none.
    let conversation_id = hook_ctx(runner, deps, 0, &Usage::default(), run_id)
        .map(|ctx| ctx.session.id)
        .filter(|id| !id.is_empty());
    let mut history = RunHistory::new(history, run_id, conversation_id.as_deref());
    // Append the user message. The caller-supplied prefix is frozen inside
    // `RunHistory`; this turn can only append to or rewrite its own tail.
    // The base system prompt is injected per-request (see
    // [`RunHistory::request_messages`]) and deliberately NOT stored in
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
                    crate::present::text::user_message(
                        &format!("{}\n\n", recovery.preamble),
                        text,
                        all_images,
                    )
                }
                None => crate::present::text::user_message("", text, images),
            };
            history.push(message);
            (
                history::HistoryKind::UserRequest,
                truncate_for_history(text, 260),
            )
        }
        TurnOpening::Resume { summary } => (history::HistoryKind::TurnResumed, summary),
    };
    if let Some(ctx) = hook_ctx(runner, deps, 0, &Usage::default(), run_id) {
        let mut event = history::HistoryEvent::new(&ctx.session.id, &ctx.run.id, 0, kind);
        event.summary = Some(summary);
        append_history_event(&ctx, event).await;
        if let Some(recovery) = resumed {
            let mut event = history::HistoryEvent::new(
                &ctx.session.id,
                &ctx.run.id,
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
    let after_turn_guard = match hook_ctx(runner, deps, 0, &Usage::default(), run_id) {
        Some(ctx) => AfterTurnGuard::new(runner.capabilities.clone(), ctx),
        None => AfterTurnGuard::disarmed(),
    };

    // Capability before_turn: open per-turn resources. An Err — or a panic
    // (treated as a failed start, fail-safe) — aborts the turn cleanly (the
    // run returns the error, and its Error event tells it).
    if let Some(ctx) = hook_ctx(runner, deps, 0, &Usage::default(), run_id) {
        if let Err(BeforeTurnAbort { capability, reason }) =
            runner.capabilities.before_turn(&ctx).await
        {
            let error = RunError::Capability(format!(
                "capability '{capability}' could not start the turn: {reason}"
            ));
            let journal = JournalLine {
                kind: history::HistoryKind::TurnErrored,
                summary: format!("capability '{capability}' could not start: {reason}"),
            };
            return TurnStart::Aborted {
                history,
                after_turn_guard,
                ending: Ending::Failed {
                    error,
                    at: FailedAt::BeforeTurn,
                    journal: Some(journal),
                },
            };
        }
    }

    TurnStart::Started {
        history,
        after_turn_guard,
    }
}
