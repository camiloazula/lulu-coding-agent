//! An incomplete turn's notice: its title, reasons and spellings, the promise, the summary.

use super::*;

/// One line of a message that may run to several: the first non-blank
/// one, trimmed, and nothing for a blank message.
#[test]
fn first_line_is_the_first_non_blank_line_trimmed() {
    assert_eq!(
        first_line("\n  \n  Grounding: no read of x.rs  \nmore"),
        "Grounding: no read of x.rs"
    );
    assert_eq!(first_line("one"), "one");
    assert_eq!(first_line(" \n\t\n"), "");
}

/// The title is the one home of the problem's words: every notice starts
/// with it, and the second strike has its own.
#[test]
fn every_notice_starts_with_its_title() {
    for reason in IncompleteReason::ALL {
        for recovery_spent in [false, true] {
            let ending = TurnIncomplete {
                reason,
                promised: "Let me look:".to_string(),
                recovery_spent,
            };
            let notice = ending.notice();
            assert!(
                notice.starts_with(&format!("{}: ", ending.title())),
                "{notice}"
            );
        }
    }
    let ending = |recovery_spent| TurnIncomplete {
        reason: IncompleteReason::Stalled,
        promised: String::new(),
        recovery_spent,
    };
    assert_eq!(ending(false).title(), "Stopped before finishing");
    assert_eq!(ending(true).title(), "Stopped again before finishing");
}

#[test]
fn every_reason_has_its_own_spelling() {
    let spellings: Vec<_> = IncompleteReason::ALL
        .iter()
        .map(|reason| reason.as_str())
        .collect();
    assert_eq!(
        spellings,
        [
            "stalled",
            "max_tokens",
            "truncated",
            "iteration_cap",
            "repeat_loop",
            "cut_off",
            "thinking_stopped"
        ]
    );
    for reason in IncompleteReason::ALL {
        assert_eq!(
            serde_json::to_value(reason).expect("reasons serialize"),
            serde_json::json!(reason.as_str())
        );
    }
}

#[test]
fn the_notice_names_what_was_promised() {
    assert_eq!(
        IncompleteReason::Stalled.notice("Let me read the remaining crates:"),
        "Stopped before finishing: it said \"Let me read the remaining crates:\" but \
         made no tool call. Send a message to try again."
    );
    assert_eq!(
        IncompleteReason::Stalled.notice(""),
        "Stopped before finishing: it said it would act but made no tool call. \
         Send a message to try again."
    );
    assert_eq!(
        IncompleteReason::Truncated.notice("read"),
        "Stopped before finishing: the stream broke twice while it was calling `read`. \
         Send a message to try again."
    );
    assert!(IncompleteReason::Truncated
        .notice(" ")
        .contains("the stream broke twice during a tool call"));
    assert!(IncompleteReason::MaxTokens
        .notice("")
        .contains("cut off at the length limit"));
}

/// A turn that ran out of steps, or of calls the guards would let it make,
/// says what happened and that its report is above.
#[test]
fn a_turn_that_ran_out_says_its_report_is_above() {
    assert!(IncompleteReason::IterationCap.has_report());
    assert!(IncompleteReason::RepeatLoop.has_report());
    assert!(!IncompleteReason::Stalled.has_report());
    assert_eq!(
        IncompleteReason::IterationCap.notice("100"),
        "Stopped before finishing: it used up its 100 steps for one turn. What it found \
         so far is above; send a message to go on."
    );
    assert!(IncompleteReason::RepeatLoop
        .notice("")
        .contains("refused as repeats"));
    let capped = TurnIncomplete {
        reason: IncompleteReason::IterationCap,
        promised: "100".into(),
        recovery_spent: false,
    };
    assert_eq!(capped.summary(), "iteration_cap: 100");
}

#[test]
fn the_summary_leaves_out_an_empty_promise() {
    let stalled = TurnIncomplete {
        reason: IncompleteReason::Stalled,
        promised: "Let me read:".into(),
        recovery_spent: false,
    };
    assert_eq!(stalled.summary(), "stalled: Let me read:");
    assert_eq!(
        stalled.notice(),
        IncompleteReason::Stalled.notice("Let me read:")
    );
    let cut = TurnIncomplete {
        reason: IncompleteReason::MaxTokens,
        promised: String::new(),
        recovery_spent: false,
    };
    assert_eq!(cut.summary(), "max_tokens");
}

#[test]
fn a_reply_lulu_stopped_twice_says_so() {
    let cut = IncompleteReason::CutOff;
    assert!(!cut.has_report());
    assert!(
        cut.detail("")
            .starts_with("the reply was cut off twice in a row"),
        "{}",
        cut.detail("")
    );
}

#[test]
fn every_reason_parses_back_from_its_spelling() {
    for reason in IncompleteReason::ALL {
        assert_eq!(IncompleteReason::parse(reason.as_str()), Some(reason));
    }
    assert_eq!(IncompleteReason::parse("stalled: x"), None);
}

#[test]
fn the_second_strike_says_plainly_what_to_do_next() {
    let again = TurnIncomplete {
        reason: IncompleteReason::Stalled,
        promised: "Let me read the rest:".into(),
        recovery_spent: true,
    };
    assert_eq!(
        again.notice(),
        "Stopped again before finishing: it said \"Let me read the rest:\" but made no \
         tool call. Lulu will not resume this on its own: /retry to run the question \
         again from scratch, rephrase it, or switch to a stronger model."
    );
    assert_eq!(
        again.summary(),
        "stalled: Let me read the rest:",
        "the journal summary is the same on either strike"
    );
}

#[test]
fn the_promise_is_the_last_line_cut_short() {
    assert_eq!(
        promised_action("I looked.\n\n  Let me read the rest:  \n\n"),
        "Let me read the rest:"
    );
    assert_eq!(promised_action(""), "");
    let long = "x".repeat(PROMISE_MAX_CHARS + 5);
    let promised = promised_action(&long);
    assert_eq!(promised.chars().count(), PROMISE_MAX_CHARS + 1);
    assert!(promised.ends_with('…'));
}
