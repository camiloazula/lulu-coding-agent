//! What `esc` and `enter` do, in the order the design gives them (design spec
//! §6.2, §9.10, §9.17, §9.18), for every frontend that has a window or a
//! terminal to hold more than one of these at once.
//!
//! A frontend says what is on screen ([`Escape`], [`Enter`]) and is told the
//! one thing the key does. The rungs of the ladder are the spec's:
//!
//! 1. close what is open over the conversation (the detail view first, then
//!    a sheet, a picker, a popover or a list: one level at a time);
//! 2. answer an open question with its safe choice
//!    ([`crate::question::Choice::SAFE`]);
//! 3. leave the shell card's runs out of the conversation, then close the
//!    aside card (the turn goes on);
//! 4. stop the `!cmd` runs going (the turn goes on: a command is smaller than
//!    a turn, so one press never loses a turn by accident, and the next press
//!    stops the turn);
//! 5. stop the running turn (the typed text stays);
//! 6. clear the typed text, on the second press in a row;
//! 7. nothing.
//!
//! A canvas drawn in the conversation's place (the window's Trace view)
//! walks a short ladder over this one while it has the keyboard
//! ([`canvas`]): its detail view, then its choice, then this ladder (never
//! its last rung, the typed text), then back to the conversation.
//!
//! `enter` on an empty input has one meaning at a time: the shell card's runs
//! are saved before the aside's answer is kept, and that before a problem
//! state is answered by its way forward.

use crate::turn::Redo;

/// What a message that only resumes an unfinished turn says. Any message
/// resumes it, but only a message that continues the old one (this word,
/// among a few) requires a tool call on the first request.
pub const RESUME_MESSAGE: &str = "continue";

/// What is on screen that `esc` could answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Escape {
    /// A detail view covers the conversation.
    pub detail: bool,
    /// Something else open over the conversation that `esc` closes a level of:
    /// a sheet, a picker, a popover, the command list.
    pub surface: bool,
    /// An approval waits for its answer.
    pub approval: bool,
    /// A confirmation of a destructive action waits.
    pub confirmation: bool,
    /// The shell card is up.
    pub shell: bool,
    /// The aside card is open.
    pub aside: bool,
    /// A `!cmd` run is going.
    pub command: bool,
    /// A turn runs.
    pub running: bool,
    /// The input holds text or an attachment.
    pub typed: bool,
}

/// The one thing `esc` does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rung {
    /// Close the detail view (or its search field).
    Detail,
    /// Close the next level of what is open over the conversation.
    Surface,
    /// Answer the open approval with its safe choice, a deny.
    Deny,
    /// Answer the open confirmation with its safe choice, keep.
    Keep,
    /// Leave the shell card's runs out of the conversation. The turn goes on.
    Shell,
    /// Close the aside card. The turn goes on.
    Aside,
    /// Stop the `!cmd` runs going. The turn goes on.
    StopCommand,
    /// Stop the running turn. The typed text stays.
    Stop,
    /// Clear the input, on the second press in a row; the first arms it.
    Clear,
    /// Nothing.
    Nothing,
}

/// The first rung of the ladder that applies.
#[must_use]
pub const fn escape(on: Escape) -> Rung {
    if on.detail {
        Rung::Detail
    } else if on.surface {
        Rung::Surface
    } else if on.approval {
        Rung::Deny
    } else if on.confirmation {
        Rung::Keep
    } else if on.shell {
        Rung::Shell
    } else if on.aside {
        Rung::Aside
    } else if on.command {
        Rung::StopCommand
    } else if on.running {
        Rung::Stop
    } else if on.typed {
        Rung::Clear
    } else {
        Rung::Nothing
    }
}

/// What is on screen that `esc` could answer while a canvas drawn in the
/// conversation's place has the keyboard (the window's Trace view): a span
/// marked on its timeline, its detail view, the node chosen on it, and the
/// conversation under it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Canvas {
    /// A span is marked on its timeline.
    pub marked: bool,
    /// The detail view is open beside it, on what was chosen.
    pub detail: bool,
    /// A node (or a turn) is chosen on it.
    pub chosen: bool,
    /// The conversation's own ladder, as the input would walk it; its
    /// detail view and its typed text are not the canvas's to answer.
    pub conversation: Escape,
}

/// The one thing `esc` does on a canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasRung {
    /// Clear the span marked on the timeline.
    Unmark,
    /// Close the detail view; the keyboard stays on the canvas.
    Detail,
    /// Clear the choice.
    Unchoose,
    /// The conversation's ladder: close what is over it, answer a question
    /// with its safe choice, stop a command or the turn.
    Conversation(Rung),
    /// Leave the canvas for the conversation.
    Leave,
}

/// The first rung of a canvas's ladder that applies: the span marked, the
/// detail view, then the choice, then whatever the conversation's ladder
/// would do first (a running turn stops before the canvas is left; typed
/// text is never cleared from it), then leaving the canvas.
#[must_use]
pub const fn canvas(on: Canvas) -> CanvasRung {
    if on.marked {
        return CanvasRung::Unmark;
    }
    if on.detail {
        return CanvasRung::Detail;
    }
    if on.chosen {
        return CanvasRung::Unchoose;
    }
    match escape(Escape {
        detail: false,
        typed: false,
        ..on.conversation
    }) {
        Rung::Nothing => CanvasRung::Leave,
        rung => CanvasRung::Conversation(rung),
    }
}

/// What is on screen that `enter` on an empty input could answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Enter {
    /// The shell card is up.
    pub shell: bool,
    /// The aside card holds its answer.
    pub answered: bool,
    /// A turn runs.
    pub running: bool,
    /// The way forward the last problem offers.
    pub redo: Option<Redo>,
}

/// The one thing `enter` does on an empty input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Save the shell card's runs into the conversation.
    SaveRun,
    /// Keep the aside's answer in the conversation.
    KeepAnswer,
    /// Take the problem's way forward: resume, or run the question again.
    Redo(Redo),
    /// Nothing.
    Nothing,
}

/// The first thing on screen `enter` answers: the shell card, then the
/// aside's answer, then a problem's way forward (never while a turn runs).
#[must_use]
pub const fn enter(on: Enter) -> Step {
    if on.shell {
        Step::SaveRun
    } else if on.answered {
        Step::KeepAnswer
    } else if let (Some(redo), false) = (on.redo, on.running) {
        Step::Redo(redo)
    } else {
        Step::Nothing
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(enter(all), Step::SaveRun);
        let all = Enter {
            shell: false,
            ..all
        };
        assert_eq!(enter(all), Step::KeepAnswer);
        let all = Enter {
            answered: false,
            ..all
        };
        assert_eq!(enter(all), Step::Redo(Redo::Resume));
        assert_eq!(
            enter(Enter {
                running: true,
                ..all
            }),
            Step::Nothing,
            "a turn is not resumed while it runs"
        );
        assert_eq!(enter(Enter::default()), Step::Nothing);
    }
}
