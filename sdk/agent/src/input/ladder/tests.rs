//! The esc ladder in the spec's order, and the one meaning of enter on an empty input.

use super::*;

/// Every rung, in the spec's order: each is reached only when the ones
/// before it are not on screen.
#[test]
fn esc_walks_the_ladder_in_the_specs_order() {
    let mut on = Escape {
        detail: true,
        surface: true,
        approval: true,
        confirmation: true,
        shell: true,
        aside: true,
        command: true,
        running: true,
        typed: true,
    };
    let mut seen = Vec::new();
    for step in [
        |on: &mut Escape| on.detail = false,
        |on: &mut Escape| on.surface = false,
        |on: &mut Escape| on.approval = false,
        |on: &mut Escape| on.confirmation = false,
        |on: &mut Escape| on.shell = false,
        |on: &mut Escape| on.aside = false,
        |on: &mut Escape| on.command = false,
        |on: &mut Escape| on.running = false,
        |on: &mut Escape| on.typed = false,
    ] {
        seen.push(escape(on));
        step(&mut on);
    }
    seen.push(escape(on));
    assert_eq!(
        seen,
        [
            Rung::Detail,
            Rung::Surface,
            Rung::Deny,
            Rung::Keep,
            Rung::Shell,
            Rung::Aside,
            Rung::StopCommand,
            Rung::Stop,
            Rung::Clear,
            Rung::Nothing,
        ]
    );
}

/// A question is answered before the cards close, and the cards close
/// before the turn stops: one `esc` never cancels a turn by accident.
#[test]
fn a_card_closes_before_the_turn_stops() {
    let running = Escape {
        running: true,
        typed: true,
        ..Escape::default()
    };
    assert_eq!(escape(running), Rung::Stop);
    assert_eq!(
        escape(Escape {
            shell: true,
            ..running
        }),
        Rung::Shell
    );
    assert_eq!(
        escape(Escape {
            aside: true,
            ..running
        }),
        Rung::Aside
    );
    assert_eq!(
        escape(Escape {
            approval: true,
            shell: true,
            ..running
        }),
        Rung::Deny
    );
}

/// A command stops before the turn does, whichever of them was started
/// first: the turn goes on until the next press.
#[test]
fn a_command_stops_before_the_turn() {
    let both = Escape {
        command: true,
        running: true,
        ..Escape::default()
    };
    assert_eq!(escape(both), Rung::StopCommand);
    assert_eq!(
        escape(Escape {
            command: false,
            ..both
        }),
        Rung::Stop
    );
    assert_eq!(
        escape(Escape {
            command: true,
            ..Escape::default()
        }),
        Rung::StopCommand,
        "between turns too"
    );
    assert_eq!(
        escape(Escape {
            shell: true,
            ..both
        }),
        Rung::Shell,
        "a card closes before a command stops"
    );
}

/// On a canvas: a span marked on the timeline goes first, then the detail
/// view closes, then the choice is
/// cleared, then the conversation's ladder answers (a question, a turn
/// that runs), and only then is the canvas left. Typed text is never
/// cleared from it.
#[test]
fn a_canvas_closes_its_detail_then_its_choice_then_the_turn_then_leaves() {
    let running = Escape {
        running: true,
        typed: true,
        ..Escape::default()
    };
    let mut on = Canvas {
        marked: true,
        detail: true,
        chosen: true,
        conversation: Escape {
            approval: true,
            ..running
        },
    };
    assert_eq!(canvas(on), CanvasRung::Unmark);
    on.marked = false;
    assert_eq!(canvas(on), CanvasRung::Detail);
    on.detail = false;
    assert_eq!(canvas(on), CanvasRung::Unchoose);
    on.chosen = false;
    assert_eq!(canvas(on), CanvasRung::Conversation(Rung::Deny));
    on.conversation.approval = false;
    assert_eq!(canvas(on), CanvasRung::Conversation(Rung::Stop));
    on.conversation.running = false;
    assert_eq!(canvas(on), CanvasRung::Leave, "typed text stays");
    // The conversation's detail view is the canvas's own.
    assert_eq!(
        canvas(Canvas {
            conversation: Escape {
                detail: true,
                ..Escape::default()
            },
            ..Canvas::default()
        }),
        CanvasRung::Leave
    );
    assert_eq!(
        canvas(Canvas {
            conversation: Escape {
                surface: true,
                ..Escape::default()
            },
            ..Canvas::default()
        }),
        CanvasRung::Conversation(Rung::Surface)
    );
}

#[test]
fn enter_on_an_empty_input_has_one_meaning_at_a_time() {
    let all = Enter {
        shell: true,
        answered: true,
        running: false,
        redo: Some(Redo::Resume),
    };
    assert_eq!(enter(all), EnterAction::SaveRun);
    let all = Enter {
        shell: false,
        ..all
    };
    assert_eq!(enter(all), EnterAction::KeepAnswer);
    let all = Enter {
        answered: false,
        ..all
    };
    assert_eq!(enter(all), EnterAction::Redo(Redo::Resume));
    assert_eq!(
        enter(Enter {
            running: true,
            ..all
        }),
        EnterAction::Nothing,
        "a turn is not resumed while it runs"
    );
    assert_eq!(enter(Enter::default()), EnterAction::Nothing);
}
