//! Pinned sessions in the sidebar (`app.md` §7), headless: the Pinned board,
//! a pinned session moving out of its workspace into the section, in pin
//! order, which collapses and is kept so between launches, the keyboard over
//! what is drawn, and Pin and Unpin from a row's menu and the palette over
//! real memory.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, HeadlessAppContext, WindowHandle};
use lulu_app::sessions::SessionRow;
use lulu_app::views::Shell;
use lulu_app::window_state::WindowState;

use super::boards::{capture, has, value_of};
use super::cards::{click, press, render, wait_for};
use super::sessions::{folder, rig, saved, session, Rig};
use super::sidebar::{
    bounds_of, design_rig, design_rows, label_of, memory, notices_of, real_rig_at, right_click,
    wait_for_state, Memory,
};

/// `rows` with the sessions `pins` names pinned, in that order.
fn pinned(mut rows: Vec<SessionRow>, pins: &[&str]) -> Vec<SessionRow> {
    for (at, id) in pins.iter().enumerate() {
        if let Some(row) = rows.iter_mut().find(|row| row.id == *id) {
            row.pinned = Some(at as u64 + 1);
        }
    }
    rows
}

/// The row at `at` of the Pinned section: its title and its meta.
fn pinned_row(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    at: usize,
) -> (String, String) {
    (
        label_of(cx, handle, ("pinned-session", at)),
        value_of(cx, handle, ("pinned-session", at)),
    )
}

/// The titles of the Pinned section's rows, in the order drawn.
fn pinned_titles(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> Vec<String> {
    let mut titles = Vec::new();
    for at in 0..20_usize {
        if !has(cx, handle, ("pinned-session", at)) {
            break;
        }
        titles.push(pinned_row(cx, handle, at).0);
    }
    titles
}

/// The titles of the workspaces' rows, in the order drawn.
fn row_titles(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> Vec<String> {
    let mut titles = Vec::new();
    for at in 0..40_usize {
        if !has(cx, handle, ("session", at)) {
            break;
        }
        titles.push(label_of(cx, handle, ("session", at)));
    }
    titles
}

/// The Pinned board (`app.md` §11): the Sidebar board's window with three
/// sessions pinned (the one in front, one that waits and is in Needs you too,
/// and one from behind its workspace's fold): Pinned under Needs you in pin
/// order, each row naming its workspace with its slot, the one in front with
/// the `accent` bar; the pinned sessions gone from their workspaces' lists;
/// and a pinned row's menu open on Unpin.
pub(crate) fn pinned_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = design_rig(&mut cx);
    let handle = rig.handle;
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            // Pinned in this order: the waiting session and one from behind
            // the fold (a tie, by id), then the session in front.
            shell.set_saved(
                &lulu,
                pinned(design_rows(), &["s-o20", "s-md"]),
                Some("main".to_string()),
            );
            shell.set_saved(
                &coco,
                pinned(
                    saved(&[
                        ("s-bridge", "Refactor the bridge", "1h ago"),
                        ("s-c1", "What is this project about?", "24d ago"),
                    ]),
                    &["s-bridge"],
                ),
                Some("bridge-rewrite".to_string()),
            );
            cx.notify();
        });
    });
    render(&mut cx, handle);

    assert_eq!(label_of(&mut cx, handle, "pinned"), "Pinned");
    assert_eq!(value_of(&mut cx, handle, "pinned"), "open");
    assert_eq!(
        pinned_titles(&mut cx, handle),
        [
            "Refactor the bridge",
            "An older session, number 20",
            "Markdown in the app's own style"
        ],
        "in pin order, not by activity"
    );
    assert_eq!(
        (0..3_usize)
            .map(|at| label_of(&mut cx, handle, ("pinned-workspace", at)))
            .collect::<Vec<_>>(),
        [
            "coco-mcp-inspector",
            "lulu-coding-agent",
            "lulu-coding-agent"
        ]
    );
    // A pinned session that waits is in Needs you too, with its state in both.
    assert_eq!(
        pinned_row(&mut cx, handle, 0).1,
        "waiting on you · bridge-rewrite · 2 commits ahead"
    );
    assert_eq!(rig.needs_row(&mut cx, 1).0, "Refactor the bridge");
    assert!(has(&mut cx, handle, ("pinned-state", 0_usize)));
    assert!(has(&mut cx, handle, ("pinned-git", 2_usize)));
    // The session in front is pinned: its one row, in Pinned, has the bar.
    assert!(selected(&mut cx, handle, ("pinned-session", 2_usize)));
    // The title keeps 120 px and is wider than the workspace's name.
    for at in 0..3_usize {
        let (title, label) = (
            bounds_of(&mut cx, handle, ("pinned-title", at)),
            bounds_of(&mut cx, handle, ("pinned-workspace", at)),
        );
        assert!(label.size.width.as_f32() <= 90.5, "row {at}: {label:?}");
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > label.size.width,
            "row {at}: {title:?} {label:?}"
        );
    }
    // Moved: the workspaces list the others, and their folds count the others.
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "36 more");
    let rows = row_titles(&mut cx, handle);
    for gone in [
        "Markdown in the app's own style",
        "An older session, number 20",
        "Refactor the bridge",
    ] {
        assert!(
            !rows.contains(&gone.to_string()),
            "{gone} left its workspace"
        );
    }
    assert!(rows.contains(&"What is this project about?".to_string()));

    // The pointer on a pinned row: its `…` in the slot's place and its menu
    // open, Unpin after Rename (it is the session's own row).
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("pinned-session", 1_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    click(&mut cx, handle, ("pinned-more", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "Rename",
            "Unpin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ]
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-sidebar-pinned", dark),
    );
}

/// Whether the row `id` is the one in front (its `accent` bar).
fn selected(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: (&'static str, usize),
) -> bool {
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.selected())
            .unwrap_or(false)
    })
    .unwrap()
}

/// The section with two pins: a pinned session leaves its workspace for
/// Pinned and keeps its place there while it runs; it is its own row (the
/// bar when in front, Rename, `⌘1…9`); the heading collapses the section (a
/// click, `←` and `→`), says how many it holds and opens again for the
/// session that comes to the front; the keyboard goes over what is drawn; By
/// time leaves the pins out of its day groups; and an unpinned session goes
/// back to its workspace.
pub(crate) fn a_pinned_session_moves_to_pinned_and_collapses(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &lulu, Some("l-3"), None),
        ]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                pinned(
                    saved(&[
                        ("l-1", "Plan the fold", "now"),
                        ("l-2", "Read the notes", "1h ago"),
                        ("l-3", "Older work", "3h ago"),
                    ]),
                    &["l-3"],
                ),
                Some("main".to_string()),
            );
            shell.set_saved(
                &coco,
                pinned(saved(&[("c-1", "Refactor the bridge", "2h ago")]), &[]),
                None,
            );
        });
    });
    render(&mut cx, handle);
    assert_eq!(pinned_titles(&mut cx, handle), ["Older work"]);

    pinning_moves_a_session(&mut cx, &rig);
    the_keys_go_over_pinned(&mut cx, &rig);
    a_click_and_the_front_open_it(&mut cx, &rig);
    by_time_and_unpinning(&mut cx, &rig);
}

/// Pinned later goes after the first pin and leaves its workspace; a turn in
/// a pinned session moves nothing; in front, its row has the bar.
fn pinning_moves_a_session(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Pinned later goes after it, whatever its activity, and leaves its
    // workspace, which keeps its header.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.pin_session("c-1", true, cx));
    });
    render(cx, handle);
    assert_eq!(
        pinned_titles(cx, handle),
        ["Older work", "Refactor the bridge"]
    );
    assert_eq!(
        row_titles(cx, handle),
        ["Plan the fold", "Read the notes"],
        "the pins left their workspaces"
    );
    assert!(has(cx, handle, ("group", 1_usize)), "the header stays");
    // A turn in a pinned session moves nothing: it keeps its place.
    rig.begin(cx, 1, "more work");
    assert_eq!(
        pinned_titles(cx, handle),
        ["Older work", "Refactor the bridge"]
    );
    assert_eq!(pinned_row(cx, handle, 0).1, "running");
    assert_eq!(row_titles(cx, handle), ["Plan the fold", "Read the notes"]);
    // In front, its row in Pinned has the bar.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(1, window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert!(selected(cx, handle, ("pinned-session", 0_usize)));
    assert!(!selected(cx, handle, ("session", 0_usize)));
}

/// `⌘1…9` and the keyboard go over what is drawn, Pinned first; its heading
/// collapses the section from the keyboard.
fn the_keys_go_over_pinned(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // `⌘1…9` counts the rows as drawn: Pinned's first, then the workspaces'.
    press(cx, handle, "cmd-3");
    assert_eq!(rig.front(cx), 0, "Plan the fold");
    press(cx, handle, "cmd-1");
    assert_eq!(rig.front(cx), 1, "Older work");

    // The keyboard goes over what is drawn: the view button, Pinned's
    // heading, its rows, then the workspace's header and rows.
    press(cx, handle, "cmd-shift-f");
    press(cx, handle, "tab");
    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words())[..2],
        ["Rename".to_string(), "Unpin".to_string()],
        "Pinned's first row, the session's own: Rename, then Unpin"
    );
    press(cx, handle, "escape");
    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words())[..2],
        ["Rename".to_string(), "Pin".to_string()],
        "the workspace's first row, Plan the fold"
    );
    press(cx, handle, "escape");

    // The heading collapses the section from the keyboard: back up to it,
    // `←` collapses and its count says how many it holds; `→` opens it.
    for _ in 0..4 {
        press(cx, handle, "up");
    }
    press(cx, handle, "left");
    assert!(cx.update(|cx| rig.shell.read(cx).lists().pinned_collapsed()));
    assert_eq!(value_of(cx, handle, "pinned"), "collapsed");
    assert_eq!(label_of(cx, handle, "pinned-count"), "2 pinned");
    assert!(!has(cx, handle, ("pinned-session", 0_usize)));
    assert_eq!(row_titles(cx, handle).len(), 2);
    // Collapsed, the keyboard goes from the heading to the workspace's header.
    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words())[..2],
        ["Rename".to_string(), "Pin".to_string()],
        "past the collapsed section, the workspace's first row"
    );
    press(cx, handle, "escape");
    press(cx, handle, "up");
    press(cx, handle, "up");
    press(cx, handle, "right");
    assert!(!cx.update(|cx| rig.shell.read(cx).lists().pinned_collapsed()));
}

/// A click collapses and opens Pinned; a pinned session that comes to the
/// front opens it.
fn a_click_and_the_front_open_it(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // A click collapses and opens it too; a pinned session that comes to the
    // front opens it, so its row is in sight.
    click(cx, handle, "pinned");
    assert!(cx.update(|cx| rig.shell.read(cx).lists().pinned_collapsed()));
    for at in [0, 1] {
        cx.update_window(handle.into(), |_, window, cx| {
            rig.shell
                .update(cx, |shell, cx| shell.switch_to(at, window, cx));
        })
        .unwrap();
    }
    render(cx, handle);
    assert!(!cx.update(|cx| rig.shell.read(cx).lists().pinned_collapsed()));
    assert_eq!(pinned_titles(cx, handle).len(), 2);
}

/// By time has Pinned on top too; with the pins taken off, the sessions go
/// back to their workspaces and the section goes.
fn by_time_and_unpinning(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // By time: Pinned on top there too, and the pins are in no day group.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.show_view(lulu_app::directory::SidebarList::Time, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(
        pinned_titles(cx, handle),
        ["Older work", "Refactor the bridge"]
    );
    assert_eq!(row_titles(cx, handle), ["Plan the fold", "Read the notes"]);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.show_view(lulu_app::directory::SidebarList::Workspaces, window, cx);
        });
    })
    .unwrap();

    // With the pins taken off, the sessions go back to their workspaces, in
    // their places by activity, and the section and its heading go.
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.pin_session("l-3", false, cx);
            shell.pin_session("c-1", false, cx);
        });
    });
    render(cx, handle);
    assert!(!has(cx, handle, "pinned"));
    assert!(!has(cx, handle, ("pinned-session", 0_usize)));
    assert_eq!(
        row_titles(cx, handle),
        [
            "Older work",
            "Plan the fold",
            "Read the notes",
            "Refactor the bridge"
        ]
    );
}

/// `⌘K`, the name of the row `label` typed, and `enter` once the palette has read the sessions
/// and lists the row first: the session in front's own item.
fn run_from_the_palette(cx: &mut HeadlessAppContext, rig: &Rig, label: &str) {
    let handle = rig.handle;
    press(cx, handle, "cmd-k");
    // The palette takes the keyboard on the frame it opens.
    render(cx, handle);
    // The row's name, after its section's `Sessions › `.
    let name = label.rsplit(" › ").next().unwrap_or(label).to_string();
    cx.update_window(handle.into(), |_, window, cx| window.input(&name, cx))
        .unwrap();
    let session_view = rig.sessions[0].clone();
    wait_for(cx, handle, "the palette's row", |cx| {
        cx.update(|cx| {
            session_view.read(cx).palette().is_some_and(|palette| {
                palette
                    .read(cx)
                    .rows()
                    .first()
                    .is_some_and(|row| row.label == label)
            })
        })
    });
    press(cx, handle, "enter");
}

/// Whether the store has `id` pinned.
fn stored_pin(memory: &Memory, id: &'static str) -> Option<bool> {
    let store = Arc::clone(&memory.env.memory);
    memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(10), async move {
            store.session_meta(id).await
        })
        .unwrap()
        .map(|meta| meta.pinned.is_some())
}

/// Pin and Unpin over real memory: from a row's menu (the section shows it at
/// once, the store keeps it, the SDK's words), from a pinned row's own menu,
/// and from the palette for the session in front; archiving takes the pin off.
pub(crate) fn pinning_from_the_menu_and_the_palette(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    assert!(!has(&mut cx, handle, "pinned"), "nothing pinned");

    // The menu of a saved row: Pin after Rename.
    right_click(&mut cx, handle, ("session", 2_usize));
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    assert_eq!(words[..2], ["Rename".to_string(), "Pin".to_string()]);
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(
        pinned_titles(&mut cx, handle),
        ["Plan the sidebar rail"],
        "shown at once"
    );
    assert!(
        !row_titles(&mut cx, handle).contains(&"Plan the sidebar rail".to_string()),
        "it left its workspace"
    );
    wait_for(&mut cx, handle, "the pin", |_| {
        stored_pin(&memory, "w-1") == Some(true)
    });
    wait_for(&mut cx, handle, "the SDK's words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str) == Some("Pinned Plan the sidebar rail")
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().is_pinned("w-1"))
    });
    assert_eq!(pinned_titles(&mut cx, handle), ["Plan the sidebar rail"]);

    // The palette pins the session in front (Read the gitdir pointer).
    run_from_the_palette(&mut cx, &rig, "Sessions › Pin session");
    wait_for(&mut cx, handle, "the pin", |_| {
        stored_pin(&memory, "w-3") == Some(true)
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().is_pinned("w-3"))
    });
    assert_eq!(
        pinned_titles(&mut cx, handle),
        ["Plan the sidebar rail", "Read the gitdir pointer"],
        "after the first pin"
    );
    // Now it offers Unpin, and the pin comes off.
    run_from_the_palette(&mut cx, &rig, "Sessions › Unpin session");
    wait_for(&mut cx, handle, "the pin off", |_| {
        stored_pin(&memory, "w-3") == Some(false)
    });
    wait_for(&mut cx, handle, "the SDK's words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str)
            == Some("Unpinned Read the gitdir pointer")
    });

    // A pinned row is the session's own: Rename, then Unpin.
    right_click(&mut cx, handle, ("pinned-session", 0_usize));
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    assert_eq!(words[..2], ["Rename".to_string(), "Unpin".to_string()]);
    press(&mut cx, handle, "escape");

    // Archiving the pinned session takes its pin off: the section goes.
    right_click(&mut cx, handle, ("pinned-session", 0_usize));
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    let archive = words.iter().position(|word| *word == "Archive").unwrap();
    click(&mut cx, handle, ("menu-item", archive));
    wait_for(&mut cx, handle, "the pin off", |_| {
        stored_pin(&memory, "w-1") == Some(false)
    });
    wait_for(&mut cx, handle, "the section gone", |cx| {
        render(cx, handle);
        !has(cx, handle, "pinned")
    });
}

/// Whether Pinned is collapsed is kept in `app-state.json` and read back at
/// the next launch; opened again, the key is not written.
pub(crate) fn the_pinned_collapse_survives_a_relaunch(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.pin_session("w-1", true, cx));
    });
    render(&mut cx, handle);
    click(&mut cx, handle, "pinned");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.pinned_collapsed
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(text.contains(r#""pinned_collapsed""#), "{text}");

    // The next launch draws it collapsed.
    let (lulu, kept) = (memory.worktree.clone(), state);
    let mut made = None;
    let window = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &lulu, Some("w-3"), None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, kept, window, cx);
                shell.hold_clock_still();
                shell.set_saved(
                    &lulu,
                    pinned(
                        saved(&[("w-3", "Read the gitdir pointer", "1m ago")]),
                        &["w-3"],
                    ),
                    None,
                );
                shell.adopt(first, lulu.clone(), window, cx);
                shell
            });
            made = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, window);
    assert!(cx.update(|cx| made.as_ref().unwrap().read(cx).lists().pinned_collapsed()));
    assert_eq!(value_of(&mut cx, window, "pinned"), "collapsed");
    assert!(!has(&mut cx, window, ("pinned-session", 0_usize)));

    // Opened again, nothing is written for it.
    click(&mut cx, handle, "pinned");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state: WindowState = wait_for_state(&mut cx, handle, &memory.state, |state| {
        !state.pinned_collapsed
    });
    assert!(!state.pinned_collapsed);
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(!text.contains("pinned"), "{text}");
}
