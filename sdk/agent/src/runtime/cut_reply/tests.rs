//! A reply cut mid tool call: each way's kind, the reason a turn ends with, and the notes.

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
    let of =
        |result: &Result<(), AgentError>, stop, cut, calls| CutKind::of(result, stop, cut, calls);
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
