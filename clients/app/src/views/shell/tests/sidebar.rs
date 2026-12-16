//! Pins of the sidebar: the selection, the rows' menus (and a workspace's,
//! which follows it when one above closes), renaming in a row, the rows'
//! keyboard, the dock and the search.

use std::time::Duration;

use gpui::{point, px, Modifiers, MouseButton, MouseMoveEvent, TestAppContext};
use gpui_kit::component::input::InputEvent;

use super::{env_in, settle, window_of, window_with, Opened};
use crate::keymap::Act;
use crate::views::shell::row_menu::Item;
use crate::views::test_support::question;
use crate::views::Shell;

/// The saved sessions of the window's one workspace.
const SAVED: [(&str, &str); 4] = [
    ("s1", "One"),
    ("s2", "Two"),
    ("s3", "Three"),
    ("s4", "Four"),
];

/// A window over [`SAVED`] with `s2` open and waiting on a question, so that
/// it is drawn twice (Needs you's mirror, and its row), and a session not
/// saved yet in front.
fn waiting_window(cx: &mut TestAppContext) -> Opened {
    let opened = window_of(cx, &[&SAVED], &[(0, Some("s2")), (0, None)]);
    cx.update(|cx| {
        opened.sessions[0].update(cx, |session_view, cx| {
            session_view.begin_turn("Two", cx);
            session_view.apply_events(vec![question(7, "rm -r target")], cx);
        });
    });
    settle(cx);
    opened
}

/// The keys of the rows the sidebar draws, in order.
fn drawn(opened: &Opened, cx: &mut TestAppContext) -> Vec<String> {
    opened.read(cx, |shell, cx| {
        shell
            .drawn_rows(&shell.sidebar(cx))
            .into_iter()
            .map(|row| row.key)
            .collect()
    })
}

fn selected(opened: &Opened, cx: &mut TestAppContext) -> Vec<String> {
    opened.read(cx, |shell, _| shell.rows().selection().ids().to_vec())
}

#[gpui::test]
fn the_selection_follows_the_clicks_and_the_keys(cx: &mut TestAppContext) {
    let opened = waiting_window(cx);
    assert_eq!(
        drawn(&opened, cx),
        ["needs-s2", "open-1", "s2", "s1", "s3", "s4"]
    );
    let step = |act: &dyn Fn(&mut Shell, &mut gpui::Window, &mut gpui::Context<Shell>),
                cx: &mut TestAppContext| {
        opened.update(cx, |shell, window, cx| act(shell, window, cx));
        selected(&opened, cx)
    };
    assert!(step(&|shell, _, cx| shell.click_row("s1", cx), cx).is_empty());
    assert_eq!(
        step(&|shell, _, cx| shell.toggle_selected("s3", "s3", cx), cx),
        ["s3"]
    );
    assert_eq!(
        step(&|shell, _, cx| shell.select_to("s4", cx), cx),
        ["s3", "s4"]
    );
    // The mirror selects its session, once, and is where a range grows from.
    assert_eq!(
        step(
            &|shell, _, cx| shell.toggle_selected("needs-s2", "s2", cx),
            cx
        ),
        ["s3", "s4", "s2"]
    );
    assert_eq!(
        step(&|shell, _, cx| shell.select_to("s1", cx), cx),
        ["s3", "s4", "s2", "s1"]
    );
    // A range replaces the range before it; the toggled rows stay.
    assert_eq!(
        step(&|shell, _, cx| shell.select_to("s2", cx), cx),
        ["s3", "s4", "s2"]
    );
    assert_eq!(
        step(
            &|shell, window, cx| shell.extend_selection("s2", 1, window, cx),
            cx
        ),
        ["s3", "s4", "s2", "s1"]
    );
    assert!(step(&|shell, _, cx| assert!(shell.clear_selection(cx)), cx).is_empty());
    // From nothing, `⇧↓` grows from the row the keyboard is on; a row not
    // saved yet has nothing to grow.
    assert_eq!(
        step(
            &|shell, window, cx| shell.extend_selection("s1", 1, window, cx),
            cx
        ),
        ["s1", "s3"]
    );
    assert!(step(
        &|shell, _, cx| {
            shell.clear_selection(cx);
        },
        cx
    )
    .is_empty());
    assert!(step(
        &|shell, window, cx| shell.extend_selection("open-1", 1, window, cx),
        cx
    )
    .is_empty());
    assert_eq!(
        step(&|shell, _, cx| shell.select_all(cx), cx),
        ["s2", "s1", "s3", "s4"]
    );
}

#[gpui::test]
fn a_hidden_row_leaves_the_selection(cx: &mut TestAppContext) {
    let opened = waiting_window(cx);
    opened.update(cx, |shell, _, cx| shell.select_all(cx));
    // A collapsed workspace draws no rows; Needs you still mirrors `s2`.
    opened.update(cx, |shell, _, cx| {
        shell.set_collapsed(0, true, cx);
        shell.prune_selection(cx);
    });
    assert_eq!(drawn(&opened, cx), ["needs-s2"]);
    assert_eq!(selected(&opened, cx), ["s2"]);
    // A search draws no rows to select.
    opened.update(cx, |shell, window, cx| {
        shell.set_collapsed(0, false, cx);
        shell.toggle_selected("s1", "s1", cx);
        shell.set_query("One".to_string(), window, cx);
        shell.prune_selection(cx);
    });
    assert!(selected(&opened, cx).is_empty());
}

#[gpui::test]
fn the_menus_list_their_items(cx: &mut TestAppContext) {
    let opened = waiting_window(cx);
    let words = |cx: &mut TestAppContext| opened.read(cx, |shell, _| shell.menus().words());
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s1", window, cx));
    assert_eq!(
        words(cx),
        [
            "Rename",
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ]
    );
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s2", window, cx));
    assert_eq!(
        words(cx),
        [
            "Rename",
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Close",
            "Delete…"
        ]
    );
    opened.update(cx, |shell, window, cx| {
        shell.open_group_menu(0, None, window, cx);
    });
    assert_eq!(
        words(cx),
        [
            "New session",
            "New session in a worktree",
            "Reveal folder",
            "Edit project…",
            "Archive all done",
            "Close project"
        ]
    );
    opened.update(cx, |shell, window, cx| {
        shell.open_view_menu(None, window, cx);
    });
    assert_eq!(words(cx), ["By project", "By time", "Archived"]);
    opened.update(cx, |shell, _, cx| {
        shell.toggle_selected("s1", "s1", cx);
        shell.toggle_selected("s2", "s2", cx);
    });
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s1", window, cx));
    assert_eq!(
        words(cx),
        [
            "Archive 2 sessions",
            "Close 1 session",
            "Delete 2 sessions…"
        ],
        "the selection's: one of the two is open"
    );
    opened.update(cx, |shell, _, cx| shell.close_menu(cx));
    assert!(!opened.read(cx, |shell, _| shell.menus().is_open()));
}

#[gpui::test]
fn rename_begins_in_the_row_and_ends_on_enter_or_blur(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&SAVED], &[(0, None)]);
    let renaming = |cx: &mut TestAppContext| {
        opened.read(cx, |shell, cx| {
            shell.rows().renaming().map(|edit| {
                (
                    edit.id().to_string(),
                    edit.in_strip(),
                    edit.input.read(cx).value().to_string(),
                )
            })
        })
    };
    // Collapsed, the workspace opens to show the row edited.
    opened.update(cx, |shell, _, cx| shell.set_collapsed(0, true, cx));
    opened.update(cx, |shell, window, cx| {
        shell.rename_session("s3", window, cx);
    });
    assert_eq!(
        renaming(cx),
        Some(("s3".to_string(), false, "Three".to_string()))
    );
    assert!(!opened.read(cx, |shell, _| shell.lists().groups()[0].collapsed));
    // `⏎` saves the words: the row says them at once.
    opened.update(cx, |shell, window, cx| {
        let input = shell.rows().renaming().unwrap().input.clone();
        input.update(cx, |state, cx| state.set_value("Third", window, cx));
        shell.finish_rename(true, window, cx);
    });
    assert_eq!(renaming(cx), None);
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists.title_of_saved("s3")),
        Some("Third".to_string())
    );
    assert_eq!(
        opened.read(cx, |shell, _| shell.rows.focus_next().cloned()),
        None,
        "taken by the frame"
    );
    // In the strip's title, `esc` leaves it as it was.
    opened.update(cx, |shell, window, cx| {
        shell.rename_session_in_strip("s1", window, cx);
    });
    assert_eq!(
        renaming(cx),
        Some(("s1".to_string(), true, "One".to_string()))
    );
    opened.update(cx, |shell, window, cx| {
        shell.finish_rename(false, window, cx);
    });
    assert_eq!(renaming(cx), None);
    // In the row, losing the keyboard leaves the edit and saves nothing,
    // once the field has had it: the events the field sends as it gains and
    // loses the keyboard (a frame of the test platform sends neither).
    opened.update(cx, |shell, window, cx| {
        shell.rename_session("s1", window, cx);
    });
    let emit = |event: InputEvent, cx: &mut TestAppContext| {
        opened.update(cx, |shell, window, cx| {
            let input = shell.rows().renaming().unwrap().input.clone();
            input.update(cx, |state, cx| {
                state.set_value("Won", window, cx);
                cx.emit(event);
            });
        });
    };
    emit(InputEvent::Blur, cx);
    assert_eq!(
        renaming(cx),
        Some(("s1".to_string(), false, "Won".to_string())),
        "not drawn yet"
    );
    emit(InputEvent::Focus, cx);
    emit(InputEvent::Blur, cx);
    assert_eq!(renaming(cx), None);
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists.title_of_saved("s1")),
        Some("One".to_string())
    );
    // And `⏎` in the field saves, as the button does.
    opened.update(cx, |shell, window, cx| {
        shell.rename_session("s2", window, cx);
    });
    emit(
        InputEvent::PressEnter {
            secondary: false,
            shift: false,
        },
        cx,
    );
    assert_eq!(renaming(cx), None);
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists.title_of_saved("s2")),
        Some("Won".to_string())
    );
}

#[gpui::test]
fn the_row_focus_follows_the_rows_drawn(cx: &mut TestAppContext) {
    let opened = waiting_window(cx);
    let keys = |cx: &mut TestAppContext| {
        opened.update(cx, |shell, window, cx| {
            shell.sync_row_focus(window, cx);
            let mut held: Vec<String> = shell.rows.handles().cloned().collect();
            held.sort();
            let mut order = shell.rows.order().to_vec();
            order.sort();
            assert_eq!(held, order, "a handle for each stop, and no other");
            shell.rows.order().to_vec()
        })
    };
    assert_eq!(
        keys(cx),
        [
            "view-menu",
            "needs-s2",
            "group-0",
            "open-1",
            "s2",
            "s1",
            "s3",
            "s4"
        ]
    );
    opened.update(cx, |shell, _, cx| shell.set_collapsed(0, true, cx));
    assert_eq!(keys(cx), ["view-menu", "needs-s2", "group-0"]);
    opened.update(cx, |shell, window, cx| {
        shell.show_view(crate::directory::SidebarList::Time, window, cx);
    });
    assert_eq!(
        keys(cx),
        [
            "search-new",
            "view-menu",
            "needs-s2",
            "open-1",
            "s2",
            "s1",
            "s3",
            "s4"
        ]
    );
}

#[gpui::test]
fn the_sidebar_docks_floats_and_hides(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&SAVED], &[(0, None), (0, None)]);
    opened.update(cx, |shell, window, cx| {
        let width = crate::views::sidebar::WIDTH;
        shell.dock.set_width(1_200.);
        assert!(shell.dock.docked() && !shell.dock.floats());
        assert!((shell.dock.width() - width).abs() < 0.5);
        shell.dock.toggle();
        assert!(!shell.dock.drawn());
        assert!(shell.dock.width().abs() < 0.5, "hidden, it takes no room");
        shell.dock.toggle();
        assert!(shell.dock.drawn());
        // Too narrow to dock: it floats, closed, and takes no room.
        shell.dock.set_width(800.);
        assert!(shell.dock.floats() && !shell.dock.float_open() && !shell.dock.drawn());
        assert!(shell.dock.width().abs() < 0.5);
        shell.dock.toggle();
        assert!(shell.dock.float_open() && shell.dock.drawn());
        // A session chosen closes it.
        shell.switch_to(0, window, cx);
        assert!(!shell.dock.float_open());
        shell.dock.toggle();
        // Wide again, it docks, and the float is closed.
        shell.dock.set_width(1_200.);
        assert!(!shell.dock.floats() && !shell.dock.float_open() && shell.dock.docked());
        // The edge, held and dragged: the width is kept within its range and
        // the room the window leaves.
        let viewport = window.viewport_size().width.as_f32();
        let (least, most) = crate::views::sidebar::WIDTH_RANGE;
        let room =
            viewport - crate::views::pane::WIDTH_RANGE.0 - crate::views::pane::TRANSCRIPT_LEAST;
        let drag = |shell: &mut Shell,
                    to: f32,
                    window: &mut gpui::Window,
                    cx: &mut gpui::Context<Shell>| {
            shell.drag_sidebar_edge(
                &MouseMoveEvent {
                    position: point(px(to), px(10.)),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                },
                window,
                cx,
            );
            shell.dock.width()
        };
        assert!(
            (drag(shell, 300., window, cx) - width).abs() < 0.5,
            "not held"
        );
        shell.hold_sidebar_edge();
        assert!((drag(shell, 300., window, cx) - 300.).abs() < 0.5);
        assert!((drag(shell, 2_000., window, cx) - most.min(room)).abs() < 0.5);
        assert!((drag(shell, 20., window, cx) - least).abs() < 0.5);
        shell.drop_sidebar_edge(cx);
        assert!(
            (drag(shell, 300., window, cx) - least).abs() < 0.5,
            "let go"
        );
    });
}

#[gpui::test]
fn the_search_lists_titles_at_once_and_quotes_after_the_pause(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let env = env_in(home.path());
    let (memory, bridge) = (std::sync::Arc::clone(&env.memory), env.bridge.clone());
    let opened = window_with(cx, home, Some(env), &[&[]], &[(0, None)]);
    let cwd = opened.folders[0].clone();
    for (title, answer) in [
        ("Needle hunt", "Nothing found yet."),
        ("Barn chores", "A needle, in the hay."),
    ] {
        let memory = std::sync::Arc::clone(&memory);
        let cwd = cwd.clone();
        let messages = vec![
            agent::model::Message::user("What is there?"),
            agent::model::Message::assistant_text(answer),
        ];
        bridge
            .block_on_for(Duration::from_secs(10), async move {
                let id = memory.reserve_session_id(&cwd).await.unwrap();
                let folder = cwd.to_string_lossy().into_owned();
                memory
                    .save_transcript(&id, &messages, "fake", &folder)
                    .await
                    .unwrap();
                agent::title::set(memory.as_ref(), Some(&id), title)
                    .await
                    .unwrap();
                memory.let_go_session(&id);
            })
            .unwrap();
    }
    let results = |cx: &mut TestAppContext| {
        opened.read(cx, |shell, cx| {
            shell
                .results(cx)
                .into_iter()
                .map(|hit| (hit.title, hit.quote.is_some()))
                .collect::<Vec<_>>()
        })
    };
    opened.update(cx, |shell, window, cx| {
        shell.set_query("needle".to_string(), window, cx);
    });
    // The titles are read once, and match as soon as they are.
    opened.wait(cx, "the titles", |shell, cx| !shell.results(cx).is_empty());
    assert_eq!(results(cx), [("Needle hunt".to_string(), false)]);
    cx.executor().advance_clock(Duration::from_millis(200));
    opened.wait(cx, "the transcripts", |shell, cx| {
        shell.results(cx).len() == 2
    });
    assert_eq!(
        results(cx),
        [
            ("Needle hunt".to_string(), false),
            ("Barn chores".to_string(), true)
        ]
    );
    opened.update(cx, Shell::clear_search);
    assert!(results(cx).is_empty());
}

#[gpui::test]
fn a_menu_on_a_workspace_follows_it_when_one_above_closes(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[], &[], &[]], &[(1, None), (2, None), (0, None)]);
    let folders = opened.folders.clone();
    let paths = |cx: &mut TestAppContext| {
        opened.read(cx, |shell, _| {
            shell
                .lists()
                .groups()
                .iter()
                .map(|group| group.path.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(paths(cx), folders);
    assert_eq!(opened.front(cx), Some(2), "the session of the first, idle");
    let second = opened.read(cx, |shell, _| shell.lists().groups()[1].key.clone());
    // The second workspace's menu, then the front session's workspace closes
    // under it by its chord.
    opened.update(cx, |shell, window, cx| {
        shell.open_group_menu(1, None, window, cx);
    });
    assert!(opened.read(cx, |shell, _| shell.menus().is_for_workspace(&second)));
    opened.update(cx, |shell, window, cx| {
        shell.run(Act::CloseWorkspace, window, cx)
    });
    assert_eq!(paths(cx), [folders[1].clone(), folders[2].clone()]);
    assert!(
        opened.read(cx, |shell, _| shell.menus().is_open()),
        "the menu stays up"
    );
    // Close project closes the workspace the menu was opened on.
    opened.update(cx, |shell, window, cx| {
        shell.choose(Item::CloseWorkspace, window, cx);
    });
    assert_eq!(paths(cx), [folders[2].clone()]);
}

#[gpui::test]
fn a_menu_closes_with_its_workspace(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[], &[]], &[(1, None), (0, None)]);
    assert_eq!(opened.front(cx), Some(1), "the session of the first, idle");
    opened.update(cx, |shell, window, cx| {
        shell.open_group_menu(0, None, window, cx);
    });
    assert!(opened.read(cx, |shell, _| shell.menus().is_open()));
    opened.update(cx, |shell, window, cx| {
        shell.run(Act::CloseWorkspace, window, cx)
    });
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists().groups().len()),
        1,
        "the first closed"
    );
    assert!(!opened.read(cx, |shell, _| shell.menus().is_open()));
}
