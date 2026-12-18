//! Pins of the review pane's flows: its edge dragged and the pane put in
//! the session's place; the Steps search's occurrences, the last to the
//! first; the Changes filter; a `/` that opens a field and is not typed
//! into it; a commit asked, refused and held; a revert asked, withdrawn
//! and held. Each through the window as a person would: a press, a key,
//! typed words.

use agent::capabilities_core::{ChangeKind, ChangedFile};
use agent::AgentEvent;
use gpui::{
    AppContext as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::InputEvent as _;
use serde_json::json;

use super::composer::press;
use super::pane::press as pane_key;
use super::{session_of, Session, Time};
use crate::views::pane::WIDTH_RANGE;
use crate::views::test_support::settle;
use crate::views::Tab;

/// Send the window `event`, as the platform does.
fn dispatch(session: &Session, cx: &mut TestAppContext, event: gpui::PlatformInput) {
    cx.update_window(session.window.into(), |_, window, cx| {
        window.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx);
}

/// Type `text` where the keyboard is.
fn type_in(session: &Session, cx: &mut TestAppContext, text: &str) {
    cx.update_window(session.window.into(), |_, window, cx| {
        window.input(text, cx);
    })
    .unwrap();
    settle(cx);
}

/// Click the element `id`.
fn click(session: &Session, cx: &mut TestAppContext, id: impl Into<gpui::ElementId>) {
    let id = id.into();
    cx.update_window(session.window.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    settle(cx);
}

/// The words of the element `id`, if it is drawn: its label, else its value.
fn words_of(
    session: &Session,
    cx: &mut TestAppContext,
    id: impl Into<gpui::ElementId>,
) -> Option<String> {
    let id = id.into();
    cx.update_window(session.window.into(), |_, window, _| {
        window.try_find(id).map(|found| {
            found
                .label()
                .or_else(|| found.value())
                .map(ToString::to_string)
                .unwrap_or_default()
        })
    })
    .unwrap()
}

/// A file of the Changes tab, `path`, changed.
fn changed(path: &str) -> ChangedFile {
    ChangedFile {
        path: path.to_string(),
        kind: ChangeKind::Modified,
        added: 1,
        removed: 0,
        writes: 1,
    }
}

/// The Changes tab open on `paths`.
fn changes_of(session: &Session, cx: &mut TestAppContext, paths: &[&str]) {
    session.update(cx, |session_view, _, cx| {
        session_view.set_changes(paths.iter().map(|path| changed(path)).collect(), cx);
    });
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Changes, window, cx);
    });
}

fn width(session: &Session, cx: &mut TestAppContext) -> f32 {
    session.read(cx, |session_view, _| session_view.pane_width())
}

#[gpui::test]
fn the_edge_drags_the_width_within_its_range_and_the_pane_takes_the_place(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    changes_of(&session, cx, &["src/a.rs"]);
    let (edge, viewport) = cx
        .update_window(session.window.into(), |_, window, _| {
            (
                window.find("pane-edge").bounds().center(),
                window.viewport_size().width.as_f32(),
            )
        })
        .unwrap();
    let held = |x: f32| MouseMoveEvent {
        position: gpui::point(gpui::px(x), edge.y),
        pressed_button: Some(MouseButton::Left),
        modifiers: gpui::Modifiers::default(),
    };
    dispatch(
        &session,
        cx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: edge,
            modifiers: gpui::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    assert!(session.read(cx, |session_view, _| session_view.pane_resizing()));
    dispatch(&session, cx, held(viewport - 600.).to_platform_input());
    assert!((width(&session, cx) - 600.).abs() < 0.5);
    dispatch(&session, cx, held(viewport - 10.).to_platform_input());
    assert!(
        (width(&session, cx) - WIDTH_RANGE.0).abs() < 0.5,
        "its least"
    );
    dispatch(&session, cx, held(0.).to_platform_input());
    let room = viewport - super::super::pane::TRANSCRIPT_LEAST;
    assert!(
        (width(&session, cx) - room.min(WIDTH_RANGE.1)).abs() < 0.5,
        "its most, with the transcript's least beside it"
    );
    dispatch(
        &session,
        cx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: edge,
            modifiers: gpui::Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    assert!(!session.read(cx, |session_view, _| session_view.pane_resizing()));
    // Let go, the edge no longer follows the pointer.
    let kept = width(&session, cx);
    dispatch(&session, cx, held(viewport - 500.).to_platform_input());
    assert!((width(&session, cx) - kept).abs() < 0.5);
    // In the session's place, and back beside it.
    session.update(cx, |session_view, window, cx| {
        session_view.set_pane_expanded(true, window, cx);
    });
    let placed = session.read(cx, |session_view, _| {
        (
            session_view.pane_expanded(),
            session_view.pane_beside(),
            session_view.column_width(viewport),
        )
    });
    let sidebar = session.read(cx, |session_view, _| session_view.sidebar_width());
    assert_eq!(
        placed,
        (true, false, viewport - sidebar),
        "the column's room"
    );
    session.update(cx, |session_view, window, cx| {
        session_view.set_pane_expanded(false, window, cx);
    });
    let beside = session.read(cx, |session_view, _| {
        (session_view.pane_expanded(), session_view.pane_beside())
    });
    assert_eq!(beside, (false, true));
}

/// A turn whose one step is a command that printed `ok` twice.
fn printed_twice(session: &Session, cx: &mut TestAppContext) {
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    session.apply(
        cx,
        vec![
            AgentEvent::ToolStart {
                name: "bash".to_string(),
                label: agent::ToolLabel {
                    verb: "Run".to_string(),
                    target: agent::model::LabelTarget::Text("make".to_string()),
                },
                args: json!({ "command": "make" }),
                call_id: "c1".to_string(),
            },
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: json!({ "code": "ok", "data": { "exit": 0, "output": "one ok\ntwo\nthree ok" } })
                    .to_string(),
                held: None,
            },
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
}

fn found(session: &Session, cx: &mut TestAppContext) -> (Option<usize>, Option<usize>) {
    session.read(cx, |session_view, _| session_view.pane.found())
}

#[gpui::test]
fn the_search_goes_from_the_last_occurrence_to_the_first_and_esc_closes_it_then_the_pane(
    cx: &mut TestAppContext,
) {
    let session = session_of(cx, Time::Held, false);
    printed_twice(&session, cx);
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Steps, window, cx);
    });
    pane_key(&session, cx, "/");
    type_in(&session, cx, "ok");
    // The line of the occurrence is brought into view by the frame that
    // follows, which takes it.
    assert_eq!(found(&session, cx), (None, Some(0)), "the first");
    press(&session, cx, &["enter"]);
    assert_eq!(found(&session, cx), (None, Some(1)), "the second");
    press(&session, cx, &["enter"]);
    assert_eq!(found(&session, cx), (None, Some(0)), "back to the first");
    // `esc`: the search is emptied and the pane stays; then the pane goes.
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(found(&session, cx), (None, Some(0)));
    assert!(session.read(cx, |session_view, _| session_view.pane_open()));
    session.update(cx, super::super::SessionView::close_pane_top);
    assert!(!session.read(cx, |session_view, _| session_view.pane_open()));
}

#[gpui::test]
fn the_filter_hides_rows_and_keeps_each_rows_place(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    changes_of(&session, cx, &["src/a.rs", "src/b.rs"]);
    let rows = |session: &Session, cx: &mut TestAppContext| {
        [0_usize, 1].map(|row_index| words_of(session, cx, ("change", row_index)))
    };
    assert_eq!(
        rows(&session, cx),
        [Some("src/a.rs".to_string()), Some("src/b.rs".to_string())]
    );
    pane_key(&session, cx, "/");
    type_in(&session, cx, "b.rs");
    assert_eq!(
        rows(&session, cx),
        [None, Some("src/b.rs".to_string())],
        "the row keeps its place as its id"
    );
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(rows(&session, cx).map(|row| row.is_some()), [true, true]);
    assert!(session.read(cx, |session_view, _| session_view.pane_open()));
}

/// Whether the keyboard is in the pane itself, where its listener hears
/// the keys: without it a `/` pressed on the window never reaches the pane.
fn pane_has_keyboard(session: &Session, cx: &mut TestAppContext) -> bool {
    session
        .window
        .update(cx, |session_view, window, _| {
            session_view.pane.focused(window)
        })
        .unwrap()
}

#[gpui::test]
fn a_slash_pressed_in_the_pane_opens_the_filter_and_is_not_typed_into_it(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    // No `/` in either name: a filter of `/` would hide both rows.
    changes_of(&session, cx, &["a.rs", "b.rs"]);
    settle(cx);
    assert!(pane_has_keyboard(&session, cx));
    let rows = |session: &Session, cx: &mut TestAppContext| {
        [0_usize, 1].map(|row_index| words_of(session, cx, ("change", row_index)))
    };
    press(&session, cx, &["/"]);
    assert!(
        session.read(cx, |session_view, _| session_view.pane.fields_made()[1]),
        "the filter is made"
    );
    assert_eq!(
        rows(&session, cx),
        [Some("a.rs".to_string()), Some("b.rs".to_string())],
        "the filter holds nothing"
    );
    type_in(&session, cx, "b.rs");
    assert_eq!(
        rows(&session, cx),
        [None, Some("b.rs".to_string())],
        "the keyboard is in the filter, which held nothing before"
    );
}

#[gpui::test]
fn a_slash_pressed_in_the_pane_opens_the_search_and_is_not_typed_into_it(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    printed_twice(&session, cx);
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Steps, window, cx);
    });
    settle(cx);
    assert!(pane_has_keyboard(&session, cx));
    press(&session, cx, &["/"]);
    assert_eq!(
        session.read(cx, |session_view, cx| session_view.pane.search_words(cx)),
        Some(String::new()),
        "the search is made and holds no words"
    );
    // With a `/` in it the words would be `/ok`, which no line holds.
    type_in(&session, cx, "ok");
    assert_eq!(found(&session, cx), (None, Some(0)));
}

#[gpui::test]
fn a_commit_says_what_it_lacks_and_with_no_agent_runs_nothing(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    changes_of(&session, cx, &["src/a.rs", "src/b.rs"]);
    click(&session, cx, "commit");
    assert!(
        words_of(&session, cx, "commit-dialog").is_some(),
        "it opens"
    );
    click(&session, cx, "commit-go");
    assert_eq!(
        commit_error(&session, cx).as_deref(),
        Some("Write a commit message")
    );
    // Opened again, the keyboard is in its message.
    session.update(cx, super::super::SessionView::close_pane_top);
    click(&session, cx, "commit");
    assert_eq!(commit_error(&session, cx), None, "a new dialog");
    type_in(&session, cx, "fix");
    click(&session, cx, ("commit-file", 0_usize));
    click(&session, cx, ("commit-file", 1_usize));
    let ticked = |session: &Session, cx: &mut TestAppContext, n: usize| {
        cx.update_window(session.window.into(), |_, window, _| {
            window.find(("commit-file", n)).expanded()
        })
        .unwrap()
    };
    assert_eq!(
        [ticked(&session, cx, 0), ticked(&session, cx, 1)],
        [Some(false), Some(false)]
    );
    // With nothing ticked its button takes no click, and `⌘⏎` says why.
    click(&session, cx, "commit-go");
    assert_eq!(commit_error(&session, cx), None, "no click taken");
    session.update(cx, |session_view, window, cx| {
        session_view.commit_key(window, cx);
    });
    assert_eq!(
        commit_error(&session, cx).as_deref(),
        Some("Check at least one file")
    );
    click(&session, cx, ("commit-file", 1_usize));
    click(&session, cx, "commit-go");
    assert_eq!(
        commit_error(&session, cx).as_deref(),
        Some("There is no agent to run it")
    );
    // `esc` takes the dialog down, and the pane stays.
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(words_of(&session, cx, "commit-dialog"), None);
    assert!(session.read(cx, |session_view, _| session_view.pane_open()));
}

/// End the turn that runs.
fn end_turn(session: &Session, cx: &mut TestAppContext) {
    session.apply(
        cx,
        vec![
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
}

fn queued(session: &Session, cx: &mut TestAppContext) -> Option<String> {
    session.read(cx, |session_view, _| session_view.queued_run())
}

fn commit_error(session: &Session, cx: &mut TestAppContext) -> Option<String> {
    session.read(cx, |session_view, _| session_view.pane.commit_error())
}

fn last_notice(session: &Session, cx: &mut TestAppContext) -> Option<String> {
    session.read(cx, |session_view, _| session_view.notices.last().cloned())
}

#[gpui::test]
fn a_commit_asked_during_a_turn_is_held_and_checked_when_it_ends(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, true);
    changes_of(&session, cx, &["src/a.rs"]);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    click(&session, cx, "commit");
    type_in(&session, cx, "fix");
    click(&session, cx, "commit-go");
    assert_eq!(queued(&session, cx).as_deref(), Some("Commit 1 file"));
    assert_eq!(
        last_notice(&session, cx).as_deref(),
        Some("Commit queued: it runs when the turn ends")
    );
    assert_eq!(words_of(&session, cx, "commit-dialog"), None);
    // The turn ends: the commit is checked against the record first, and a
    // session not yet saved has none to read.
    end_turn(&session, cx);
    assert_eq!(queued(&session, cx), None);
    assert_eq!(
        last_notice(&session, cx).as_deref(),
        Some("Commit dropped: the changes could not be read to check them")
    );
}

#[gpui::test]
fn a_held_commit_with_no_agent_says_so(cx: &mut TestAppContext) {
    // A commit is held only with an agent: the dialog refuses one without.
    // The agent goes while it is held.
    let session = session_of(cx, Time::Held, true);
    changes_of(&session, cx, &["src/a.rs"]);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    click(&session, cx, "commit");
    type_in(&session, cx, "fix");
    click(&session, cx, "commit-go");
    assert_eq!(queued(&session, cx).as_deref(), Some("Commit 1 file"));
    session.update(cx, |session_view, _, _| session_view.link = None);
    end_turn(&session, cx);
    assert_eq!(queued(&session, cx), None);
    assert_eq!(
        last_notice(&session, cx).as_deref(),
        Some("Commit dropped: there is no agent to run it")
    );
}

#[gpui::test]
fn a_revert_asks_and_esc_withdraws_it(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    changes_of(&session, cx, &["src/a.rs"]);
    session.update(cx, |session_view, _, cx| {
        session_view.open_file_menu("src/a.rs", None, cx);
    });
    click(&session, cx, "revert-file");
    assert!(words_of(&session, cx, "revert-ask").is_some(), "it asks");
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(words_of(&session, cx, "revert-ask"), None, "withdrawn");
    assert!(session.read(cx, |session_view, _| session_view.pane_open()));
    assert_eq!(queued(&session, cx), None);
}

#[gpui::test]
fn a_revert_confirmed_during_a_turn_is_held_until_it_ends(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    changes_of(&session, cx, &["src/a.rs"]);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    session.update(cx, |session_view, _, cx| {
        session_view.open_file_menu("src/a.rs", None, cx);
    });
    click(&session, cx, "revert-file");
    click(&session, cx, "revert-confirm");
    assert_eq!(queued(&session, cx).as_deref(), Some("Revert src/a.rs"));
    assert_eq!(
        last_notice(&session, cx).as_deref(),
        Some("Revert queued: it runs when the turn ends")
    );
    // A second ask while one is held is refused, and says why.
    session.update(cx, |session_view, _, cx| {
        session_view.open_file_menu("src/a.rs", None, cx);
    });
    assert_eq!(
        words_of(&session, cx, "revert-file").as_deref(),
        Some("Revert queued")
    );
    session.update(cx, super::super::SessionView::close_pane_top);
    // The turn ends: the revert goes, and with no agent nothing runs.
    end_turn(&session, cx);
    assert_eq!(queued(&session, cx), None);
    let reverted = session.read(cx, |session_view, _| {
        session_view.conversation.turns().iter().any(|turn| {
            turn.blocks.iter().any(
                |block| matches!(block, agent::turn::Block::ToolCall { name, .. } if name == "revert"),
            )
        })
    });
    assert!(!reverted, "no step: there is no agent to take it");
}
