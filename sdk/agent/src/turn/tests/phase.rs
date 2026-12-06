use crate::AgentEvent;

use crate::turn::Phase;

fn text() -> AgentEvent {
    AgentEvent::TextDelta { data: "a".into() }
}

fn calling(verb: Option<&str>) -> AgentEvent {
    AgentEvent::ToolCalling {
        verb: verb.map(str::to_string),
    }
}

fn start() -> AgentEvent {
    AgentEvent::ToolStart {
        name: "read".into(),
        label: capabilities_core::tool_label("read", &serde_json::json!({})),
        args: serde_json::json!({}),
        call_id: "c1".into(),
    }
}

fn end() -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: "c1".into(),
        result: "{}".into(),
        held: None,
    }
}

/// The labels a turn walks through, one per event (`Reading` before the
/// first): what the live line says, in order.
fn labels(events: &[(AgentEvent, bool)]) -> Vec<String> {
    let mut phase = Phase::Reading;
    let mut out = vec![phase.label().to_owned()];
    for (event, tools_running) in events {
        phase = phase.after(event, *tools_running);
        out.push(phase.label().to_owned());
    }
    out
}

/// A turn that thinks, writes, calls a tool and reads its result, then
/// answers: each phase is the last event that proves it.
#[test]
fn each_event_names_what_the_turn_does_now() {
    let thinking = AgentEvent::ThinkingDelta { data: "t".into() };
    let counted = AgentEvent::ContextUsage {
        used_tokens: 1,
        window_tokens: 2,
        split: crate::ContextSplit::default(),
    };
    assert_eq!(
        labels(&[
            (thinking, false),
            (text(), false),
            (calling(Some("Read")), false),
            (counted, false),
            (start(), false),
            (end(), false),
            (text(), false),
        ]),
        [
            "Reading", "Thinking", "Writing", "Calling", "Working", "Running", "Reading",
            "Writing",
        ]
    );
}

/// A gauge says nothing of what the turn does: a call being written stays
/// one until the response is over, its count at the latest.
#[test]
fn a_gauge_leaves_the_phase_as_it_is() {
    let usage = AgentEvent::UsageUpdate {
        input_tokens: 1,
        output_tokens: 2,
    };
    let phase = Phase::Reading.after(&calling(None), false);
    let phase = phase.after(&usage, false);
    assert_eq!(phase.label(), "Calling");
    let phase = phase.after(
        &AgentEvent::ContextUsage {
            used_tokens: 1,
            window_tokens: 2,
            split: crate::ContextSplit::default(),
        },
        false,
    );
    assert_eq!(phase, Phase::Working);
}

/// A call that ends while another still runs leaves the turn running; the
/// last one hands the result back to the model.
#[test]
fn the_result_is_read_once_no_call_runs() {
    assert_eq!(Phase::Running.after(&end(), true), Phase::Running);
    assert_eq!(Phase::Running.after(&end(), false), Phase::Reading);
}

/// The run sends its request again after a rejected draft, a thought cut
/// off and a compaction inside the turn: the engine reads it first.
#[test]
fn a_request_sent_again_is_read_again() {
    let again = [
        AgentEvent::DraftRejected {
            capability: "grounding".into(),
            reason: "no".into(),
            draft_solid_bytes: None,
        },
        AgentEvent::ThinkingCut {
            thought: 2,
            limit: 1,
        },
        AgentEvent::ThinkingRepeat {
            thought: 2,
            looped: 1,
        },
        AgentEvent::Compacted {
            before: 4,
            after: 2,
            in_turn: true,
            summary: None,
        },
    ];
    for event in &again {
        assert_eq!(
            Phase::Writing.after(event, false),
            Phase::Reading,
            "{event:?}"
        );
    }
    assert_eq!(
        Phase::Reading.after(&AgentEvent::Compacting, false).label(),
        "Compacting"
    );
}

/// Only a call to one of lulu's own tools has a pending row: one it cannot
/// name is still `Calling` on the live line, and has none.
#[test]
fn only_a_named_call_has_a_pending_row() {
    let named = Phase::Reading.after(&calling(Some("Edit")), false);
    assert_eq!(named.pending_call().map(|(verb, _)| verb), Some("Edit"));
    let unnamed = Phase::Reading.after(&calling(None), false);
    assert_eq!(unnamed.label(), "Calling");
    assert!(unnamed.pending_call().is_none());
    assert!(Phase::Running.pending_call().is_none());
}

/// Whitespace alone shows nothing: between paragraphs an answer is still
/// `Writing`, but after a thought or the read it proves no text is being
/// written (a model sends a blank line before its call).
#[test]
fn whitespace_alone_is_not_writing() {
    let blank = AgentEvent::TextDelta {
        data: "\n\n".into(),
    };
    assert_eq!(Phase::Writing.after(&blank, false), Phase::Writing);
    assert_eq!(Phase::Thinking.after(&blank, false), Phase::Working);
    assert_eq!(Phase::Reading.after(&blank, false), Phase::Working);
}

/// A new word starts a fresh sweep of the light; the same word, such as a
/// second call being written, carries the sweep on (§7).
#[test]
fn only_a_new_word_restarts_the_light() {
    let mut turn = crate::turn::Transcript::new();
    let past = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(5))
        .unwrap();
    turn.live.phase = Phase::Calling {
        verb: None,
        since: past,
    };
    turn.live.phase_at = past;
    turn.set_phase(Phase::Reading.after(&calling(Some("Edit")), false));
    assert_eq!(turn.live.phase_at, past, "still Calling");
    turn.set_phase(Phase::Running);
    assert!(turn.live.phase_at > past, "a new word");
}

fn hook(label: Option<&str>) -> AgentEvent {
    AgentEvent::HookRunning {
        label: label.map(str::to_owned),
    }
}

/// A hook that runs past 300 ms gives the live line its own word until it
/// ends, whatever else the turn says meanwhile; its end puts back what it
/// interrupted, as the turn moved on under it.
#[test]
fn a_slow_hooks_word_is_the_phase_until_the_hook_ends() {
    let running = Phase::Running;
    let word = running.after(&hook(Some("Checking the call")), true);
    assert_eq!(word.label(), "Checking the call");

    // Output from the call changes nothing of the word.
    let progress = AgentEvent::ToolProgress {
        call_id: "c1".into(),
        chunk: "x\n".into(),
        spent: false,
    };
    let word = word.after(&progress, true);
    assert_eq!(word.label(), "Checking the call");
    // The turn moving on is kept for when the hook ends.
    let word = word.after(&end(), false);
    assert_eq!(word.label(), "Checking the call");
    assert_eq!(word.after(&hook(None), false), Phase::Reading);

    // A second word replaces the first and still resumes the first phase.
    let twice = Phase::Reading
        .after(&hook(Some("one")), false)
        .after(&hook(Some("two")), false);
    assert_eq!(twice.label(), "two");
    assert_eq!(twice.after(&hook(None), false), Phase::Reading);

    // An end with no word shown leaves the phase as it is.
    assert_eq!(Phase::Writing.after(&hook(None), false), Phase::Writing);
}

/// A run stopped while a hook ran says no end of the hook: the stop (or the
/// turn going idle) takes the word away, so it never stays on the live line.
#[test]
fn a_stop_or_the_end_of_the_turn_takes_a_hooks_word_away() {
    for ending in [
        AgentEvent::Error {
            source: crate::AgentErrorSource::Cancel,
            message: "Cancelled".to_string(),
        },
        AgentEvent::TurnIdle,
    ] {
        let word = Phase::Running.after(&hook(Some("Checking the call")), true);
        let after = word.after(&ending, false);
        assert_eq!(after, Phase::Working, "{ending:?}");
    }
}
