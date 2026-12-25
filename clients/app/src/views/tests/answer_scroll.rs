//! Pins of the transcript's place through long answers: a wheel turned in
//! small steps moves the rows by the step, up and down, so an answer parsed
//! off the window's thread is never measured empty and left so; a fence's
//! copy is reached and copies its code; a long answer that streams or is
//! opened later is shown whole and moves no one.

use std::fmt::Write as _;

use agent::AgentEvent;
use gpui::{AppContext as _, TestAppContext};
use gpui_kit::test::TestWindowExt as _;

use super::{session_of, Session, Time};
use crate::views::test_support::{settle, wheel};

/// How far the wheel turns at a time, as a trackpad's small steps.
const STEP: f32 = 40.;

/// A row in view: its place in the list, and its top and bottom in the
/// window.
type Row = (usize, f32, f32);

/// Prose well past what is parsed as it is set.
fn long_prose() -> String {
    let mut prose = String::new();
    for paragraph in 0..80 {
        let _ = write!(
            prose,
            "Paragraph {paragraph} of the first answer says enough to take up \
             its own line in the column of the transcript.\n\n"
        );
    }
    prose
}

/// The code of a fence that is taller than the window.
fn fence_code() -> String {
    (0..150)
        .map(|node| format!("    node_{node}[\"step {node}\"] --> node_{}", node + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The words of the answer that holds the fence.
fn tall_answer() -> String {
    format!(
        "Here is the flow.\n\n```mermaid\n{}\n```\n\n- the first note\n- the second note\n",
        fence_code()
    )
}

fn said(text: String) -> Vec<AgentEvent> {
    vec![
        AgentEvent::TextDelta { data: text },
        AgentEvent::Done {
            input_tokens: 100,
            output_tokens: 10,
        },
        AgentEvent::TurnIdle,
    ]
}

/// Whether the window draws each turn as it comes, or the conversation
/// arrives before its first frame, as a saved one does.
#[derive(Clone, Copy)]
enum Arrival {
    TurnByTurn,
    AtOnce,
}

fn two_long_turns(cx: &mut TestAppContext, arrival: Arrival) -> Session {
    let session = session_of(cx, Time::Held, false);
    let turns = [("one", long_prose()), ("two", tall_answer())];
    match arrival {
        Arrival::TurnByTurn => {
            for (prompt, text) in turns {
                session.update(cx, |session_view, _, cx| {
                    session_view.begin_turn(prompt, cx);
                });
                session.apply(cx, said(text));
            }
        }
        Arrival::AtOnce => session.update(cx, |session_view, _, cx| {
            for (prompt, text) in turns {
                session_view.begin_turn(prompt, cx);
                session_view.apply_events(said(text), cx);
            }
        }),
    }
    session
}

fn in_view(session: &Session, cx: &mut TestAppContext) -> Vec<Row> {
    session.read(cx, |session_view, cx| {
        session_view.transcript.list().read(cx).in_view(400).0
    })
}

/// The room the list keeps above its first row and below its last.
const LIST_ENDS: f32 = 40.;

/// Whether the list's last row is among `rows`.
fn shows_the_end(session: &Session, cx: &mut TestAppContext, rows: &[Row]) -> bool {
    let count = session.read(cx, |session_view, _| session_view.transcript.row_count());
    rows.iter().any(|(row, ..)| row + 1 == count)
}

/// Whether the list shows its first row's top, and whether it shows its end.
fn at_ends(session: &Session, cx: &mut TestAppContext) -> (bool, bool) {
    session.read(cx, |session_view, cx| {
        let list = session_view.transcript.list().read(cx);
        let (row, into) = list.spot();
        (row == 0 && into <= 0.5, !list.is_scrolled_up())
    })
}

/// One step of the wheel, and that every row still in view moved by it; less
/// only where the list stops at an end.
fn step(session: &Session, cx: &mut TestAppContext, dy: f32) {
    let before = in_view(session, cx);
    wheel(session.window.into(), cx, dy);
    let after = in_view(session, cx);
    let (top, end) = at_ends(session, cx);
    let stopped = if dy > 0. { top } else { end };
    // Where the last row shows, the list's scroll mask and the list count the
    // room at its ends differently: a step there is off by up to that room.
    let at_the_foot = shows_the_end(session, cx, &before) || shows_the_end(session, cx, &after);
    let room = if at_the_foot { LIST_ENDS } else { 0. };
    let moved: Vec<(usize, f32)> = before
        .iter()
        .filter_map(|&(row, was, _)| {
            after
                .iter()
                .find(|(other, ..)| *other == row)
                .map(|(_, is, _)| (row, is - was))
        })
        .collect();
    assert!(
        !moved.is_empty(),
        "no row stayed in view: {before:?} then {after:?}"
    );
    for (row, by) in moved {
        let by = by * dy.signum();
        let least = if stopped || at_the_foot {
            -1.
        } else {
            STEP - 1.
        };
        assert!(
            by >= least && by <= STEP + room + 1.,
            "row {row} moved {by} px for a step of {STEP}: {before:?} then {after:?}"
        );
    }
}

/// Step the wheel up until the list's top, or down until its end.
fn scroll_to_an_end(session: &Session, cx: &mut TestAppContext, dy: f32) {
    for _ in 0..1000 {
        let (top, end) = at_ends(session, cx);
        if (dy > 0. && top) || (dy < 0. && end) {
            return;
        }
        step(session, cx, dy);
    }
    panic!("no end in reach");
}

fn scrolls_by_its_steps(cx: &mut TestAppContext, arrival: Arrival) {
    let session = two_long_turns(cx, arrival);
    assert!(at_ends(&session, cx).1, "the reader begins at the end");
    scroll_to_an_end(&session, cx, STEP);
    scroll_to_an_end(&session, cx, -STEP);
    scroll_to_an_end(&session, cx, STEP);
}

#[gpui::test]
fn a_wheel_over_long_answers_moves_them_by_its_steps(cx: &mut TestAppContext) {
    scrolls_by_its_steps(cx, Arrival::TurnByTurn);
}

#[gpui::test]
fn a_wheel_over_answers_never_yet_drawn_moves_them_by_its_steps(cx: &mut TestAppContext) {
    scrolls_by_its_steps(cx, Arrival::AtOnce);
}

/// A session opened at its second turn, as a search's hit opens one: the long
/// answer above is measured before its text is parsed, and not drawn again.
#[gpui::test]
fn an_answer_measured_above_the_view_before_its_parse_is_measured_again(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    // Taller than the window, and short enough to be parsed as it is set.
    let lines: Vec<String> = (0..100).map(|line| format!("x = {line}")).collect();
    let second = format!("```\n{}\n```\n", lines.join("\n"));
    session.update(cx, |session_view, _, cx| {
        for (prompt, text) in [("one", long_prose()), ("two", second)] {
            session_view.begin_turn(prompt, cx);
            session_view.apply_events(said(text), cx);
        }
        session_view.transcript.reveal_turn(1);
    });
    assert!(!at_ends(&session, cx).1, "the reader is at the second turn");
    scroll_to_an_end(&session, cx, STEP);
}

/// The top of `id` below the transcript's own, once it is drawn there.
fn top_in_view(session: &Session, cx: &mut TestAppContext, id: &str) -> Option<f32> {
    let id = gpui::SharedString::from(id.to_string());
    cx.update_window(session.window.into(), |_, window, _| {
        let view = window.find("transcript").bounds();
        let found = window.try_find(gpui::ElementId::Name(id))?.bounds();
        (found.top() >= view.top() && found.bottom() <= view.bottom())
            .then(|| (found.top() - view.top()).as_f32())
    })
    .unwrap()
}

#[gpui::test]
fn the_copy_at_a_tall_fences_top_is_reached_and_copies_its_code(cx: &mut TestAppContext) {
    let session = two_long_turns(cx, Arrival::AtOnce);
    let start = tall_answer().find("```").unwrap();
    // The second turn's answer, after its message.
    let control = format!("copy-code-1-1-{start}");
    let mut steps = 0;
    // Up to where the end of the first answer shows well above the fence.
    while !top_in_view(&session, cx, &control).is_some_and(|top| top > 300.) {
        step(&session, cx, STEP);
        steps += 1;
        assert!(steps < 1000, "the fence's copy is never reached");
    }
    let before = in_view(&session, cx);
    cx.update_window(session.window.into(), |_, window, cx| {
        window.click(gpui::SharedString::from(control.clone()), cx);
    })
    .unwrap();
    settle(cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(fence_code()));
    assert_eq!(in_view(&session, cx), before, "the copy moved the view");
}

/// The height the list measured for the answer of the only turn, and the
/// height its element is drawn at.
fn answer_heights(session: &Session, cx: &mut TestAppContext) -> (f32, f32) {
    let rows = in_view(session, cx);
    let (row, drawn) = cx
        .update_window(session.window.into(), |_, window, _| {
            rows.iter()
                .find_map(|&(row, ..)| {
                    let found = window.try_find(("answer", row))?;
                    Some((row, found.bounds().size.height.as_f32()))
                })
                .expect("the answer is in view")
        })
        .unwrap();
    let measured = rows
        .iter()
        .find(|(other, ..)| *other == row)
        .map(|(_, top, bottom)| bottom - top)
        .unwrap();
    (measured, drawn)
}

#[gpui::test]
fn an_answer_streamed_past_what_is_parsed_at_once_is_measured_whole(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    let text = long_prose();
    let chunks: Vec<&str> = text.split_inclusive("\n\n").collect();
    for chunk in chunks.chunks(8) {
        session.apply(
            cx,
            vec![AgentEvent::TextDelta {
                data: chunk.concat(),
            }],
        );
        assert!(at_ends(&session, cx).1, "the reader stays at the end");
        let (measured, drawn) = answer_heights(&session, cx);
        // The list's row is the answer and the space above it.
        assert!(
            (measured - drawn - 12.).abs() < 1.,
            "measured {measured} for an answer of {drawn}"
        );
    }
    let (_, drawn) = answer_heights(&session, cx);
    assert!(drawn > 80. * 20., "the whole text is shown: {drawn}");
}

/// Each frame is measured as it is first drawn, before what is parsed off the
/// window's thread lands, and again after: on the way past what is parsed at
/// once the answer is never empty, nor shorter than it was.
#[gpui::test]
fn an_answer_is_never_measured_shorter_as_it_streams_past_what_is_parsed_at_once(
    cx: &mut TestAppContext,
) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    let text = long_prose();
    let chunks: Vec<&str> = text.split_inclusive("\n\n").collect();
    let mut shown = 0.;
    for chunk in chunks.chunks(4) {
        let delta = AgentEvent::TextDelta {
            data: chunk.concat(),
        };
        // Drawn, and not settled: nothing parsed off the thread has run.
        session
            .window
            .update(cx, |session_view, _, cx| {
                session_view.apply_events(vec![delta], cx);
            })
            .unwrap();
        let (first, _) = answer_heights(&session, cx);
        assert!(first >= shown, "drawn at {first} after {shown}");
        settle(cx);
        let (landed, _) = answer_heights(&session, cx);
        assert!(landed >= first, "parsed at {landed} after {first}");
        shown = landed;
    }
    assert!(shown > 80. * 20., "the whole text is shown: {shown}");
}

/// The work row in view, and its top in the window.
fn work_row(session: &Session, cx: &mut TestAppContext) -> (usize, f32) {
    let rows = in_view(session, cx);
    cx.update_window(session.window.into(), |_, window, _| {
        rows.iter()
            .find_map(|&(row, ..)| {
                let found = window.try_find(("work", row))?;
                Some((row, found.bounds().top().as_f32()))
            })
            .expect("the work row is in view")
    })
    .unwrap()
}

#[gpui::test]
fn work_opened_on_a_long_narration_leaves_the_reader_in_place(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("one", cx));
    session.apply(cx, said(long_prose()));
    session.update(cx, |session_view, _, cx| session_view.begin_turn("two", cx));
    let mut events = vec![AgentEvent::TextDelta { data: long_prose() }];
    for call in ["c1", "c2", "c3"] {
        // Commands, each a row of the work; reads would fold into one.
        let args = serde_json::json!({ "command": call });
        events.push(AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: agent::capabilities_core::tool_label("bash", &args),
            args,
            call_id: call.to_string(),
        });
        events.push(AgentEvent::ToolEnd {
            call_id: call.to_string(),
            result: serde_json::json!({ "code": "ok", "data": { "exit": 0, "output": "ok" } })
                .to_string(),
            held: None,
        });
    }
    events.extend(said("Done.".to_string()));
    session.apply(cx, events);

    let (row, top) = work_row(&session, cx);
    cx.update_window(session.window.into(), |_, window, cx| {
        window.click(("work", row), cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(work_row(&session, cx), (row, top), "the reader was moved");
    // The narration below is whole, and a step of the wheel moves by it.
    for _ in 0..10 {
        step(&session, cx, -STEP);
    }
}
