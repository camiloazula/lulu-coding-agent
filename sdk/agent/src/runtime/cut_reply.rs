//! A reply that was cut while the model was writing a tool call (#889): keep
//! the calls that arrived whole, never send the cut one again.
//!
//! Four things end a reply in the middle of a call, and the run reads them one
//! way. The server says the reply hit its length limit (`Done` with
//! `MaxTokens`, calls begun and not finished); the connection drops with no
//! reason (`Truncated`); the stream goes silent past the watchdog's budget
//! ([`super::stream_watch`], or the transport's own idle timeout); the call's
//! arguments loop ([`super::args_repeat`]). In each, the calls whose arguments
//! parse as a JSON object, name a tool the run has and pass that tool's
//! argument check (the model finished writing them) are kept and run, as in
//! any reply. The rest are dropped and never get a result. The model is told,
//! in a note after the results ([`crate::NudgeKind::CallCut`]), that its last
//! call was cut off and none of it arrived, because sending the same request
//! again gets the same reply: the 2026-12-08 session resent a 38,321-token
//! request after a cut and the model wrote almost the same 40,960 tokens.
//!
//! The one case the identical resend stays is a dropped connection with no
//! whole call to keep: nothing in the request caused it, so it is sent again,
//! once (`TRUNCATED_RESEND_LIMIT`). The server's own broken-call error
//! (`BrokenCall`) is read as before (`quoted_call`).
//!
//! A second cut in a row ([`super::CUT_REPLY_LIMIT`]) ends the turn
//! incomplete, with the results of the calls that ran kept.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::time::Duration;

use model::StopReason;

use super::ending::{Ending, LoopStep};
use super::finish::log_incomplete;
use super::incomplete::{IncompleteReason, TurnIncomplete};
use super::open_run::OpenRun;
use super::quoted_call::names_a_real_tool;
use super::reply::Reply;
use super::request::build_assistant_message;
use super::stream::{call_by_id, StreamOutcome, StreamStop, StreamedCall};
use super::stream_break::StreamBreak;
use super::tool_dispatch::resolve_tool_name;
use super::turn_history::backfill_placeholder;
use super::{AgentError, Deps, CUT_REPLY_LIMIT};

/// Why the run itself stopped a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RunCut {
    /// No output for `waited`: the watchdog's budget ran out, or the transport
    /// timed out waiting for bytes. `output_started` says whether the model
    /// had written anything yet.
    Silent {
        waited: Duration,
        output_started: bool,
    },
    /// The arguments of call `id` ended in one unit said `copies` times
    /// running, `bytes` of it ([`super::args_repeat`]).
    ArgsLoop {
        id: String,
        copies: usize,
        bytes: usize,
    },
}

/// How a reply was cut while a call was being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CutKind {
    /// The server stopped it at the length limit.
    Length,
    /// The connection dropped; no reason given.
    Dropped,
    /// The stream was silent for `waited`.
    Silent { waited: Duration },
    /// The arguments of call `id` looped.
    Looped { id: String },
}

impl CutKind {
    /// How the reply that ended with `result`, `stop` and the run's own
    /// `run_stop` was cut, if it was. `has_calls`: the reply had begun at least one call (a reply
    /// cut at the length limit with only text is a continuation, not this).
    /// The server's broken-call error is not a cut here.
    pub(super) fn of(
        result: &Result<(), AgentError>,
        stop: Option<&StopReason>,
        run_stop: Option<&StreamStop>,
        has_calls: bool,
    ) -> Option<Self> {
        match run_stop {
            Some(StreamStop::Cut(RunCut::Silent { waited, .. })) => {
                return Some(Self::Silent { waited: *waited });
            }
            Some(StreamStop::Cut(RunCut::ArgsLoop { id, .. })) => {
                return Some(Self::Looped { id: id.clone() })
            }
            Some(
                StreamStop::ThinkingTooLong { .. }
                | StreamStop::ThinkingRepeated { .. }
                | StreamStop::TextRepeated { .. },
            )
            | None => {}
        }
        match result {
            Err(AgentError::Model(model::ModelError::Stream {
                kind: model::StreamErrorKind::Truncated,
                ..
            })) => Some(Self::Dropped),
            Ok(()) if has_calls && stop == Some(&StopReason::MaxTokens) => Some(Self::Length),
            _ => None,
        }
    }

    /// The reason a turn that ends on this cut gives.
    pub(super) fn reason(&self) -> IncompleteReason {
        match self {
            Self::Length => IncompleteReason::MaxTokens,
            Self::Dropped => IncompleteReason::Truncated,
            Self::Silent { .. } | Self::Looped { .. } => IncompleteReason::CutOff,
        }
    }

    /// What the model is told: how its last reply was cut, what ran (`ran`
    /// calls arrived whole), whether a call it was writing (`dropped`, the
    /// tool names) was lost, and what to do. `looped` names the tool whose
    /// arguments looped.
    pub(super) fn note(&self, ran: usize, dropped: &[String], looped: Option<&str>) -> String {
        let head = match self {
            Self::Length => "Your last reply was cut off at the length limit".to_string(),
            Self::Dropped => "The connection broke while your last reply was being written".into(),
            Self::Silent { waited } => format!(
                "Lulu stopped your last reply after {} s with nothing coming from the model",
                waited.as_secs()
            ),
            Self::Looped { .. } => format!(
                "Lulu stopped your last reply: the arguments of your `{}` call were repeating \
                 the same text over and over",
                looped.unwrap_or("tool")
            ),
        };
        let lost = !dropped.is_empty();
        let when = match (lost, self) {
            (false, _) => "",
            (true, Self::Looped { .. }) => ", and none of that call arrived",
            (true, Self::Dropped) => ", and the tool call it was writing did not arrive",
            (true, _) => " while it was writing a tool call, and none of that call arrived",
        };
        let outcome = match (ran, lost) {
            (0, true) => " Nothing ran.",
            (0, false) => "",
            (_, true) => " The calls before it ran: their results are above.",
            (_, false) => " The calls that arrived ran: their results are above.",
        };
        let ask = match (self, lost, ran) {
            (Self::Length, true, _) => {
                " Make that call again if you still need it, and keep it short."
            }
            (Self::Dropped, true, _) => " Make that call again if you still need it.",
            (Self::Silent { .. }, true, _) => {
                " Make that call again if you still need it, in smaller steps."
            }
            (Self::Looped { .. }, true, _) => {
                " Make that call again if you still need it, and write it out once, without \
                 repeating."
            }
            (_, false, 0) => " Go on from where you stopped, and keep it short.",
            (_, false, _) => " Go on from there.",
        };
        format!("{head}{when}.{outcome}{ask}")
    }
}

/// What the trace keeps of a reply the run cut, or that hit the length
/// limit with calls begun: the calls delivered and why it ended. `None`
/// for a stream that ended any other way (a broken one is held by
/// [`StreamBreak::of`]).
pub(super) fn held_cut(stream: &StreamOutcome) -> Option<StreamBreak> {
    let (code, message) = match (&stream.stop, &stream.result) {
        (Some(StreamStop::Cut(RunCut::Silent { waited, output_started })), _) => (
            "silent",
            format!(
                "no output from the stream for {} s{}; the run stopped waiting",
                waited.as_secs(),
                if *output_started {
                    ""
                } else {
                    " (before its first output)"
                }
            ),
        ),
        (Some(StreamStop::Cut(RunCut::ArgsLoop { copies, bytes, .. })), _) => (
            "args_loop",
            format!("a call's arguments repeated one unit {copies} times over {bytes} bytes; the run stopped it"),
        ),
        (
            None
            | Some(
                StreamStop::ThinkingTooLong { .. }
                | StreamStop::ThinkingRepeated { .. }
                | StreamStop::TextRepeated { .. },
            ),
            Ok(()),
        ) if stream.last_stop == Some(StopReason::MaxTokens) && !stream.calls.is_empty() =>
        {
            (
                "length",
                "the reply hit the length limit while a tool call was being written".to_string(),
            )
        }
        _ => return None,
    };
    Some(StreamBreak::held(Some(code), &message, &stream.calls))
}

/// Whether `call` arrived whole: it names a tool the run has, its
/// arguments are a JSON object that tool accepts (an empty argument text
/// is one only when the stream ended the call), and it is not the call
/// whose arguments looped (`looped`).
pub(super) fn is_whole_call<D: Deps>(
    run: &OpenRun<'_, D>,
    call: &StreamedCall,
    looped: Option<&str>,
) -> bool {
    if looped == Some(call.id.as_str()) {
        return false;
    }
    if !names_a_real_tool(run, &call.name) {
        return false;
    }
    let value = if call.args.trim().is_empty() {
        if !call.ended {
            return false;
        }
        serde_json::Value::Object(serde_json::Map::new())
    } else {
        match serde_json::from_str::<serde_json::Value>(&call.args) {
            Ok(value) if value.is_object() => value,
            _ => return false,
        }
    };
    let name = resolve_tool_name(run.runner, &call.name);
    run.runner
        .tools
        .iter()
        .find(|tool| tool.def.name == name)
        .is_none_or(|tool| tool.check_args(&value).is_ok())
}

/// Split the calls of a cut reply into the ones that arrived whole (their
/// ids) and the ones that did not (their tool names, in order).
pub(super) fn split_whole_calls<D: Deps>(
    run: &OpenRun<'_, D>,
    calls: &[StreamedCall],
    looped: Option<&str>,
) -> (HashSet<String>, Vec<String>) {
    let mut whole = HashSet::new();
    let mut lost = Vec::new();
    for call in calls {
        if is_whole_call(run, call, looped) {
            whole.insert(call.id.clone());
        } else {
            lost.push(call.name.clone());
        }
    }
    (whole, lost)
}

/// What a cut with whole calls to run comes to once they have run: the turn
/// ends incomplete on `ending` when the cuts are `spent`, or the model is
/// told `note`.
pub(super) struct CutEnding {
    pub(super) ending: TurnIncomplete,
    pub(super) note: String,
    pub(super) spent: bool,
}

/// The reply was cut while a call was being written (the length
/// limit, a connection that dropped, a silent stream, a call whose
/// arguments looped): the calls that arrived whole are kept and
/// the rest never ran. The same request is never sent again for
/// it, since it would be cut the same way (`cut_reply`).
pub(super) async fn settle_cut<D: Deps>(
    run: &mut OpenRun<'_, D>,
    mut reply: Reply,
) -> ControlFlow<LoopStep, Reply> {
    match reply.cut_kind() {
        // Only a request that ended uncut starts the count again: a
        // broken-call error or a retry after an overflow is not one.
        None if reply.result.is_ok() => run.state.budgets.reset_cuts(),
        None => {}
        Some(kind) => {
            let looped = match &kind {
                CutKind::Looped { id } => Some(id.clone()),
                _ => None,
            };
            let (whole, lost) = split_whole_calls(run, &reply.calls, looped.as_deref());
            // A connection that dropped with nothing whole to keep is
            // not the model's doing: the request is sent again, once
            // (`settle_truncated`, the next stage).
            if kind != CutKind::Dropped || !whole.is_empty() {
                let reason = run.state.budgets.count_cut(kind.reason());
                let spent = run.state.budgets.cuts_in_a_row >= CUT_REPLY_LIMIT;
                let looped_tool = looped
                    .as_ref()
                    .and_then(|id| call_by_id(&reply.calls, id))
                    .map(|call| call.name.as_str());
                let note = kind.note(whole.len(), &lost, looped_tool);
                tracing::warn!(
                    run_id = %run.state.run_id,
                    step = run.state.iteration,
                    kept = whole.len(),
                    dropped = %lost.join(", "),
                    cut = ?kind,
                    "the reply was cut while a tool call was being written; going on without that call"
                );
                reply.calls.retain(|call| whole.contains(&call.id));
                reply.result = Ok(());
                let ending = TurnIncomplete {
                    reason,
                    promised: lost.join(", "),
                    recovery_spent: run.state.recovering,
                };
                if reply.calls.is_empty() {
                    // Nothing to run: what it wrote stays, with no
                    // call, and it is told.
                    run.history
                        .push(build_assistant_message(reply.thinking, reply.text, &[]));
                    backfill_placeholder(&mut run.history);
                    if spent {
                        return ControlFlow::Break(LoopStep::End(Ending::Incomplete(
                            log_incomplete(run, ending),
                        )));
                    }
                    // The next request is this one's again, told.
                    run.state.request.tool_choice = run.state.request.last_tool_choice;
                    run.state.request.once_ceiling = run.state.request.last_once_ceiling;
                    super::finish::nudge(run, crate::NudgeKind::CallCut, note).await;
                    return ControlFlow::Break(LoopStep::Again);
                }
                reply.cut_ending = Some(CutEnding {
                    ending,
                    note,
                    spent,
                });
            }
        }
    }
    ControlFlow::Continue(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dropped_stream() -> Result<(), AgentError> {
        Err(AgentError::Model(model::ModelError::stream(
            model::StreamErrorKind::Truncated,
            "broke",
            false,
        )))
    }

    #[test]
    fn each_way_a_reply_is_cut_has_its_kind() {
        let silent = StreamStop::Cut(RunCut::Silent {
            waited: Duration::from_secs(180),
            output_started: true,
        });
        let looped = StreamStop::Cut(RunCut::ArgsLoop {
            id: "c1".into(),
            copies: 9,
            bytes: 600,
        });
        let of = |result: &Result<(), AgentError>, stop, cut, calls| {
            CutKind::of(result, stop, cut, calls)
        };
        assert_eq!(
            of(&Ok(()), Some(&StopReason::MaxTokens), None, true),
            Some(CutKind::Length)
        );
        assert_eq!(
            of(&Ok(()), Some(&StopReason::MaxTokens), None, false),
            None,
            "a length cut with no call is a continuation"
        );
        assert_eq!(
            of(&Ok(()), Some(&StopReason::ToolUse), None, true),
            None,
            "an ordinary call"
        );
        assert_eq!(
            of(&dropped_stream(), None, None, true),
            Some(CutKind::Dropped)
        );
        assert_eq!(
            of(&Ok(()), None, Some(&silent), true),
            Some(CutKind::Silent {
                waited: Duration::from_secs(180)
            })
        );
        assert_eq!(
            of(&Ok(()), None, Some(&looped), true),
            Some(CutKind::Looped { id: "c1".into() })
        );
        let broken = Err(AgentError::Model(model::ModelError::stream(
            model::StreamErrorKind::BrokenCall,
            "bad call",
            true,
        )));
        assert_eq!(
            of(&broken, None, None, true),
            None,
            "the server's own error is read as before"
        );
    }

    #[test]
    fn a_cut_ends_a_turn_with_the_reason_that_names_it() {
        assert_eq!(CutKind::Length.reason(), IncompleteReason::MaxTokens);
        assert_eq!(CutKind::Dropped.reason(), IncompleteReason::Truncated);
        let silent = CutKind::Silent {
            waited: Duration::from_secs(1),
        };
        assert_eq!(silent.reason(), IncompleteReason::CutOff);
        assert_eq!(
            CutKind::Looped { id: "c".into() }.reason(),
            IncompleteReason::CutOff
        );
    }

    /// The words the model reads, pinned (and quoted in
    /// `docs/design/weak-model-guards.md`).
    #[test]
    fn the_notes_say_what_ran_and_what_did_not_arrive() {
        let call = vec!["bash".to_string()];
        assert_eq!(
            CutKind::Length.note(2, &call, None),
            "Your last reply was cut off at the length limit while it was writing a tool call, \
             and none of that call arrived. The calls before it ran: their results are above. \
             Make that call again if you still need it, and keep it short."
        );
        assert_eq!(
            CutKind::Length.note(0, &call, None),
            "Your last reply was cut off at the length limit while it was writing a tool call, \
             and none of that call arrived. Nothing ran. Make that call again if you still need \
             it, and keep it short."
        );
        assert_eq!(
            CutKind::Length.note(2, &[], None),
            "Your last reply was cut off at the length limit. The calls that arrived ran: their \
             results are above. Go on from there."
        );
        assert_eq!(
            CutKind::Dropped.note(1, &call, None),
            "The connection broke while your last reply was being written, and the tool call it \
             was writing did not arrive. The calls before it ran: their results are above. Make \
             that call again if you still need it."
        );
        let silent = CutKind::Silent {
            waited: Duration::from_secs(180),
        };
        assert_eq!(
            silent.note(2, &call, None),
            "Lulu stopped your last reply after 180 s with nothing coming from the model while \
             it was writing a tool call, and none of that call arrived. The calls before it \
             ran: their results are above. Make that call again if you still need it, in \
             smaller steps."
        );
        assert_eq!(
            silent.note(0, &[], None),
            "Lulu stopped your last reply after 180 s with nothing coming from the model. Go on \
             from where you stopped, and keep it short."
        );
        assert_eq!(
            CutKind::Looped { id: "c".into() }.note(1, &call, Some("bash")),
            "Lulu stopped your last reply: the arguments of your `bash` call were repeating the \
             same text over and over, and none of that call arrived. The calls before it ran: \
             their results are above. Make that call again if you still need it, and write it \
             out once, without repeating."
        );
    }
}
