//! Closing a session or a workspace, and a workspace's own project config
//! (`app.md` §13), headless: the ask's board and the flows on scripted
//! sessions, then the same on real agents against a loopback fake model: one
//! closes mid-turn and asks first, the others go on, and a second workspace
//! runs on its own `.lulu/config.yaml` with the TUI's notices.

use crate::Settle as _;
use std::path::{Path, PathBuf};

use agent::commands::Builtin;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, HeadlessAppContext};
use lulu_app::keymap::{Act, Do};
use lulu_app::views::{SessionView, Shell};
use lulu_app::window_state::WindowState;

use super::boards::{capture, has};
use super::cards::{click, press, render};
use super::live::LiveWindow;
use super::sessions::{
    bridge_question, cx_ref, folder, handle_of, rig, say, session, wait_until, Rig,
};

#[path = "closing/own_config.rs"]
mod own_config;
pub(crate) use own_config::*;

/// A lulu workspace and a coco workspace, one session in each, the one at
/// `front` in front.
fn two_workspaces(cx: &mut HeadlessAppContext, front: usize, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 1440., front, true, None, |window, cx| {
        let here = session(window, cx, lulu, Some("s-run"), None);
        let there = session(window, cx, coco, Some("s-bridge"), None);
        vec![here, there]
    })
}

fn asked(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<(String, String)> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .closing()
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    })
}

fn open_count(cx: &mut HeadlessAppContext, rig: &Rig) -> usize {
    cx.update(|cx| rig.shell.read(cx).sessions().count())
}

/// The Close ask board (§9.11, §13): a turn running in the session in front
/// of two workspaces, `⌘W` pressed, and the card that asks before it stops.
pub(crate) fn ask_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let file = lulu.join(super::cards::SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, super::boards::KEYS_BEFORE).unwrap();
    let rig = two_workspaces(&mut cx, 1, &lulu, &coco);
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(
        &mut cx,
        1,
        vec![super::boards::read("c1", super::cards::SHELL_RS)],
    );
    assert_eq!(
        asked(&mut cx, &rig),
        None,
        "nothing asks until a close does"
    );
    press(&mut cx, rig.handle, "cmd-w");
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Close “Refactor the bridge”?".to_string(),
            "A turn is running; closing stops it.".to_string()
        ))
    );
    for part in ["close-ask", "close-ask-yes", "close-ask-no"] {
        assert!(has(&mut cx, rig.handle, part), "{part} is drawn");
    }
    capture(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-close-ask", dark),
    );
}

/// A session closes from `⌘W` and its row; a turn running or a question
/// waiting asks first, `esc` and Keep open leave it, and the others go on.
pub(crate) fn closing_a_session(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 1, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, vec![super::boards::text("Working.")]);

    the_picker_closes_first(&mut cx, &rig);
    a_running_turn_asks(&mut cx, &rig);
    closing_at_once_and_a_question(&mut cx, &rig);
}

/// `⌘W` with the `@` picker open closes the picker, not the session.
fn the_picker_closes_first(cx: &mut HeadlessAppContext, rig: &Rig) {
    // `⌘W` with the `@` picker open closes the picker, not the session.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |session_view, cx| {
            let entry = |path: &str| agent::file_picker::FileEntry {
                rel_path: path.to_string(),
                name: path.to_string(),
                is_dir: false,
                len: 0,
            };
            session_view.set_file_index(vec![entry("tui.rs"), entry("typed.rs")], cx);
        });
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.input("look at @tui", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        cx.update(|cx| rig.sessions[1].read(cx).files_open()),
        "the picker shows"
    );
    press(cx, rig.handle, "cmd-w");
    assert!(
        !cx.update(|cx| rig.sessions[1].read(cx).files_open()),
        "⌘W closed it"
    );
    assert_eq!(asked(cx, rig), None, "and nothing else");
    assert_eq!(open_count(cx, rig), 3);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.sessions[1].update(cx, |session_view, cx| {
            session_view.set_composer_text("", window, cx);
        });
    })
    .unwrap();
}

/// A message queued behind a running turn and a half-written one: closing
/// asks, says what else goes, and keeps on every key but its own.
fn a_running_turn_asks(cx: &mut HeadlessAppContext, rig: &Rig) {
    // A message queued behind the turn and a half-written one.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |session_view, cx| {
            session_view.queue_message("then the shell card".into(), cx);
        });
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.input("and also", cx);
    })
    .unwrap();

    // A running turn asks, and says what else goes. `esc` keeps it, as does
    // `⏎` (the composer's own key: it never closes) and the button.
    press(cx, rig.handle, "cmd-w");
    let (title, body) = asked(cx, rig).expect("a running turn asks first");
    assert_eq!(title, "Close “Refactor the bridge”?");
    assert_eq!(
        body,
        "A turn is running; closing stops it. It also drops 1 queued message and the draft."
    );
    assert_eq!(open_count(cx, rig), 3, "nothing closed yet");
    press(cx, rig.handle, "escape");
    assert_eq!(asked(cx, rig), None, "esc keeps it");
    assert_eq!(open_count(cx, rig), 3);
    press(cx, rig.handle, "cmd-w");
    press(cx, rig.handle, "enter");
    assert_eq!(asked(cx, rig), None, "⏎ keeps it");
    assert_eq!(open_count(cx, rig), 3);
    // The card is centred in the window on a scrim over all of it, the
    // sidebar too; a press on the scrim keeps, and what is under it is not
    // pressed.
    press(cx, rig.handle, "cmd-w");
    cx.update_window(rig.handle.into(), |_, window, _| {
        let card = window.find("close-ask").bounds().center();
        let size = window.viewport_size();
        assert!(
            (card.x.as_f32() - size.width.as_f32() / 2.).abs() <= 1.,
            "centred across"
        );
        assert!(
            (card.y.as_f32() - size.height.as_f32() / 2.).abs() <= 1.,
            "centred down"
        );
        assert!(window.try_find("close-ask-scrim").is_some(), "on a scrim");
    })
    .unwrap();
    // The sidebar's toggle is under the scrim.
    click(cx, rig.handle, "sidebar-toggle");
    assert_eq!(asked(cx, rig), None, "a press on the scrim keeps it");
    assert_eq!(open_count(cx, rig), 3);
    assert!(
        has(cx, rig.handle, "sidebar"),
        "and the toggle under the scrim was not pressed"
    );
    // The workspace's key, with the session's ask up, asks about the
    // workspace instead.
    press(cx, rig.handle, "cmd-w");
    press(cx, rig.handle, "cmd-shift-w");
    let (title, body) = asked(cx, rig).expect("the workspace's own ask");
    assert_eq!(title, "Close coco-mcp-inspector?");
    assert_eq!(
        body,
        "2 sessions open in it (1 running); closing stops their turns. It also drops 1 queued \
         message and 1 draft."
    );
    click(cx, rig.handle, "close-ask-no");
    assert_eq!(open_count(cx, rig), 3);
    press(cx, rig.handle, "cmd-w");
    click(cx, rig.handle, "close-ask-no");
    assert_eq!(asked(cx, rig), None, "Keep open keeps it");
    assert_eq!(open_count(cx, rig), 3);
    assert!(
        cx.update(|cx| rig.sessions[1].read(cx).conversation.running()),
        "the turn goes on"
    );

    // The key that asked, pressed again, closes; the neighbour in its
    // workspace comes to the front.
    press(cx, rig.handle, "cmd-w");
    press(cx, rig.handle, "cmd-w");
    assert_eq!(asked(cx, rig), None);
    assert_eq!(open_count(cx, rig), 2, "the session closed");
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(
            shell.sessions().front().map(Entity::entity_id),
            Some(rig.sessions[2].entity_id()),
            "its workspace's other session is in front"
        );
        assert_eq!(
            shell.lists().groups().len(),
            2,
            "its workspace stays listed"
        );
    });
}

/// Nothing going on: closed at once, by its row or its menu. A question
/// waiting asks too, and closing it takes the badge back.
fn closing_at_once_and_a_question(cx: &mut HeadlessAppContext, rig: &Rig) {
    // Nothing going on: closed at once, by its row, without being in front.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    // Its row's menu, on a right click, offers Close above Delete…, and
    // Close on an idle session closes at once.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.right_click(("session", 4_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    let close = words.iter().position(|word| *word == "Close");
    assert!(
        close.is_some() && words.last().map(String::as_str) == Some("Delete…"),
        "{words:?}"
    );
    click(cx, rig.handle, ("menu-item", close.unwrap()));
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(asked(cx, rig), None, "an idle session does not ask");
    assert_eq!(open_count(cx, rig), 1);
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(
            shell.sessions().front().map(Entity::entity_id),
            Some(rig.sessions[0].entity_id()),
            "closing another row leaves the front where it was"
        );
    });

    // A question waiting asks too, and closing it takes the badge back.
    cx.update(|cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.begin_turn("make the shell card say skip", cx);
            session_view.apply_events(bridge_question(7), cx);
        });
    });
    cx.settle();
    assert_eq!(rig.record.borrow().badge, 1, "it waits on you");
    press(cx, rig.handle, "cmd-w");
    let (_, body) = asked(cx, rig).expect("a waiting question asks first");
    assert_eq!(
        body,
        "A question is waiting on you; closing stops the turn without answering it."
    );
    click(cx, rig.handle, "close-ask-yes");
    assert_eq!(open_count(cx, rig), 0);
    assert_eq!(rig.record.borrow().badge, 0, "nothing waits any more");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().groups().len()),
        2,
        "the workspaces stay"
    );
}

/// A workspace closes with its sessions, asking when any is busy, and leaves
/// the sidebar; with none left the window says so.
pub(crate) fn closing_a_workspace(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 1, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, bridge_question(3));
    press(&mut cx, rig.handle, "cmd-shift-w");
    let (title, body) = asked(&mut cx, &rig).expect("a waiting question asks first");
    assert_eq!(title, "Close coco-mcp-inspector?");
    assert_eq!(
        body,
        "2 sessions open in it (1 waiting on you); closing stops their turns."
    );
    click(&mut cx, rig.handle, "close-ask-no");
    assert_eq!(open_count(&mut cx, &rig), 3, "kept");
    press(&mut cx, rig.handle, "cmd-shift-w");
    press(&mut cx, rig.handle, "enter");
    assert_eq!(open_count(&mut cx, &rig), 3, "⏎ keeps it");
    press(&mut cx, rig.handle, "cmd-shift-w");
    press(&mut cx, rig.handle, "cmd-shift-w");
    assert_eq!(open_count(&mut cx, &rig), 1, "both sessions closed with it");
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(shell.lists().groups().len(), 1, "it left the sidebar");
        assert_eq!(shell.lists().groups()[0].path, lulu);
        assert_eq!(shell.sessions().front_index(), 0);
    });
    assert_eq!(rig.record.borrow().badge, 0);
    assert!(!has(&mut cx, rig.handle, ("group", 1_usize)));

    // Idle: no ask. The last workspace takes the window's sessions with it,
    // and the window says there is nothing open.
    // Its header's menu closes it: Close workspace after New session and
    // Reveal folder.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.right_click(("group", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "New session",
            "New session in a worktree",
            "Reveal folder",
            "Edit project…",
            "Archive all done",
            "Close project"
        ]
    );
    click(&mut cx, rig.handle, ("menu-item", 5_usize));
    render(&mut cx, rig.handle);
    assert_eq!(asked(&mut cx, &rig), None);
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(shell.sessions().count(), 0);
        assert!(shell.lists().groups().is_empty());
    });
    assert!(has(&mut cx, rig.handle, "no-workspace"));
    assert!(!has(&mut cx, rig.handle, "composer"));

    // With nothing open the app's own acts are still heard, the way the menu
    // bar asks for them: Help and About open the sheet over the empty window
    // (`⌘,` and `⌘Q` take the same road), and `esc` closes it.
    cx.update(lulu_app::views::on_app_action);
    for act in [Act::Command(Builtin::Keys), Act::About] {
        assert!(!cx.update(|cx| rig.shell.read(cx).sheet_open()));
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.dispatch_action(Box::new(Do(act)), cx);
        })
        .unwrap();
        render(&mut cx, rig.handle);
        assert!(
            cx.update(|cx| rig.shell.read(cx).sheet_open()),
            "{act:?} with no workspace open opens the sheet"
        );
        press(&mut cx, rig.handle, "escape");
        assert!(
            !cx.update(|cx| rig.shell.read(cx).sheet_open()),
            "esc closed it"
        );
    }

    // And the window still hears its keys: `⌘O` opens Open project.
    assert!(!cx.update(|cx| rig.shell.read(cx).project_dialog().opening()));
    press(&mut cx, rig.handle, "cmd-o");
    assert!(
        cx.update(|cx| rig.shell.read(cx).project_dialog().opening()),
        "⌘O with no project open opens Open project"
    );
}
