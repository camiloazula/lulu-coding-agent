//! The sidebar (`app.md` §7), headless: its boards (full, and the rail of
//! state icons under 1180 px), the window's tick stepping in a background
//! session with nothing else redrawing, Needs you and the fold, the drag that arranges
//! workspaces and what the window keeps of it, the branch of a worktree, and
//! the words of a search marked in their quote.

use crate::Settle as _;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::SessionMemory;
use agent::AgentEvent;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::settings::Saver;
use lulu_app::theme::Role;
use lulu_app::views::{Env, Shell, Workspace};
use lulu_app::window_state::{self, WindowState};

use super::boards::{capture, has, value_of};
use super::cards::{click, cmd_click, press, render, shift_click, wait_for};
use super::sessions::{bridge_question, folder, folder_dir, rig, saved, session, Rig};
use super::theme::Part;

/// The text of the element `id`: its accessible label.
pub(crate) fn label_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> String {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
            .unwrap_or_default()
    })
    .unwrap()
}

/// A turn that ends: the answer, the figures, idle.
pub(crate) fn finish_turn(rig: &Rig, cx: &mut HeadlessAppContext, at: usize, prompt: &str) {
    rig.begin(cx, at, prompt);
    rig.play(
        cx,
        at,
        vec![
            super::boards::text("Done."),
            AgentEvent::Done {
                input_tokens: 100,
                output_tokens: 10,
            },
            AgentEvent::TurnIdle,
        ],
    );
}

/// The boards' two workspaces with a session in each state: the empty one in
/// front, one running, one waiting, one stopped early, and two that ended
/// while nobody looked and one stopped early unseen (two turns in the lulu
/// workspace, two in the coco one).
fn states(cx: &mut HeadlessAppContext, width: f32) -> Rig {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(cx, width, 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
            session(window, cx, &lulu, Some("s-1"), None),
            session(window, cx, &lulu, Some("s-2"), None),
        ]
    });
    rig.begin(cx, 1, "make the shell card say skip");
    rig.play(
        cx,
        1,
        vec![super::boards::read("c1", super::cards::SHELL_RS)],
    );
    rig.begin(cx, 2, "refactor the bridge");
    rig.play(cx, 2, bridge_question(3));
    finish_turn(&rig, cx, 3, "headless screenshot flows");
    finish_turn(&rig, cx, 3, "and the light ones");
    rig.begin(cx, 4, "chips take syntax colours");
    rig.play(
        cx,
        4,
        vec![
            AgentEvent::Error {
                message: "connection refused".to_string(),
                source: agent::AgentErrorSource::Run,
            },
            AgentEvent::TurnIdle,
        ],
    );
    finish_turn(&rig, cx, 5, "paste a long text");
    rig
}

/// What Needs you lists in [`states`], newest activity first (the held clock
/// gives every session that did something one moment, so a tie keeps the order
/// of each workspace's list): the title, the meta (the words of the row's
/// tooltip) and the workspace the row names where it names one.
const NEEDS_STATES: [(&str, &str, &str); 4] = [
    (
        "Chips take syn_* colours",
        "stopped early",
        "lulu-coding-agent",
    ),
    ("Long paste as a chip", "done", "lulu-coding-agent"),
    (
        "Refactor the bridge",
        "waiting on you",
        "coco-mcp-inspector",
    ),
    ("Headless screenshot flows", "done", "coco-mcp-inspector"),
];

/// The two boards of the sidebar: the full one at 1440 px
/// ([`design_board`]) and the rail of state icons the window shows under
/// 1180 px: Needs you's rows first, then each workspace's initial and its open
/// sessions.
pub(crate) fn boards(mut cx: HeadlessAppContext, out: &Path, dark: bool, narrow: bool) {
    if !narrow {
        design_board(cx, out, dark);
        return;
    }
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = states(&mut cx, 1100.);
    render(&mut cx, rig.handle);
    // Needs you's rows first: what waits on you, stopped early or ended unseen,
    // across both workspaces.
    let needs: Vec<(String, String)> = (0..4).map(|at| rig.needs_row(&mut cx, at)).collect();
    assert_eq!(
        needs,
        NEEDS_STATES
            .map(|(title, meta, workspace)| (title.to_string(), format!("{meta} · {workspace}"))),
        "{needs:?}"
    );
    assert!(
        !has(&mut cx, rig.handle, ("needs-workspace", 0_usize)),
        "the rail draws no label: its value carries the workspace"
    );
    assert!(!has(&mut cx, rig.handle, ("needs-session", 4_usize)));
    // Then each workspace's open sessions, newest activity first.
    let rows: Vec<(String, String)> = (0..6).map(|at| rig.row(&mut cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    assert_eq!(words(0), ("New session", "now"), "{rows:?}");
    assert_eq!(words(1), ("Shell card says esc skip", "running"));
    assert_eq!(words(2), ("Chips take syn_* colours", "stopped early"));
    assert_eq!(words(3), ("Long paste as a chip", "done"));
    assert_eq!(words(4), ("Refactor the bridge", "waiting on you"));
    assert_eq!(words(5), ("Headless screenshot flows", "done"));
    for at in 0..6_usize {
        assert!(has(&mut cx, rig.handle, ("session-state", at)));
    }
    for at in 0..4_usize {
        assert!(has(&mut cx, rig.handle, ("needs-state", at)));
    }
    assert!(
        !has(&mut cx, rig.handle, ("unread", 0_usize)),
        "no count on a workspace: Needs you says which"
    );
    assert_eq!(cx.update(|cx| rig.shell.read(cx).compact()), narrow);
    assert_eq!(has(&mut cx, rig.handle, "rail-hide"), narrow);
    assert!(
        has(&mut cx, rig.handle, "sidebar"),
        "the rail is the sidebar, narrower"
    );
    assert_eq!(has(&mut cx, rig.handle, "search"), !narrow);
    assert_eq!(has(&mut cx, rig.handle, ("new-session", 0_usize)), !narrow);
    capture(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named(
            if narrow {
                "app-sidebar-narrow"
            } else {
                "app-sidebar"
            },
            dark,
        ),
    );
}

/// The sessions of the design board's first workspace, as the memory
/// capability lists them: forty-four, eleven of them in the last week and
/// thirty-three older, so that the list shows six and folds thirty-eight.
/// They are read by the app's own code from timestamps.
pub(crate) fn design_rows() -> Vec<lulu_app::sessions::SessionRow> {
    let mut list: Vec<(String, String, String)> = [
        ("s-md", "Markdown in the app's own style", "now"),
        ("s-explain", "Explain capabilities/", "1m ago"),
        ("s-sidebar", "Sidebar sessions design", "3m ago"),
        ("s-t1", "What files did I just link?", "2h ago"),
        ("s-t2", "Shell card says esc skip", "4h ago"),
        ("s-t3", "Chips take syn_* colours", "9h ago"),
        ("s-y1", "Long paste as a chip", "yesterday"),
        ("s-y2", "Revert told to the model", "yesterday"),
        ("s-w1", "Explain this project in ten lines", "2d ago"),
        ("s-w2", "Image read: the sidebar dots", "3d ago"),
        ("s-w3", "Capabilities with Groq", "5d ago"),
    ]
    .iter()
    .map(|(id, title, when)| ((*id).to_string(), (*title).to_string(), (*when).to_string()))
    .collect();
    list.extend((1..=33).map(|n| {
        (
            format!("s-o{n}"),
            format!("An older session, number {n}"),
            format!("{}d ago", 7 + n),
        )
    }));
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    let mut rows = saved(&borrowed);
    // Two of them ran in a worktree of their own: the state of that folder,
    // not the workspace's, and the branch in the tooltip.
    for (id, name, branch) in [
        ("s-t3", WORKTREE_CLEAN, "lulu/syn-colours"),
        ("s-t1", WORKTREE_AHEAD, "lulu/link-files"),
    ] {
        if let Some(row) = rows.iter_mut().find(|row| row.id == id) {
            row.tree = Some(lulu_app::sessions::Tree {
                folder: super::boards::repo_dir().join(".lulu/worktrees").join(name),
                branch: Some(branch.to_string()),
            });
        }
    }
    rows
}

/// Where the light on the running title stands on the board: the head of the
/// glint, on `ain` of `Explain capabilities/`.
const LIGHT_AT: u32 = 6;

/// The board's two worktrees: one clean, one with commits not pushed.
const WORKTREE_CLEAN: &str = "ab12cd34";
const WORKTREE_AHEAD: &str = "ef56ab78";

/// Where the board's folders stand with git: the lulu workspace has three
/// files changed, the coco one two commits not pushed, one worktree is clean
/// and the other has two commits of its own. Every state of a row's git icon is
/// on the board.
pub(crate) fn board_git(shell: &mut Shell, lulu: &Path, coco: &Path) {
    let status = |branch: &str, changed: usize, ahead: usize| agent::worktree::Status {
        branch: Some(branch.to_string()),
        changed,
        ahead,
    };
    shell.set_git(lulu, Some(status("main", 3, 0)));
    shell.set_git(coco, Some(status("bridge-rewrite", 0, 2)));
    shell.set_git(
        &lulu.join(".lulu/worktrees").join(WORKTREE_CLEAN),
        Some(status("lulu/syn-colours", 0, 0)),
    );
    shell.set_git(
        &lulu.join(".lulu/worktrees").join(WORKTREE_AHEAD),
        Some(status("lulu/link-files", 0, 2)),
    );
}

/// The window of the Sidebar board: Needs you with a session that ended and
/// one that waits, the first workspace's sessions (one running, one ended, the
/// one in front) with the newest six and `▸ 38 more`, the second workspace's
/// with its waiting session, and the window behind, so that no card is over
/// the sidebar.
pub(crate) fn design_rig(cx: &mut HeadlessAppContext) -> Rig {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &lulu, Some("s-explain"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-t2"), None),
        ]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, design_rows(), Some("main".to_string()));
            shell.set_saved(
                &coco,
                saved(&[
                    ("s-bridge", "Refactor the bridge", "1h ago"),
                    ("s-c1", "What is this project about?", "24d ago"),
                ]),
                Some("bridge-rewrite".to_string()),
            );
            board_git(shell, &lulu, &coco);
        });
    });
    rig.begin(cx, 1, "explain capabilities");
    rig.play(
        cx,
        1,
        vec![super::boards::read("c1", super::cards::SHELL_RS)],
    );
    // The light on the running title is caught mid-sweep, on a few letters.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |ws, cx| {
            ws.hold_light(LIGHT_AT);
            cx.notify();
        });
    });
    // The window is behind, as it is for the whole board: the system
    // announces the question (a recorded notification), and no card is over
    // the sidebar.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.begin(cx, 2, "refactor the bridge");
    rig.play(cx, 2, bridge_question(3));
    // A fourth session ended while nobody looked.
    finish_turn(&rig, cx, 3, "say skip, not leave out");
    let handle = rig.handle;
    render(cx, handle);
    assert!(
        cx.update(|cx| rig.shell.read(cx).announced().is_empty()),
        "no card over the board"
    );
    rig
}

/// The board of the design "Sessions in the sidebar" (`app.md` §11): Needs you
/// on top (a session that ended and one that waits, each with its workspace),
/// then the first workspace's sessions in one list by last activity (the one
/// running and the one that ended first, the one in front after them, one being
/// renamed in its row) with the newest six and `▸ 38 more`, the second
/// workspace with its waiting session, a row with the pointer on it and its
/// menu open on Delete…, both panel toggles in the window's corners and the
/// review pane's tooltip showing.
#[allow(clippy::too_many_lines, reason = "one board, read top to bottom")]
fn design_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = design_rig(&mut cx);
    let handle = rig.handle;

    // Needs you: the session that ended and the one that waits, each naming its
    // workspace; a mirror, so both stay in their workspaces.
    assert_eq!(label_of(&mut cx, handle, "needs-you"), "Needs you");
    assert_eq!(value_of(&mut cx, handle, "needs-you"), "2");
    assert_eq!(label_of(&mut cx, handle, "needs-count"), "2 need you");
    assert_eq!(
        rig.needs_row(&mut cx, 0),
        (
            "Shell card says esc skip".to_string(),
            "done · main · 3 files changed".to_string()
        )
    );
    assert_eq!(
        rig.needs_row(&mut cx, 1),
        (
            "Refactor the bridge".to_string(),
            "waiting on you · bridge-rewrite · 2 commits ahead".to_string()
        )
    );
    // A session that needs you has its state's icon in the slot, not the git
    // icon its folder would give it.
    for at in 0..2_usize {
        assert!(has(&mut cx, handle, ("needs-state", at)));
        assert!(!has(&mut cx, handle, ("needs-git", at)));
    }
    assert_eq!(rig.needs_workspace(&mut cx, 0), "lulu-coding-agent");
    assert_eq!(rig.needs_workspace(&mut cx, 1), "coco-mcp-inspector");
    assert!(!has(&mut cx, handle, ("needs-session", 2_usize)));
    // A mirrored row gives its workspace's name up to the title, never the
    // title to the name: the label is no wider than 90 px, and the title, which
    // says which session wants you, keeps at least 120 px and is wider than it.
    for at in 0..2_usize {
        let (title, label) = (
            bounds_of(&mut cx, handle, ("needs-title", at)),
            bounds_of(&mut cx, handle, ("needs-workspace", at)),
        );
        assert!(label.size.width.as_f32() <= 90.5, "row {at}: {label:?}");
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > label.size.width,
            "row {at}: the title keeps 120 px and is wider than the label: {title:?} {label:?}"
        );
    }

    // The rows: one list per workspace by last activity, open or saved alike,
    // the newest six and a fold for the rest, and no day heading anywhere.
    let rows: Vec<(String, String)> = (0..8).map(|at| rig.row(&mut cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    assert_eq!(
        words(0),
        ("Explain capabilities/", "running · main · 3 files changed")
    );
    assert_eq!(
        words(1),
        ("Shell card says esc skip", "done · main · 3 files changed")
    );
    assert_eq!(
        words(2),
        (
            "Markdown in the app's own style",
            "just now · main · 3 files changed"
        )
    );
    assert_eq!(
        words(3),
        ("Sidebar sessions design", "3m ago · main · 3 files changed")
    );
    assert_eq!(
        words(4),
        (
            "What files did I just link?",
            "2h ago · lulu/link-files · 2 commits ahead"
        ),
        "a worktree with commits of its own: its branch and its count, not the workspace's"
    );
    assert_eq!(
        words(5),
        ("Chips take syn_* colours", "9h ago · lulu/syn-colours"),
        "a clean worktree: the whole branch after the time, in its tooltip"
    );
    assert_eq!(
        words(6),
        (
            "Refactor the bridge",
            "waiting on you · bridge-rewrite · 2 commits ahead"
        )
    );
    assert_eq!(
        words(7),
        (
            "What is this project about?",
            "24 days ago · bridge-rewrite · 2 commits ahead"
        )
    );
    // The slot at the right end: a state that needs you takes it over (done,
    // waiting); every other row has the git icon of its folder, which is
    // `warn`, `ahead` and `hint` as the folder is changed, ahead or clean, and
    // a row in its own workspace's list names no workspace.
    for (at, git) in [
        (0_usize, true),
        (1, false),
        (2, true),
        (4, true),
        (5, true),
        (6, false),
        (7, true),
    ] {
        assert_eq!(
            has(&mut cx, handle, ("session-git", at)),
            git,
            "row {at} holds the git icon: {git}"
        );
        assert_eq!(
            has(&mut cx, handle, ("session-state", at)),
            !git,
            "row {at}"
        );
    }
    assert!(!has(&mut cx, handle, ("session-workspace", 5_usize)));
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            (("session-git", 0_usize).into(), Part::Whole, Role::Warn),
            (("session-git", 2_usize).into(), Part::Whole, Role::Warn),
            (("session-git", 4_usize).into(), Part::Whole, Role::Ahead),
            (("session-git", 5_usize).into(), Part::Whole, Role::Hint),
            (("session-git", 7_usize).into(), Part::Whole, Role::Ahead),
            (("session-state", 1_usize).into(), Part::Whole, Role::Ok),
            (("session-state", 6_usize).into(), Part::Whole, Role::Warn),
        ],
    );
    // The running title has the light on `ain`; no other title has any.
    assert_eq!(cx.update(|cx| rig.shell.read(cx).glow(1)), Some(6));
    let lit = |cx: &mut HeadlessAppContext, at: usize| {
        super::theme::shows_role(cx, handle, ("session-title", at).into(), Role::Glint)
    };
    assert!(lit(&mut cx, 0) > 0, "the light is on the running title");
    for at in 1..6_usize {
        assert_eq!(lit(&mut cx, at), 0, "row {at} has no light");
    }
    for at in 0..8_usize {
        assert!(!has(&mut cx, handle, ("span", at)), "no day heading");
    }
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "38 more");
    assert!(!has(&mut cx, handle, ("fold", 1_usize)), "two are few");
    assert!(!has(&mut cx, handle, ("session", 8_usize)), "no more rows");
    assert!(has(&mut cx, handle, "sidebar-toggle"));
    assert!(has(&mut cx, handle, "pane-toggle"));

    // The newest saved session is being renamed: its title is a field.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.rename_session("s-sidebar", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("session-rename", 3_usize)));
    assert!(!has(&mut cx, handle, ("session-title", 3_usize)));

    // The pointer is on a saved row of the second workspace; its menu is open
    // on Delete…, below the fold of the first, which stays in sight.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.open_menu_of("s-c1", window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    press(&mut cx, handle, "up");
    assert!(cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        [
            "Rename",
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ]
    );
    // The review pane's toggle shows what it does and its key.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("pane-toggle", cx);
    })
    .unwrap();
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(250));
        cx.settle();
        render(&mut cx, handle);
    }
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-sidebar", dark),
    );
}

/// Under 1180 px the sidebar is a rail of state icons: the same rows with
/// the same words behind them, a click that opens the session, `⌘B` that
/// hides it and brings it back, and a search that opens the palette.
pub(crate) fn the_rail(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1100.);
    assert!(cx.update(|cx| rig.shell.read(cx).compact()));
    assert!(has(&mut cx, rig.handle, "rail-hide"));
    assert!(!has(&mut cx, rig.handle, "search"), "no field in the rail");
    // Each row keeps its title and its words for the screen reader, and the
    // state icon is there for the ones that have a state. Needs you's rows
    // come first.
    let needs: Vec<(String, String)> = (0..4).map(|at| rig.needs_row(&mut cx, at)).collect();
    assert_eq!(
        needs,
        NEEDS_STATES
            .map(|(title, meta, workspace)| (title.to_string(), format!("{meta} · {workspace}")))
    );
    let rows: Vec<(String, String)> = (0..6).map(|at| rig.row(&mut cx, at)).collect();
    assert_eq!(rows[0].1, "now");
    assert_eq!(
        rows[1],
        ("Shell card says esc skip".into(), "running".into())
    );
    assert_eq!(rows[2].1, "stopped early");
    assert_eq!(rows[3].1, "done");
    assert_eq!(rows[4].1, "waiting on you");
    assert_eq!(rows[5].1, "done");
    assert_eq!(
        value_of(&mut cx, rig.handle, ("group", 0_usize)),
        "main",
        "a workspace's branch is its value"
    );
    assert_eq!(
        label_of(&mut cx, rig.handle, ("group", 0_usize)),
        "lulu-coding-agent"
    );
    // A click on a row brings its session to the front, in Needs you or in
    // its workspace.
    assert_eq!(rig.front(&mut cx), 0);
    click(&mut cx, rig.handle, ("needs-session", 2_usize));
    assert_eq!(rig.front(&mut cx), 2, "the waiting session");
    // Looking at the one that ended clears its mark, and with it its row in
    // Needs you.
    assert!(has(&mut cx, rig.handle, ("needs-session", 2_usize)));
    click(&mut cx, rig.handle, ("session", 5_usize));
    assert_eq!(rig.front(&mut cx), 3);
    assert!(
        !has(&mut cx, rig.handle, ("needs-session", 3_usize)),
        "three rows are left in Needs you"
    );
    assert_eq!(
        rig.needs_row(&mut cx, 2).1,
        "waiting on you · coco-mcp-inspector"
    );

    // `⌘B` hides it; the toggle in the gutter brings it back.
    press(&mut cx, rig.handle, "cmd-b");
    assert!(!has(&mut cx, rig.handle, "rail-hide"));
    assert!(has(&mut cx, rig.handle, "gutter"));
    click(&mut cx, rig.handle, "show-sidebar");
    assert!(has(&mut cx, rig.handle, "rail-hide"));
    click(&mut cx, rig.handle, "rail-hide");
    assert!(!has(&mut cx, rig.handle, "rail-hide"));
    press(&mut cx, rig.handle, "cmd-b");
    assert!(has(&mut cx, rig.handle, "rail-hide"));

    // It has no field: the search is the palette's Sessions group.
    assert!(!has(&mut cx, rig.handle, "palette-overlay"));
    click(&mut cx, rig.handle, "rail-search");
    assert!(has(&mut cx, rig.handle, "palette-overlay"));
    press(&mut cx, rig.handle, "escape");

    // Open workspace stays with the list in the rail too, under its search.
    assert!(
        has(&mut cx, rig.handle, "rail-open-workspace"),
        "the rail keeps Open workspace"
    );
}

/// A workspace that has no `hold_clock_still`: its tick runs.
fn ticking(
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
    path: &Path,
    id: &str,
) -> Entity<Workspace> {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    cx.new(|cx| {
        let mut ws = Workspace::new(
            None,
            None,
            Facts::new(agent::Config::default(), Some(model)),
            path.to_path_buf(),
            window,
            cx,
        );
        ws.set_sessions(Vec::new(), Some(id.to_string()));
        ws
    })
}

/// The running session's window tick steps once every 80 ms in the session's
/// own workspace; the shell, and with it the sidebar, is drawn only for the
/// ticks that move the light on that session's title: one draw for each step of
/// the sweep, none while the light rests, none while the sidebar is hidden,
/// none while nothing runs. The session in front is drawn from its cache
/// whatever the sidebar does (counted by its own renders).
pub(crate) fn the_light_sweeps_a_running_title(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-1"), None),
            ticking(window, cx, &coco, "s-bridge"),
        ]
    });
    let drawn = Rc::new(Cell::new(0_usize));
    let seen = Rc::clone(&drawn);
    let _watch = cx.update(|cx| cx.observe(&rig.shell, move |_, _| seen.set(seen.get() + 1)));
    let ticks = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.sessions[1].read(cx).tick());
    let glow = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).glow(1));
    // What the front session was drawn: a draw as the window makes one after
    // a notification, not the refreshing one a test's `render` makes.
    let front = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.sessions[0].read(cx).renders());
    let draw = |cx: &mut HeadlessAppContext| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    };
    let step = Duration::from_millis(80);
    let advance = |cx: &mut HeadlessAppContext| {
        cx.advance_clock(step);
        cx.settle();
        draw(cx);
    };

    // Nothing runs: nothing is drawn for a second, and there is no light.
    drawn.set(0);
    cx.advance_clock(Duration::from_secs(1));
    cx.settle();
    draw(&mut cx);
    assert_eq!(
        (ticks(&mut cx), drawn.get(), glow(&mut cx)),
        (0, 0, None),
        "an idle window is still"
    );

    // The second session runs in the background: the light enters at the first
    // letter of "Refactor the bridge" (the one draw for that), then each tick
    // moves it one letter and is one draw of the shell; the session in front
    // is not drawn for any of them.
    rig.begin(&mut cx, 1, "refactor the bridge");
    draw(&mut cx);
    assert_eq!(
        glow(&mut cx),
        Some(0),
        "the light enters at the first letter"
    );
    drawn.set(0);
    let before = front(&mut cx);
    for expected in 1..=3_u32 {
        advance(&mut cx);
        assert_eq!(ticks(&mut cx), expected, "one step at each tick");
        assert_eq!(glow(&mut cx), Some(expected as usize), "the light moves on");
        assert_eq!(
            drawn.get(),
            expected as usize,
            "the shell is drawn once for each step of the light"
        );
        assert_eq!(
            front(&mut cx),
            before,
            "the session in front is drawn from its cache"
        );
    }

    // With the sidebar hidden the light moves on and nothing is drawn for it;
    // shown again, it is where it has got to.
    press(&mut cx, rig.handle, "cmd-b");
    drawn.set(0);
    for _ in 0..5 {
        advance(&mut cx);
    }
    assert_eq!(ticks(&mut cx), 8);
    assert_eq!(glow(&mut cx), Some(8), "the light moves on, unseen");
    assert_eq!(drawn.get(), 0, "no draw for a sidebar that is not there");
    press(&mut cx, rig.handle, "cmd-b");
    drawn.set(0);

    // The rest of the sweep: a draw for each step, until the light has left
    // the last letter; then it rests, and a resting light draws nothing for as
    // long as it rests, then comes round again with one draw.
    let mut resting = 0;
    let mut longest = 0;
    let mut sweeps = 0;
    let front_before = front(&mut cx);
    for _ in 0..130 {
        let (then, tick) = (glow(&mut cx), ticks(&mut cx));
        drawn.set(0);
        advance(&mut cx);
        let now = glow(&mut cx);
        assert_eq!(ticks(&mut cx), tick + 1);
        assert_eq!(
            drawn.get(),
            usize::from(now != then),
            "tick {}: the light went from {then:?} to {now:?}",
            tick + 1
        );
        if now.is_none() {
            resting += 1;
            longest = longest.max(resting);
        } else {
            resting = 0;
            sweeps += usize::from(then.is_none());
        }
    }
    assert_eq!(
        longest, 41,
        "the light rests for 41 ticks (about three seconds)"
    );
    assert_eq!(sweeps, 2, "it came round again after each rest");
    assert_eq!(ticks(&mut cx), 138, "the tick counts on");
    // Over those 130 ticks (10.4 s) the session in front was drawn for its
    // caret's blink (twice a second at most), never for a tick or a step of
    // the light.
    let drawn_in_front = front(&mut cx) - front_before;
    assert!(
        drawn_in_front <= 2 * 10_400 / 500,
        "the session in front was drawn {drawn_in_front} times in 130 ticks"
    );

    // The session in front is drawn again when it is itself notified.
    let before = front(&mut cx);
    cx.update(|cx| rig.sessions[0].update(cx, |_, cx| cx.notify()));
    draw(&mut cx);
    assert_eq!(front(&mut cx), before + 1, "its own notification draws it");

    // The turn ends: the light goes out, and with it everything.
    rig.play(
        &mut cx,
        1,
        vec![
            super::boards::text("Done."),
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
    draw(&mut cx);
    assert_eq!(glow(&mut cx), None, "no turn, no light");
    drawn.set(0);
    let stopped = ticks(&mut cx);
    cx.advance_clock(Duration::from_secs(2));
    cx.settle();
    draw(&mut cx);
    assert_eq!((ticks(&mut cx), drawn.get()), (stopped, 0), "still again");

    // The next turn starts the light over at the first letter, wherever the
    // window's tick has got to.
    rig.begin(&mut cx, 1, "refactor it again");
    draw(&mut cx);
    assert_eq!(
        glow(&mut cx),
        Some(0),
        "each turn's light starts at the first letter"
    );
    advance(&mut cx);
    assert_eq!(glow(&mut cx), Some(1));
}

/// A worktree that comes into a workspace's list (a saved list that lands after
/// the window was open, a session restored from Archived) is a folder to read:
/// it is among the folders with no state yet until it has one, and a folder
/// already read is not.
pub(crate) fn a_worktree_that_comes_into_the_list_is_a_folder_to_read(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let unread =
        |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).unread_git_folders());
    let given = agent::worktree::Status {
        branch: Some("main".to_string()),
        changed: 0,
        ahead: 0,
    };
    // Both workspaces are folders to read, until they are read.
    assert_eq!(unread(&mut cx), [lulu.clone(), coco.clone()]);
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_git(&lulu, Some(given.clone()));
            shell.set_git(&coco, Some(given.clone()));
        });
    });
    assert!(unread(&mut cx).is_empty(), "everything listed is read");

    // The list lands with a session that ran in a worktree: its folder is the
    // one to read, and only it.
    let tree = lulu.join(".lulu/worktrees").join(WORKTREE_AHEAD);
    let mut rows = design_rows();
    rows.truncate(5);
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, rows, Some("main".to_string()));
        });
    });
    assert_eq!(unread(&mut cx), std::slice::from_ref(&tree));
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_git(&tree, Some(given));
        });
    });
    assert!(unread(&mut cx).is_empty());
}

/// The folder a session's row is read in is the sidebar's own spelling of it,
/// whatever spelling the session's folder has: a workspace listed under its
/// real path, a session opened through a symbolic link to it.
pub(crate) fn a_session_through_a_link_is_read_in_the_workspaces_folder(
    mut cx: HeadlessAppContext,
) {
    let lulu = super::boards::repo();
    let link = super::golden::scratch().join("lulu-link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&lulu, &link).unwrap();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &link, Some("s-1"), None)]
    });
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .session(0)
            .map(|ws| ws.read(cx).folder().to_path_buf())),
        Some(link.clone()),
        "the session was opened through the link"
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).git_folder_of(0)),
        Some(lulu.clone()),
        "its row is read in the folder the sidebar lists"
    );
    assert!(cx.update(|cx| rig.shell.read(cx).unread_git_folders().contains(&lulu)));
    let _ = std::fs::remove_file(&link);
}

/// A running session's title that is longer than its row is cut with the
/// light mid-sweep: where the light is on letters that are drawn, they are lit;
/// where it is past the cut, nothing breaks and nothing is lit.
pub(crate) fn a_long_running_title_is_cut_with_the_light_on_it(mut cx: HeadlessAppContext) {
    const TITLE: &str = "Rework every one of the sidebar rows so that a title this long is cut where the row ends and nowhere else";
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-long"), None)]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[("s-long", TITLE, "now")]),
                Some("main".to_string()),
            );
        });
    });
    rig.begin(&mut cx, 0, "rework the sidebar rows");
    let light = |cx: &mut HeadlessAppContext, head: u32| {
        cx.update(|cx| {
            rig.sessions[0].update(cx, |ws, cx| {
                ws.hold_light(head);
                cx.notify();
            });
        });
        render(cx, handle);
        (
            cx.update(|cx| rig.shell.read(cx).glow(0)),
            super::theme::shows_role(cx, handle, ("session-title", 0_usize).into(), Role::Glint),
        )
    };
    // Mid-sweep over letters that are drawn.
    let (head, lit) = light(&mut cx, 8);
    assert_eq!(head, Some(8));
    assert!(lit > 0, "the light is on the letters that fit");
    // Past the cut: the title is wider than its row, the light is on letters
    // that are not drawn, and the row is as wide as it was.
    let width = bounds_of(&mut cx, handle, ("session-title", 0_usize))
        .size
        .width;
    let (head, lit) = light(&mut cx, 90);
    assert_eq!(head, Some(90));
    assert_eq!(lit, 0, "letters that are cut are not drawn, lit or not");
    assert_eq!(
        bounds_of(&mut cx, handle, ("session-title", 0_usize))
            .size
            .width,
        width,
        "the light does not change the row"
    );
    // And the light that leaves the title's last letter is gone.
    let letters = TITLE.chars().count() as u32;
    let (head, lit) = light(&mut cx, letters + 5);
    assert_eq!((head, lit), (None, 0));
}

/// The row number of the session titled `title` among the rows drawn.
fn row_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, title: &str) -> usize {
    (0..20_usize)
        .find(|at| label_of(cx, handle, ("session", *at)) == title)
        .expect("a row with that title")
}

/// A row's slot (`app.md` §7) holds the icon of a state that needs you, else
/// the git icon of the folder the session works in, else nothing: a running
/// session has no ring there (its title carries the light), an idle one in a
/// folder that is not a repository has nothing, and a state that needs you
/// wins over the git icon. Under the pointer the `…` is drawn in its place.
pub(crate) fn the_slot_holds_a_needs_you_icon_else_the_git_icon(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1440.);
    let handle = rig.handle;
    let (lulu, coco) = (super::boards::repo_dir(), folder_dir("coco-mcp-inspector"));
    let state_of = |changed: usize, ahead: usize| agent::worktree::Status {
        branch: Some("main".to_string()),
        changed,
        ahead,
    };
    let git = |cx: &mut HeadlessAppContext, lulu_at: Option<(usize, usize)>, coco_at| {
        cx.update(|cx| {
            rig.shell.update(cx, |shell, cx| {
                shell.set_git(&lulu, lulu_at.map(|(c, a)| state_of(c, a)));
                shell.set_git(&coco, coco_at);
                cx.notify();
            });
        });
        render(cx, handle);
    };

    // The lulu folder has changes, the coco folder is clean.
    git(&mut cx, Some((2, 0)), Some(state_of(0, 0)));
    let running = row_of(&mut cx, handle, "Shell card says esc skip");
    let fresh = row_of(&mut cx, handle, "New session");
    let stopped = row_of(&mut cx, handle, "Chips take syn_* colours");
    let waiting = row_of(&mut cx, handle, "Refactor the bridge");
    let done = row_of(&mut cx, handle, "Headless screenshot flows");
    for at in [running, fresh] {
        assert!(has(&mut cx, handle, ("session-git", at)), "row {at}");
    }
    for at in [stopped, waiting, done] {
        assert!(has(&mut cx, handle, ("session-state", at)), "row {at}");
        assert!(!has(&mut cx, handle, ("session-git", at)), "row {at}");
    }
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            // Running: the git icon, in `warn` for changed files, no ring.
            (("session-git", running).into(), Part::Whole, Role::Warn),
            (("session-git", fresh).into(), Part::Whole, Role::Warn),
            // The states that need you, in their own colours.
            (("session-state", stopped).into(), Part::Whole, Role::Warn),
            (("session-state", waiting).into(), Part::Whole, Role::Warn),
            (("session-state", done).into(), Part::Whole, Role::Ok),
        ],
    );

    // Clean is `hint`; ahead is `ahead` (a violet), also under a session that
    // is running.
    git(&mut cx, Some((0, 0)), Some(state_of(0, 3)));
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            (("session-git", running).into(), Part::Whole, Role::Hint),
            (("session-git", fresh).into(), Part::Whole, Role::Hint),
        ],
    );
    // Changed files outrank commits not pushed.
    git(&mut cx, Some((1, 5)), Some(state_of(0, 3)));
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[(("session-git", running).into(), Part::Whole, Role::Warn)],
    );
    git(&mut cx, Some((0, 4)), Some(state_of(0, 3)));
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[(("session-git", running).into(), Part::Whole, Role::Ahead)],
    );

    // Not a repository (or not read yet): nothing in the slot of a running or
    // an idle session, and the states that need you still show.
    git(&mut cx, None, None);
    for at in [running, fresh, stopped, waiting, done] {
        assert!(!has(&mut cx, handle, ("session-git", at)), "row {at}");
        assert!(has(&mut cx, handle, ("session-state", at)), "row {at}");
    }
    for at in [running, fresh] {
        assert!(
            super::theme::is_blank(&mut cx, handle, ("session-state", at).into()),
            "row {at}: a session that runs has no ring in the slot, and an idle one in a non-repository nothing"
        );
    }
    for at in [stopped, done] {
        assert!(
            !super::theme::is_blank(&mut cx, handle, ("session-state", at).into()),
            "row {at}"
        );
    }

    // Under the pointer the `…` is drawn where the slot was: the icon is gone.
    git(&mut cx, Some((2, 0)), Some(state_of(0, 0)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("session", running), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("session-more", running)));
    assert!(!has(&mut cx, handle, ("session-git", running)), "replaced");
    assert!(!has(&mut cx, handle, ("session-state", running)));
}

/// What the rail takes off the centre column: the session in front is told the
/// width of what sits left of it, and the composer, the tray and the pane
/// read that, not the sidebar's 260 px.
pub(crate) fn the_centre_column_has_the_rails_width(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let wide = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let narrow = rig(&mut cx, 1100., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let width = |cx: &mut HeadlessAppContext, rig: &Rig| {
        cx.update(|cx| rig.sessions[0].read(cx).sidebar_width().round() as u32)
    };
    assert_eq!(width(&mut cx, &wide), 260);
    assert_eq!(width(&mut cx, &narrow), 72);
    press(&mut cx, narrow.handle, "cmd-b");
    assert_eq!(width(&mut cx, &narrow), 0, "hidden: the whole window");
    press(&mut cx, narrow.handle, "cmd-b");
    assert_eq!(width(&mut cx, &narrow), 72);
}

/// The pointer presses the element `id` at its middle, moves to `to_x` with
/// the button held, and lets go there; `clicks` is the press's count (2 for a
/// double click, which moves nowhere).
pub(crate) fn drag_edge(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: &'static str,
    to_x: f32,
    clicks: usize,
) {
    use gpui_kit::{
        point, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
        MouseUpEvent,
    };
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let from = window.find(id).bounds().center();
        let to = point(px(to_x), from.y);
        window.dispatch_event(
            MouseMoveEvent {
                position: from,
                pressed_button: None,
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        for count in 1..=clicks {
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: from,
                    modifiers: Modifiers::none(),
                    click_count: count,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            let at = if clicks == 1 { to } else { from };
            if clicks == 1 {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: to,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
                window.render_frame(cx);
            }
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: count,
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
        }
    })
    .unwrap();
    render(cx, handle);
}

/// The sidebar's right edge is dragged (§7): the sidebar follows the pointer
/// between 200 and 420 px, the session in front is told the width, an open
/// pane keeps its own width and the transcript its least beside it, and a
/// double click puts it back to 260 px, or as near as that room allows. A
/// pane opened beside a sidebar widened while it was closed gives way, and
/// hiding the sidebar mid-drag ends the hold.
pub(crate) fn the_sidebar_edge_drags(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1300., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    let widths = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            (
                rig.shell.read(cx).sidebar_width().round() as u32,
                rig.sessions[0].read(cx).sidebar_width().round() as u32,
            )
        })
    };
    assert_eq!(widths(&mut cx), (260, 260));
    drag_edge(&mut cx, handle, "sidebar-edge", 330., 1);
    assert_eq!(
        widths(&mut cx),
        (330, 330),
        "the sidebar follows the pointer"
    );
    drag_edge(&mut cx, handle, "sidebar-edge", 40., 1);
    assert_eq!(widths(&mut cx), (200, 200), "never under 200 px");
    drag_edge(&mut cx, handle, "sidebar-edge", 1000., 1);
    assert_eq!(widths(&mut cx), (420, 420), "never over 420 px");
    drag_edge(&mut cx, handle, "sidebar-edge", 0., 2);
    assert_eq!(widths(&mut cx), (260, 260), "a double click puts it back");

    // With the pane open at 600 px the transcript keeps its 360 px: the
    // sidebar stops at 1300 − 600 − 360, and the pane does not move.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |ws, cx| {
            ws.set_pane_width(600., cx);
            ws.open_pane(lulu_app::views::Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    drag_edge(&mut cx, handle, "sidebar-edge", 420., 1);
    assert_eq!(
        widths(&mut cx),
        (340, 340),
        "the transcript keeps its least"
    );
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 600, "the pane keeps its width");

    // The pane's edge puts its width back the same way.
    drag_edge(&mut cx, handle, "pane-edge", 0., 2);
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 480, "a double click on the pane's edge puts it back");

    // A pane opened beside a sidebar widened while it was closed gives way:
    // it keeps its 600 px for later, and is drawn 1300 − 420 − 360 wide.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |ws, cx| ws.close_pane(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    drag_edge(&mut cx, handle, "sidebar-edge", 420., 1);
    assert_eq!(widths(&mut cx), (420, 420));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |ws, cx| {
            ws.set_pane_width(600., cx);
            ws.open_pane(lulu_app::views::Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let drawn = bounds_of(&mut cx, handle, "pane")
        .size
        .width
        .as_f32()
        .round() as u32;
    assert_eq!(drawn, 520, "the pane gives the transcript its least");
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 600, "and keeps the width it was dragged to");

    // A double click goes back only as far as the room allows: with the
    // pane at 760 px and the sidebar at 200, 1300 − 740 − 360 is 200.
    drag_edge(&mut cx, handle, "sidebar-edge", 0., 1);
    cx.update(|cx| rig.sessions[0].update(cx, |ws, cx| ws.set_pane_width(760., cx)));
    render(&mut cx, handle);
    drag_edge(&mut cx, handle, "sidebar-edge", 0., 2);
    assert_eq!(
        widths(&mut cx),
        (200, 200),
        "the double click keeps the room"
    );

    // Hiding the sidebar mid-drag ends the hold: a move after it changes
    // nothing, and the sidebar comes back at the width it had.
    cx.update(|cx| rig.sessions[0].update(cx, |ws, cx| ws.set_pane_width(480., cx)));
    let toggle = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_action(
                Box::new(lulu_app::keymap::Do(lulu_app::keymap::Act::ToggleSidebar)),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    let from = bounds_of(&mut cx, handle, "sidebar-edge").center();
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::{InputEvent as _, Modifiers, MouseButton, MouseDownEvent};
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    toggle(&mut cx);
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::{InputEvent as _, Modifiers, MouseButton, MouseMoveEvent};
        window.dispatch_event(
            MouseMoveEvent {
                position: gpui_kit::point(px(380.), from.y),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    toggle(&mut cx);
    assert_eq!(
        widths(&mut cx),
        (200, 200),
        "a hidden sidebar does not drag"
    );

    // The rail does not drag: it has no edge.
    let narrow = super::sessions::rig(&mut cx, 1100., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-2"), None)]
    });
    assert!(!has(&mut cx, narrow.handle, "sidebar-edge"));
}

/// A git worktree: a folder whose `.git` is a file naming a git folder of
/// its own, with `HEAD` on `branch`.
fn worktree(name: &str, branch: &str) -> PathBuf {
    let dir = folder(name);
    let admin = folder(&format!("{name}-admin"));
    std::fs::write(admin.join("HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap();
    // As `git worktree add` lays it out: the common dir, and the worktree
    // named back.
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", dir.join(".git").display()),
    )
    .unwrap();
    std::fs::write(dir.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    dir
}

/// A repository on `branch`.
fn repository(name: &str, branch: &str) -> PathBuf {
    let dir = folder(name);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap();
    dir
}

/// A session saved through the memory capability with these two messages.
fn save_exchange(
    bridge: &Bridge,
    memory: &Arc<dyn SessionMemory>,
    id: &str,
    asked: &str,
    answered: &str,
    cwd: &Path,
) {
    let memory = Arc::clone(memory);
    let (id, cwd) = (id.to_string(), cwd.to_string_lossy().into_owned());
    let messages = vec![
        agent::model::Message::user(asked.to_string()),
        agent::model::Message::assistant_text(answered.to_string()),
    ];
    bridge
        .block_on_for(Duration::from_secs(30), async move {
            // Saved as another process would: nothing is left held.
            let saved = memory.save_transcript(&id, &messages, "fake", &cwd).await;
            memory.let_go_session(&id);
            saved
        })
        .unwrap()
        .unwrap();
}

/// A window over real memory: the sessions saved in a store, two workspaces
/// (a git worktree and a repository) with one scripted session open in each.
pub(crate) struct Memory {
    pub(crate) env: Env,
    /// Where the memory capability keeps the transcripts and the titles.
    pub(crate) sessions: PathBuf,
    pub(crate) state: PathBuf,
    pub(crate) worktree: PathBuf,
    pub(crate) repository: PathBuf,
    _store: tempfile::TempDir,
}

pub(crate) fn memory() -> Memory {
    memory_with(0)
}

/// [`memory`] with `extra` more sessions saved in the repository.
fn memory_with(extra: usize) -> Memory {
    let (worktree, repository) = (
        worktree("lulu-sidebar-wt", "feat/sidebar"),
        repository("coco-sidebar-repo", "main"),
    );
    let store = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let memory = capability.handle();
    // Oldest first, a second apart, so that the list is in this order.
    for (id, asked, answered, cwd) in [
        (
            "p-2",
            "Headless screenshot flows",
            "Boards compare pixels with their references.",
            &repository,
        ),
        (
            "p-1",
            "Refactor the bridge",
            "The bridge hands calls from the window to the runtime.",
            &repository,
        ),
        (
            "w-1",
            "Plan the sidebar rail",
            "The rail keeps the state icons and drops the rest.",
            &worktree,
        ),
        (
            "w-2",
            "Count unread turns",
            "Turns that ended while you looked elsewhere are counted per workspace, and its state is done until you look.",
            &worktree,
        ),
        (
            "w-3",
            "Read the gitdir pointer",
            "A worktree's .git file names its own git folder, and the bridge between them is HEAD.",
            &worktree,
        ),
    ] {
        save_exchange(&bridge, &memory, id, asked, answered, cwd);
        std::thread::sleep(Duration::from_millis(1100));
    }
    for n in 1..=extra {
        let id = format!("x-{n}");
        save_exchange(
            &bridge,
            &memory,
            &id,
            &format!("Extra {n}"),
            "Yes.",
            &repository,
        );
    }
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        capability,
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &worktree,
    );
    let state = store.path().join(window_state::FILE);
    Memory {
        sessions: store.path().join("sessions"),
        env: Env {
            fleet,
            bridge,
            memory,
            saver,
            state_path: Some(state.clone()),
        },
        state,
        worktree,
        repository,
        _store: store,
    }
}

/// The sidebar over real memory: the branch of a worktree, the drag that
/// arranges workspaces and what the window keeps of it, and a
/// search whose words are marked in the quote. In dark it also checks the
/// flows; the board of the search is in both.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn arranging_and_searching(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let memory = memory();
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    let rig = rig(
        &mut cx,
        1440.,
        0,
        true,
        Some(memory.env.clone()),
        |window, cx| {
            vec![
                session(window, cx, &worktree, Some("w-3"), None),
                session(window, cx, &repository, Some("p-2"), None),
            ]
        },
    );
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists and the branches", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.groups().len() == 2
                && shell.groups()[0].saved.len() == 3
                && shell.groups()[1].saved.len() == 2
                && shell.groups().iter().all(|group| group.branch.is_some())
        })
    });
    // A worktree's `.git` is a file; its branch is the one it names, read as
    // the workspace-context capability reads it for every request.
    assert!(worktree.join(".git").is_file());
    let branches: Vec<_> = cx.update(|cx| {
        rig.shell
            .read(cx)
            .groups()
            .iter()
            .map(|group| group.branch.clone())
            .collect()
    });
    assert_eq!(
        branches,
        [Some("feat/sidebar".to_string()), Some("main".to_string())]
    );
    assert_eq!(
        lulu_sdk::capabilities::workspace_context::branch_of(&worktree).as_deref(),
        Some("feat/sidebar"),
        "the same reading the TUI's welcome shows"
    );
    assert!(has(&mut cx, handle, ("branch", 0_usize)), "and it is drawn");

    if dark {
        arrange(&mut cx, &rig, &memory);
    }
    search(&mut cx, &rig, out, dark);
}

/// The titles of the sidebar's rows, in order.
pub(crate) fn titles(cx: &mut HeadlessAppContext, rig: &Rig, count: usize) -> Vec<String> {
    (0..count).map(|at| rig.row(cx, at).0).collect()
}

/// Dragging a workspace, and what the window keeps. Nothing else is arranged
/// by hand: a session is not dragged, and the window keeps no order of them.
fn arrange(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // Each workspace's sessions in one list, newest activity first: the open
    // session of a workspace that has not done anything keeps its place (the
    // repository's `p-2` is the oldest), and is one row, not two.
    let before = titles(cx, rig, 5);
    assert_eq!(
        before,
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );
    let drag =
        |cx: &mut HeadlessAppContext, from: (&'static str, usize), to: (&'static str, usize)| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.drag_to(from, to, cx);
                window.render_frame(cx);
            })
            .unwrap();
            render(cx, handle);
        };

    // A row dragged onto another, or onto a header, stays where it is.
    drag(cx, ("session", 2), ("session", 1));
    drag(cx, ("session", 2), ("group", 0));
    drag(cx, ("session", 1), ("session-end", 0));
    assert_eq!(titles(cx, rig, 5), before, "a session is not dragged");
    // The click on the open row still opens its session.
    click(cx, handle, ("session", 0_usize));
    assert_eq!(rig.front(cx), 0, "the open one is in front");
    assert_eq!(titles(cx, rig, 5), before, "and a click moves no row");

    // A workspace dragged onto another takes its place; the sessions open in
    // them keep their agents and their rows.
    let front = cx.update(|cx| rig.shell.read(cx).front().cloned().unwrap());
    drag(cx, ("group", 1), ("group", 0));
    let names: Vec<_> = cx.update(|cx| {
        rig.shell
            .read(cx)
            .groups()
            .iter()
            .map(|group| group.name.clone())
            .collect()
    });
    assert_eq!(names, ["coco-sidebar-repo", "lulu-sidebar-wt"]);
    assert!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .groups()
            .iter()
            .all(|group| !group.collapsed)),
        "a drag of a header collapses nothing"
    );
    assert_eq!(
        titles(cx, rig, 5),
        [
            "Refactor the bridge",
            "Headless screenshot flows",
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
        ]
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).front().cloned().unwrap()),
        front,
        "the same session is in front"
    );
    click(cx, handle, ("session", 1_usize));
    assert_eq!(
        rig.front(cx),
        1,
        "a click opens the open session its row names, after the move"
    );

    // Kept: the order of the workspaces, and nothing of the sessions.
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(cx, handle, &memory.state, |state| {
        state.workspaces == [memory.repository.clone(), memory.worktree.clone()]
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(
        !text.contains("order") && !text.contains("show_all"),
        "the file keeps neither: {text}"
    );

    // The next launch lists them in that order.
    let lulu = memory.worktree.clone();
    let coco = memory.repository.clone();
    let mut again = None;
    let reopened = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &lulu, Some("w-3"), None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, state.clone(), window, cx);
                shell.hold_clock_still();
                shell.set_saved(
                    &lulu,
                    saved(&[
                        ("w-3", "Read the gitdir pointer", "1m ago"),
                        ("w-2", "Count unread turns", "2m ago"),
                        ("w-1", "Plan the sidebar rail", "3m ago"),
                    ]),
                    None,
                );
                shell.set_saved(&coco, saved(&[("p-2", "Headless", "4m ago")]), None);
                shell.adopt(first, lulu.clone(), window, cx);
                shell
            });
            again = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(cx, reopened);
    let again = again.unwrap();
    let kept_names: Vec<_> = cx.update(|cx| {
        again
            .read(cx)
            .groups()
            .iter()
            .map(|group| group.name.clone())
            .collect()
    });
    assert_eq!(kept_names, ["coco-sidebar-repo", "lulu-sidebar-wt"]);
    let again_rig = Rig {
        handle: reopened,
        shell: again,
        sessions: Vec::new(),
        record: Rc::default(),
    };
    assert_eq!(
        titles(cx, &again_rig, 4),
        [
            "Headless",
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail"
        ],
        "the workspaces as they were left"
    );
}

/// Wait until `path` holds a window state that `ready` accepts, and read it.
pub(crate) fn wait_for_state(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    path: &Path,
    ready: impl Fn(&WindowState) -> bool,
) -> WindowState {
    wait_for(cx, handle, "the state to be kept", |_| {
        ready(&WindowState::load(path))
    });
    WindowState::load(path)
}

/// `⇧⌘F`, then the words typed: the sessions whose transcripts hold them,
/// each with the words around the match, and the matched words marked.
fn search(cx: &mut HeadlessAppContext, rig: &Rig, out: &Path, dark: bool) {
    let handle = rig.handle;
    press(cx, handle, "cmd-shift-f");
    click(cx, handle, "search");
    cx.update_window(handle.into(), |_, window, cx| window.input("state", cx))
        .unwrap();
    // The search waits out the typing before it reads transcripts; the
    // headless clock is moved on by hand.
    cx.advance_clock(Duration::from_millis(300));
    wait_for(cx, handle, "the search to find the quotes", |cx| {
        cx.advance_clock(Duration::from_millis(50));
        (0..5_usize)
            .filter(|at| has(cx, handle, ("quote", *at)))
            .count()
            >= 2
    });
    let mut quoted = 0;
    for at in 0..5_usize {
        if !has(cx, handle, ("quote", at)) {
            continue;
        }
        quoted += 1;
        let quote = label_of(cx, handle, ("quote", at));
        let marked = value_of(cx, handle, ("quote", at));
        assert!(
            quote.to_lowercase().contains("state"),
            "the quote holds the words: {quote}"
        );
        assert!(!marked.is_empty(), "the words are marked in: {quote}");
        assert!(
            marked
                .split(", ")
                .all(|word| word.eq_ignore_ascii_case("state")),
            "only the matched words are marked: {marked:?} in {quote:?}"
        );
    }
    assert!(quoted >= 2, "two transcripts hold the word: {quoted}");
    capture(
        cx,
        handle,
        out,
        &super::golden::named("app-sidebar-search", dark),
    );
}

/// The names given to the session `id`, in order, as its log keeps them
/// (`None` for a name taken back).
fn titles_named(memory: &Memory, id: &str) -> Vec<Option<String>> {
    std::fs::read_to_string(memory.sessions.join(format!("{id}.jsonl")))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|record| record["type"] == "title")
        .map(|record| record["title"].as_str().map(str::to_string))
        .collect()
}

/// The title the memory capability has for `id`.
fn stored_title(cx: &mut HeadlessAppContext, memory: &Memory, id: &'static str) -> Option<String> {
    let store = Arc::clone(&memory.env.memory);
    memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(10), async move {
            store.session_meta(id).await
        })
        .unwrap()
        .and_then(|meta| meta.title)
        .inspect(|_| cx.settle())
}

/// The ask up, if one is: its title and its words.
fn asked(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<(String, String)> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .close_asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    })
}

/// A window over real memory at `width`, with the rows' keys at hand.
pub(crate) fn real_rig_at(cx: &mut HeadlessAppContext, memory: &Memory, width: f32) -> Rig {
    let rig = open_real_rig(cx, memory, width);
    wait_for(cx, rig.handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.groups().len() == 2
                && shell.groups()[0].saved.len() == 3
                && shell.groups()[1].saved.len() >= 2
        })
    });
    rig
}

/// A window over real memory with the sessions `wire` makes.
fn rig_with_env(
    cx: &mut HeadlessAppContext,
    memory: &Memory,
    wire: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> Vec<Entity<Workspace>>,
) -> Rig {
    rig(cx, 1440., 0, true, Some(memory.env.clone()), wire)
}

/// [`real_rig_at`], without waiting for the lists: for a store whose sessions
/// are not the ones it was made with.
fn open_real_rig(cx: &mut HeadlessAppContext, memory: &Memory, width: f32) -> Rig {
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    rig(
        cx,
        width,
        0,
        true,
        Some(memory.env.clone()),
        |window, cx| {
            vec![
                session(window, cx, &worktree, Some("w-3"), None),
                session(window, cx, &repository, Some("p-2"), None),
            ]
        },
    )
}

/// The keyboard goes from the search field to the first row with `⇥`, and
/// `↓` moves down the rows: `downs` of them.
fn tab_to_row(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, downs: usize) {
    press(cx, handle, "cmd-shift-f");
    // The first stop is the view menu's button, then the workspace's header,
    // then the first row.
    press(cx, handle, "tab");
    press(cx, handle, "down");
    press(cx, handle, "down");
    for _ in 0..downs {
        press(cx, handle, "down");
    }
}

/// The right and top edges of the element `id`.
pub(crate) fn bounds_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| window.find(id).bounds())
        .unwrap()
}

/// A row menu open at the foot of the window, where it only just fits, when
/// the text size grows under it: the menu is taller, and is drawn inside the
/// window all the same, not past its edge.
pub(crate) fn an_open_menu_stays_in_the_window_when_the_text_grows(mut cx: HeadlessAppContext) {
    let rig = design_rig(&mut cx);
    let handle = rig.handle;
    let window = cx
        .update_window(handle.into(), |_, window, _| window.bounds().size)
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            // The pointer is at the window's foot: the menu is pushed up.
            let foot = gpui_kit::point(px(300.), window.bounds().size.height - px(4.));
            shell.open_group_menu(0, Some(foot), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let sheet = bounds_of(&mut cx, handle, "row-menu");
    // The menu keeps 8 px from the window's edge, less its 2 px of border,
    // which its height does not count.
    assert!(
        sheet.bottom() <= window.height - px(4.),
        "the menu fits at 14: {sheet:?} in {window:?}"
    );
    assert!(
        sheet.bottom() >= window.height - px(10.),
        "the menu is pushed up to the window's edge: {sheet:?} in {window:?}"
    );

    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
        cx.refresh_windows();
    });
    render(&mut cx, handle);
    render(&mut cx, handle);
    let large = bounds_of(&mut cx, handle, "row-menu");
    assert!(
        large.size.height > sheet.size.height,
        "the menu is taller at 17: {sheet:?} then {large:?}"
    );
    assert!(
        large.bottom() <= window.height - px(4.),
        "the open menu is still inside the window at 17: {large:?} in {window:?}"
    );
    // It is wider too: every item's words, `New session in a worktree` the
    // longest, stay inside the sheet at the largest text size.
    assert!(
        large.size.width > sheet.size.width,
        "the menu is wider at 17: {sheet:?} then {large:?}"
    );
    let count = cx.update(|cx| rig.shell.read(cx).menu_words().len());
    assert!(count > 0);
    for at in 0..count {
        let words = bounds_of(&mut cx, handle, ("menu-words", at));
        // The sheet's border (1) and padding (5) and the item's padding (9).
        assert!(
            words.right() <= large.right() - px(14.5),
            "item {at}'s words fit inside the menu at 17: {words:?} in {large:?}"
        );
    }

    // A menu hung from a row's `…` by its right edge keeps that edge on the
    // button when the text grows under it: it widens to the left.
    let sized = |cx: &mut HeadlessAppContext, size| {
        cx.update(|cx| {
            let look = lulu_app::theme::look(cx).clone().with_size(size);
            lulu_app::theme::apply(look, None, cx);
            cx.refresh_windows();
        });
        render(cx, handle);
        render(cx, handle);
    };
    sized(&mut cx, lulu_app::theme::TextSize::DEFAULT);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.close_menu(cx);
            shell.open_menu_of("s-c1", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let hung = bounds_of(&mut cx, handle, "row-menu");
    sized(&mut cx, lulu_app::theme::TextSize::MAX);
    let grown = bounds_of(&mut cx, handle, "row-menu");
    assert!(
        grown.size.width > hung.size.width,
        "wider at 17: {hung:?} then {grown:?}"
    );
    assert!(
        (grown.right() - hung.right()).abs() < px(0.5),
        "its right edge stays on the button: {hung:?} then {grown:?}"
    );
}

/// A session's row from the keyboard: `⇥` reaches the rows, `↓` moves, `F2`
/// renames in the row, `⌘.` opens its menu hung from its `…`, `⌘⌫` asks to
/// delete; a name saved through `/title`'s own code and read back from the
/// memory capability; `esc` leaves it; an emptied field takes the name back
/// and an unchanged one saves nothing.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn renaming_from_the_keyboard(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    assert_eq!(
        titles(&mut cx, &rig, 5),
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );

    // `⇥` from the search field reaches the first row, `↓` the second, and
    // `F2` edits its title where it stands; `⏎` saves.
    tab_to_row(&mut cx, handle, 1);
    assert!(
        has(&mut cx, handle, ("session-more", 1_usize)),
        "actions show"
    );
    // One `…` per row: Rename is in the menu and on `F2`, no pencil.
    assert!(!has(&mut cx, handle, ("session-rename-button", 1_usize)));
    press(&mut cx, handle, "f2");
    assert!(has(&mut cx, handle, ("session-rename", 1_usize)));
    assert!(!has(&mut cx, handle, ("session-title", 1_usize)));
    assert_eq!(
        label_of(&mut cx, handle, ("session-rename", 1_usize)),
        "Session title"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("Count the unread turns", cx);
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert!(!has(&mut cx, handle, ("session-rename", 1_usize)), "saved");
    wait_for(&mut cx, handle, "the name to be stored", |cx| {
        stored_title(cx, &memory, "w-2").as_deref() == Some("Count the unread turns")
    });
    assert_eq!(rig.row(&mut cx, 1).0, "Count the unread turns");
    assert_eq!(
        rig.row(&mut cx, 0).0,
        "Read the gitdir pointer",
        "the others keep their names"
    );

    // The keyboard is back on the row: `⌘.` opens its menu under its `…`,
    // the sheet reaching the row's edge, and `esc` closes the menu first.
    press(&mut cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        [
            "Rename",
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ]
    );
    let (row, sheet) = (
        bounds_of(&mut cx, handle, ("session", 1_usize)),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    let gap = (row.right() - sheet.right()).as_f32();
    assert!(
        (gap - 4.).abs() < 1.5,
        "the sheet ends at the button's edge, 4 px inside the row's: {gap}"
    );
    assert!(sheet.top() > row.top() + px(24.));
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    // `esc` again leaves the rows for the composer.
    press(&mut cx, handle, "escape");

    // An unchanged field saves nothing: the first-message title is not
    // frozen into a name. An emptied one takes a name back.
    tab_to_row(&mut cx, handle, 0);
    press(&mut cx, handle, "f2");
    press(&mut cx, handle, "enter");
    assert!(titles_named(&memory, "w-3").is_empty(), "nothing was saved");
    assert_eq!(rig.row(&mut cx, 0).0, "Read the gitdir pointer");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "f2");
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("cmd-a", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    wait_for(&mut cx, handle, "the name to be taken back", |cx| {
        stored_title(cx, &memory, "w-2").as_deref() == Some("Count unread turns")
    });
    let named = titles_named(&memory, "w-2");
    assert_eq!(named.last(), Some(&None), "the name is taken back");
    wait_for(&mut cx, handle, "its row to say so", |cx| {
        rig.row(cx, 1).0 == "Count unread turns"
    });
    let notices = cx.update(|cx| rig.sessions[0].read(cx).notices.clone());
    assert_eq!(
        notices.last().map(String::as_str),
        Some(agent::present::TITLE_CLEARED)
    );

    // `esc` leaves an edit with nothing saved.
    press(&mut cx, handle, "f2");
    cx.update_window(handle.into(), |_, window, cx| window.input("not saved", cx))
        .unwrap();
    press(&mut cx, handle, "escape");
    assert!(!has(&mut cx, handle, ("session-rename", 1_usize)));
    assert_eq!(rig.row(&mut cx, 1).0, "Count unread turns");
    assert_eq!(
        titles_named(&memory, "w-2"),
        named,
        "nothing more was saved"
    );
}

/// A session's row: Rename in its menu, an open session whose first save is
/// not in the list yet, Delete… (asks once, `esc` and `⌘W` keep, the button
/// deletes), the refusal while a turn runs, Close above Delete…, and the
/// deletion of an open session that is idle.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn renaming_and_deleting(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;

    // Rename in the menu of a row (a right click); an open session that the
    // list does not hold yet can be renamed too, and says why it cannot save.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(has(&mut cx, handle, ("session-rename", 2_usize)));
    press(&mut cx, handle, "escape");

    // Delete… asks once, in the TUI's words, and `esc` keeps the session.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(&mut cx, handle, ("menu-item", 5_usize));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete session w-1?".to_string(),
            "Plan the sidebar rail".to_string()
        ))
    );
    press(&mut cx, handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None);
    assert!(stored_title(&mut cx, &memory, "w-1").is_some());
    // `⌘⌫` on the row asks the same, and Delete deletes.
    tab_to_row(&mut cx, handle, 2);
    press(&mut cx, handle, "cmd-backspace");
    assert!(asked(&mut cx, &rig).is_some());
    press(&mut cx, handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None, "⌘W keeps it");
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 2);
    press(&mut cx, handle, "cmd-backspace");
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the session to be gone", |cx| {
        stored_title(cx, &memory, "w-1").is_none()
    });
    wait_for(&mut cx, handle, "its row to go", |cx| {
        titles(cx, &rig, 4)[2] != "Plan the sidebar rail"
    });
    assert_eq!(
        titles(&mut cx, &rig, 4),
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );

    // A turn that runs refuses it, with a notice, and asks nothing.
    rig.begin(&mut cx, 1, "keep running");
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menu_words());
    assert_eq!(words.last().map(String::as_str), Some("Delete…"));
    assert!(
        words.iter().any(|word| word == "Close"),
        "an open session can be closed"
    );
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    assert_eq!(asked(&mut cx, &rig), None, "nothing is asked");
    let notices = cx.update(|cx| rig.sessions[0].read(cx).notices.clone());
    assert_eq!(
        notices.last().map(String::as_str),
        Some("Session p-2 is in use; finish or cancel the turn first.")
    );
    assert!(stored_title(&mut cx, &memory, "p-2").is_some());

    // An open session that is idle is deleted: its agent is stopped first
    // (the session is closed, the window lands on the other), then the
    // transcript goes and stays gone when the lists are read again.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menu_words());
    let close = words.iter().position(|word| *word == "Close").unwrap();
    assert_eq!(words[close + 1], "Delete…", "Close above Delete…");
    click(&mut cx, handle, ("menu-item", close + 1));
    assert_eq!(
        asked(&mut cx, &rig).map(|(title, _)| title),
        Some("Delete session w-3?".to_string())
    );
    click(&mut cx, handle, "close-ask-yes");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).open_count()),
        1,
        "the session left the window at once"
    );
    assert_eq!(
        rig.front(&mut cx),
        0,
        "the other session is in front (the running one)"
    );
    wait_for(&mut cx, handle, "the transcript to go", |cx| {
        stored_title(cx, &memory, "w-3").is_none()
    });
    assert!(!memory.sessions.join("w-3.jsonl").exists());
    // Nothing brought it back: read the lists again, twice.
    for _ in 0..2 {
        cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
        cx.settle();
        render(&mut cx, handle);
    }
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].saved.len() == 1)
    });
    assert!(!titles(&mut cx, &rig, 4)
        .iter()
        .any(|title| title == "Read the gitdir pointer"));
    assert!(stored_title(&mut cx, &memory, "w-3").is_none());

    // Close leaves the session saved (the running one stays open: ask first).
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 1_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));
}

/// The last session of a window deleted while idle: the window lands on an
/// empty session of its workspace.
pub(crate) fn deleting_the_only_open_session_leaves_an_empty_one(mut cx: HeadlessAppContext) {
    let memory = memory();
    let worktree = memory.worktree.clone();
    let rig = rig(
        &mut cx,
        1440.,
        0,
        true,
        Some(memory.env.clone()),
        |window, cx| vec![session(window, cx, &worktree, Some("w-3"), None)],
    );
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].saved.len() == 3)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menu_words());
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "an empty session to start", |cx| {
        cx.update(|cx| rig.shell.read(cx).open_count() == 1)
    });
    wait_for(&mut cx, handle, "the transcript to go", |cx| {
        stored_title(cx, &memory, "w-3").is_none()
    });
    let (empty, current) = cx.update(|cx| {
        let shell = rig.shell.read(cx);
        let ws = shell.front().unwrap().read(cx);
        (!ws.conversation.has_turns(), ws.current.clone())
    });
    assert!(
        empty && current.is_none(),
        "an empty session of the workspace: {empty} {current:?}"
    );
}

/// The fold: the newest six sessions of a workspace and `▸ N more`, which
/// lists the rest, `▾ Show fewer` which does not, and that the choice is not
/// kept: the file has no `show_all` and the next launch folds again.
pub(crate) fn the_list_shows_the_newest_six_and_the_rest_on_request(mut cx: HeadlessAppContext) {
    // The repository has two sessions open or saved and ten more: twelve.
    let memory = memory_with(10);
    let repository = memory.repository.clone();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "all the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[1].saved.len() == 12)
    });
    // The worktree's three, then the newest six of the repository's twelve;
    // nothing past them.
    let titles_drawn = |cx: &mut HeadlessAppContext| {
        let mut drawn = Vec::new();
        for at in 0..30_usize {
            if has(cx, handle, ("session", at)) {
                drawn.push(rig.row(cx, at).0);
            }
        }
        drawn
    };
    let drawn = titles_drawn(&mut cx);
    assert_eq!(drawn.len(), 3 + 6);
    assert_eq!(drawn[3], "Extra 10", "the newest first");
    assert_eq!(label_of(&mut cx, handle, ("fold", 1_usize)), "6 more");
    assert!(!has(&mut cx, handle, ("fold", 0_usize)), "three are few");
    click(&mut cx, handle, ("fold", 1_usize));
    assert_eq!(titles_drawn(&mut cx).len(), 3 + 12);
    assert_eq!(label_of(&mut cx, handle, ("fold", 1_usize)), "Show fewer");
    click(&mut cx, handle, ("fold", 1_usize));
    assert_eq!(titles_drawn(&mut cx).len(), 3 + 6);
    assert_eq!(label_of(&mut cx, handle, ("fold", 1_usize)), "6 more");

    // Open, it is not kept: the file holds the workspaces and neither
    // `show_all` nor `order`, and the next launch folds the list again.
    click(&mut cx, handle, ("fold", 1_usize));
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.workspaces.contains(&repository)
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(
        !text.contains("show_all") && !text.contains("order"),
        "the file keeps neither: {text}"
    );
    let mut again = None;
    let reopened = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &repository, Some("p-2"), None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, state.clone(), window, cx);
                shell.hold_clock_still();
                let rows: Vec<(String, String, String)> = (1..=12)
                    .map(|n| (format!("r-{n}"), format!("Row {n}"), format!("{n}h ago")))
                    .collect();
                let rows: Vec<(&str, &str, &str)> = rows
                    .iter()
                    .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
                    .collect();
                shell.set_saved(&repository, saved(&rows), None);
                shell.adopt(first, repository.clone(), window, cx);
                shell
            });
            again = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, reopened);
    assert!(cx.update(|cx| {
        again
            .unwrap()
            .read(cx)
            .groups()
            .iter()
            .all(|group| !group.show_all)
    }));
    assert!(
        !has(&mut cx, reopened, ("session", 6_usize)),
        "the next launch lists six: the open session and five of the twelve"
    );
    assert_eq!(
        label_of(&mut cx, reopened, ("fold", 1_usize)),
        "7 more",
        "thirteen in all"
    );
}

/// The words of a row come from what the memory capability saved, read by the
/// app's own code: transcripts dated yesterday, three days and three weeks ago
/// say so, in the person's zone, and no day heading is drawn in a folder.
pub(crate) fn the_rows_say_when_the_sessions_were_saved_and_no_heading_is_drawn(
    mut cx: HeadlessAppContext,
) {
    use chrono::Local;
    let memory = memory();
    // Each transcript is dated a whole number of 24 hours before now, so the
    // age it is read at is the same at any hour (a fixed noon was "12h ago"
    // before noon, not "yesterday"). An instant, not a calendar day: the same
    // wall time a day back can fall in a DST gap, where there is none.
    let days_ago = |days: i64| (Local::now() - chrono::TimeDelta::days(days)).to_rfc3339();
    for (id, days) in [("w-2", 1), ("w-1", 3), ("p-1", 21)] {
        // A log is dated by its saves: every record's time goes back.
        let path = memory.sessions.join(format!("{id}.jsonl"));
        let mut dated = String::new();
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
            record["at"] = serde_json::Value::String(days_ago(days));
            dated.push_str(&record.to_string());
            dated.push('\n');
        }
        std::fs::write(&path, dated).unwrap();
    }
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    // The worktree: w-3 open (saved a moment ago), then w-2 yesterday and w-1
    // three days ago; the repository: p-2 (a moment ago), then p-1 three weeks
    // ago. One list each, newest first, whether open or saved.
    assert_eq!(rig.row(&mut cx, 1).1, "yesterday");
    assert_eq!(rig.row(&mut cx, 2).1, "3 days ago");
    assert_eq!(rig.row(&mut cx, 4).1, "21 days ago");
    for at in 0..8_usize {
        assert!(!has(&mut cx, handle, ("span", at)), "no day heading");
    }
}

/// A top row, the strip's or the sidebar's, moves the window only while its
/// press is held: a press let go off the row is forgotten, and a move with no
/// button down never starts a window move (on macOS one holds the pointer's
/// events, so the toggles there neither hover nor click until the next
/// release).
pub(crate) fn a_top_row_moves_the_window_only_while_held(mut cx: HeadlessAppContext) {
    use gpui_kit::{
        point, InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    let send = |cx: &mut HeadlessAppContext, event: gpui_kit::PlatformInput| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    let down = |at| {
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input()
    };
    let up = |at| {
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input()
    };
    let move_to = |at, held: bool| {
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: gpui_kit::Modifiers::default(),
        }
        .to_platform_input()
    };
    let moves = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).move_requests());
    let pressed =
        |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).top_row_pressed());
    render(&mut cx, handle);
    // A spot on each row with nothing on it: past the strip's title and
    // folder, and the far end of the sidebar's, past Back and Forward.
    let strip = bounds_of(&mut cx, handle, "strip");
    let gutter = bounds_of(&mut cx, handle, "gutter");
    let top = bounds_of(&mut cx, handle, "sidebar-top");
    let spots = [
        ("strip", point(gutter.right() + px(6.), strip.center().y)),
        ("sidebar", point(top.right() - px(8.), top.center().y)),
    ];
    for (row, at) in spots {
        let near = at + point(px(3.), px(0.));
        let below = point(at.x, px(400.));

        // (A held press that moves starts a window move: the test window
        // cannot, and panics if asked, so every case here must ask for none.)

        // Pressed, its first move already off the row, let go over the chat:
        // the press is forgotten, and a move back over the row moves nothing.
        send(&mut cx, down(at));
        assert!(pressed(&mut cx), "{row}: pressed");
        send(&mut cx, move_to(below, true));
        send(&mut cx, up(below));
        assert!(
            !pressed(&mut cx),
            "{row}: a release off the row ends the press"
        );
        send(&mut cx, move_to(at, false));
        send(&mut cx, move_to(near, false));

        // A release the window never heard: the next move has no button
        // down, and starts no window move.
        send(&mut cx, down(at));
        send(&mut cx, move_to(near, false));
        assert!(!pressed(&mut cx), "{row}: the stale press is dropped");
        send(&mut cx, up(near));
    }
    assert_eq!(moves(&mut cx), 0, "no window move without a held press");

    // The toggles in both rows still hear the mouse.
    click(&mut cx, handle, "sidebar-toggle");
    assert!(cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
    click(&mut cx, handle, "show-sidebar");
    assert!(!cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
    click(&mut cx, handle, "pane-toggle");
    assert!(cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    assert!(!pressed(&mut cx), "a toggle's press is not its row's");
}

/// The sidebar's toggle at the top of the sidebar, always there, and the
/// review pane's in the corner of the transcript: both with the mouse.
pub(crate) fn the_panel_toggles(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    assert!(has(&mut cx, handle, "sidebar-toggle"));
    assert_eq!(label_of(&mut cx, handle, "sidebar-toggle"), "Hide sidebar");
    assert_eq!(label_of(&mut cx, handle, "pane-toggle"), "Show Side Panel");
    click(&mut cx, handle, "sidebar-toggle");
    assert!(cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
    assert!(!has(&mut cx, handle, "sidebar-toggle"));
    assert_eq!(label_of(&mut cx, handle, "show-sidebar"), "Show sidebar");
    click(&mut cx, handle, "show-sidebar");
    assert!(!cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));

    // Hidden with the keyboard on it (its search, then a row), the sidebar
    // leaves the keyboard on nothing drawn: Show sidebar, which asks for what
    // `⌘B` asks for, is still heard, and so is `⌘B`.
    for row in [false, true] {
        press(&mut cx, handle, "cmd-shift-f");
        if row {
            press(&mut cx, handle, "tab");
            assert!(cx
                .update_window(handle.into(), |_, window, cx| {
                    rig.shell.read(cx).row_is_focused("view-menu", window)
                })
                .unwrap());
        }
        press(&mut cx, handle, "cmd-b");
        assert!(cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
        click(&mut cx, handle, "show-sidebar");
        assert!(
            !cx.update(|cx| rig.shell.read(cx).sidebar_hidden()),
            "Show sidebar was heard (keyboard on a row: {row})"
        );
        press(&mut cx, handle, "cmd-shift-f");
        press(&mut cx, handle, "cmd-b");
        press(&mut cx, handle, "cmd-b");
        assert!(
            !cx.update(|cx| rig.shell.read(cx).sidebar_hidden()),
            "⌘B was heard after the sidebar hid with the keyboard"
        );
    }

    // The pane opens on the toggle, and the toggle then hides it.
    assert!(!cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    click(&mut cx, handle, "pane-toggle");
    assert!(cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    assert_eq!(label_of(&mut cx, handle, "pane-toggle"), "Hide Side Panel");
    click(&mut cx, handle, "pane-toggle");
    assert!(!cx.update(|cx| rig.sessions[0].read(cx).pane_open()));

    // The rail has the saved sessions out of sight: its rows are the open
    // ones, and `⌘1…9` counts only them.
    let narrow = rig_with_saved_and_open(&mut cx);
    assert!(has(&mut cx, narrow.handle, "rail-hide"));
    assert!(has(&mut cx, narrow.handle, ("session", 0_usize)));
    assert!(
        !has(&mut cx, narrow.handle, ("session", 1_usize)),
        "a saved session is not in the rail"
    );
}

/// A rail of 1100 px with one open session and two saved ones.
fn rig_with_saved_and_open(cx: &mut HeadlessAppContext) -> Rig {
    let lulu = super::boards::repo();
    let rig = rig(cx, 1100., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[
                    ("s-1", "Open", "now"),
                    ("s-2", "Saved, not open", "2h ago"),
                    ("s-3", "Saved too", "yesterday"),
                ]),
                None,
            );
        });
    });
    render(cx, rig.handle);
    rig
}

/// The titles of a workspace's rows, in order, from number `from` while they
/// are drawn.
fn titles_from(cx: &mut HeadlessAppContext, rig: &Rig, from: usize) -> Vec<String> {
    let mut drawn = Vec::new();
    for at in from..40_usize {
        if !has(cx, rig.handle, ("session", at)) {
            break;
        }
        drawn.push(rig.row(cx, at).0);
    }
    drawn
}

/// Needs you: nothing, then what ended unseen across two workspaces, each
/// with its workspace after the state; a click opens the session and the row
/// goes as the state clears, the section with its last row. It mirrors: the
/// rows stay in their workspaces, and `⌘1…9` never counts it.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn needs_you_mirrors_what_waits_and_is_gone_when_nothing_does(
    mut cx: HeadlessAppContext,
) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &lulu, Some("l-2"), None),
            session(window, cx, &coco, Some("c-1"), None),
        ]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[
                    ("l-1", "Plan the fold", "now"),
                    ("l-2", "Read the notes", "1h ago"),
                    ("l-3", "Older work", "3h ago"),
                ]),
                Some("main".to_string()),
            );
            shell.set_saved(
                &coco,
                saved(&[
                    ("c-1", "Refactor the bridge", "2h ago"),
                    ("c-2", "Old idea", "5h ago"),
                ]),
                None,
            );
        });
    });
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "needs-you"), "nothing waits");
    assert!(!has(&mut cx, handle, ("needs-session", 0_usize)));
    assert!(!has(&mut cx, handle, ("unread", 0_usize)), "no pill either");

    // Two turns end while the person is in the first session.
    finish_turn(&rig, &mut cx, 1, "read the notes");
    finish_turn(&rig, &mut cx, 2, "refactor the bridge");
    assert_eq!(label_of(&mut cx, handle, "needs-you"), "Needs you");
    assert_eq!(value_of(&mut cx, handle, "needs-you"), "2");
    assert_eq!(
        (rig.needs_row(&mut cx, 0), rig.needs_row(&mut cx, 1)),
        (
            ("Read the notes".to_string(), "done".to_string()),
            ("Refactor the bridge".to_string(), "done".to_string())
        )
    );
    assert_eq!(
        (
            rig.needs_workspace(&mut cx, 0),
            rig.needs_workspace(&mut cx, 1)
        ),
        (
            "lulu-coding-agent".to_string(),
            "coco-mcp-inspector".to_string()
        )
    );
    // A mirror: the rows are in their workspaces too, with their own words,
    // in one list by last activity (the session that ended is on top).
    assert_eq!(
        titles_from(&mut cx, &rig, 0),
        [
            "Read the notes",
            "Plan the fold",
            "Older work",
            "Refactor the bridge",
            "Old idea"
        ]
    );
    assert_eq!(rig.row(&mut cx, 0).1, "done");
    assert_eq!(rig.row(&mut cx, 3).1, "done");

    // A click on the mirror opens the session; looking at it clears the state
    // and the row, and `⌘2` is the second row of the workspaces (Plan the
    // fold, the front session's) and not the second of Needs you's and them.
    click(&mut cx, handle, ("needs-session", 1_usize));
    assert_eq!(rig.front(&mut cx), 2);
    assert_eq!(value_of(&mut cx, handle, "needs-you"), "1");
    assert!(!has(&mut cx, handle, ("needs-session", 1_usize)));
    assert_eq!(rig.row(&mut cx, 3).1, "2h ago", "no longer done");
    press(&mut cx, handle, "cmd-2");
    assert_eq!(
        rig.front(&mut cx),
        0,
        "the second row of the workspaces, Plan the fold"
    );

    // The last row goes and the section with it; no row moved for a click.
    click(&mut cx, handle, ("needs-session", 0_usize));
    assert_eq!(rig.front(&mut cx), 1);
    assert!(!has(&mut cx, handle, "needs-you"), "gone when empty");
    assert_eq!(
        titles_from(&mut cx, &rig, 0),
        [
            "Read the notes",
            "Plan the fold",
            "Older work",
            "Refactor the bridge",
            "Old idea"
        ]
    );
}

/// What waits sits in Needs you even when the fold hides its row in the
/// workspace, and a click on it opens the session; the fold counts what is
/// behind it and `⌘1…9` counts what is drawn.
pub(crate) fn needs_you_lists_a_session_the_fold_hides(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let ids: Vec<String> = (1..=8).map(|n| format!("f-{n}")).collect();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        ids.iter()
            .map(|id| session(window, cx, &lulu, Some(id), None))
            .collect()
    });
    let handle = rig.handle;
    let list: Vec<(String, String, String)> = (1..=8)
        .map(|n| (format!("f-{n}"), format!("Work {n}"), format!("{n}h ago")))
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, saved(&borrowed), None);
        });
    });
    // The window opened with the first session in front, whose row the fold
    // hid, so the fold opened for it; the person folds it again.
    render(&mut cx, handle);
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "Show fewer");
    click(&mut cx, handle, ("fold", 0_usize));
    // Six sessions run (the second to the seventh); the eighth, last in the
    // workspace's list, ends while nobody looks, and the first stays idle. They
    // all did something at the same moment, so the list keeps their order: the
    // eighth is behind the fold, with the idle first.
    for at in 1..7 {
        rig.begin(&mut cx, at, "keep going");
    }
    finish_turn(&rig, &mut cx, 7, "and done");
    let drawn = titles_from(&mut cx, &rig, 0);
    assert_eq!(
        drawn[..6],
        ["Work 2", "Work 3", "Work 4", "Work 5", "Work 6", "Work 7"],
        "the newest six of the workspace; the second workspace follows"
    );
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "2 more");
    assert!(!drawn.contains(&"Work 8".to_string()));
    assert_eq!(
        rig.needs_row(&mut cx, 0),
        ("Work 8".into(), "done".into()),
        "in Needs you though its row is folded"
    );
    assert_eq!(rig.needs_workspace(&mut cx, 0), "lulu-coding-agent");
    assert!(!has(&mut cx, handle, ("needs-session", 1_usize)));

    // `⌘7` is no row: only six are drawn. A click on Needs you's row opens the
    // session, and it comes to the front with its row in sight: the fold that
    // hid it opens.
    press(&mut cx, handle, "cmd-7");
    assert_eq!(rig.front(&mut cx), 0);
    click(&mut cx, handle, ("needs-session", 0_usize));
    assert_eq!(rig.front(&mut cx), 7);
    assert!(!has(&mut cx, handle, "needs-you"), "looked at: cleared");
    let all = titles_from(&mut cx, &rig, 0);
    assert!(all.contains(&"Work 8".to_string()), "unfolded: {all:?}");
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "Show fewer");
    assert!(cx.update(|cx| rig.shell.read(cx).groups()[0].show_all));
    // Folding it again is the person's, and the front session may be behind it.
    click(&mut cx, handle, ("fold", 0_usize));
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "2 more");
}

/// A workspace's list is by last activity: clicking a row moves nothing, a
/// turn started in a session puts it on top.
pub(crate) fn a_click_moves_no_row_and_a_turn_puts_a_session_on_top(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("a"), None),
            session(window, cx, &lulu, Some("c"), None),
        ]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[
                    ("a", "Newest", "now"),
                    ("b", "Middle", "1h ago"),
                    ("c", "Oldest", "2h ago"),
                ]),
                None,
            );
        });
    });
    render(&mut cx, handle);
    let order = ["Newest", "Middle", "Oldest"];
    assert_eq!(titles_from(&mut cx, &rig, 0)[..3], order);
    click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(rig.front(&mut cx), 1, "the oldest is in front");
    assert_eq!(
        titles_from(&mut cx, &rig, 0)[..3],
        order,
        "and has not moved"
    );
    click(&mut cx, handle, ("session", 0_usize));
    assert_eq!(rig.front(&mut cx), 0);
    assert_eq!(
        titles_from(&mut cx, &rig, 0)[..3],
        order,
        "a click moves nothing"
    );
    click(&mut cx, handle, ("session", 2_usize));
    // Sending in it puts it on top.
    rig.begin(&mut cx, 1, "keep working");
    assert_eq!(
        titles_from(&mut cx, &rig, 0)[..3],
        ["Oldest", "Newest", "Middle"]
    );
    assert_eq!(rig.row(&mut cx, 0).1, "running");
    assert!(!has(&mut cx, handle, "needs-you"), "running is not waiting");
}

/// `⌘1…9` counts what the sidebar draws: in the rail only the open sessions,
/// so a number never starts a session that is not on screen.
pub(crate) fn the_rails_numbers_count_its_rows(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1100.);
    assert!(cx.update(|cx| rig.shell.read(cx).compact()));
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 2);
    // The rail's rows: w-3, then p-2. A third number is a saved session in
    // the full sidebar and nothing here.
    press(&mut cx, rig.handle, "cmd-3");
    cx.settle();
    render(&mut cx, rig.handle);
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 2);
    press(&mut cx, rig.handle, "cmd-2");
    assert_eq!(
        rig.front(&mut cx),
        1,
        "the second row is the second open session"
    );
}

/// An open session whose first save the list has not read yet is called what
/// its row says, and can be renamed: the field opens (the save then says why
/// it cannot, until the session is saved).
pub(crate) fn an_open_session_not_in_the_list_yet_can_be_renamed(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("x-new"), None)]
    });
    let handle = rig.handle;
    rig.begin(&mut cx, 0, "a first message");
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("x-new", cx));
    });
    render(&mut cx, handle);
    press(&mut cx, handle, "f2");
    assert!(has(&mut cx, handle, ("session-rename", 0_usize)));
    press(&mut cx, handle, "escape");
    assert!(!has(&mut cx, handle, ("session-rename", 0_usize)));
}

/// The strip over the centre column: there at every width, with the pane's
/// toggle; a double click on it asks the window to zoom and a click on the
/// toggle does not; with the sidebar hidden it holds the gutter's parts.
pub(crate) fn the_strip_is_the_windows_handle(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    for width in [1440., 1100.] {
        let rig = rig(&mut cx, width, 0, true, None, |window, cx| {
            vec![session(window, cx, &lulu, Some("s-1"), None)]
        });
        let handle = rig.handle;
        assert!(has(&mut cx, handle, "strip"), "at {width}");
        assert!(has(&mut cx, handle, "pane-toggle"));
        let strip = bounds_of(&mut cx, handle, "strip");
        assert!((strip.size.height.as_f32() - 34.).abs() < f32::EPSILON);
        assert!(
            bounds_of(&mut cx, handle, "pane-toggle").bottom() <= strip.bottom(),
            "the toggle is in the strip, not over the transcript"
        );
        assert_eq!(cx.update(|cx| rig.shell.read(cx).zoom_requests()), 0);
        cx.update_window(handle.into(), |_, window, cx| {
            window.double_click("strip", cx);
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| rig.shell.read(cx).zoom_requests()),
            1,
            "a double click on the strip zooms the window"
        );
        // The transcript starts under the strip.
        rig.begin(&mut cx, 0, "a message");
        let transcript = bounds_of(&mut cx, handle, "transcript");
        assert!(transcript.top() >= strip.bottom());
        click(&mut cx, handle, "pane-toggle");
        assert_eq!(
            cx.update(|cx| rig.shell.read(cx).zoom_requests()),
            1,
            "the toggle's click is not the strip's"
        );

        // Hidden sidebar: the gutter's parts are in the strip.
        press(&mut cx, handle, "cmd-b");
        assert!(has(&mut cx, handle, "strip-title"));
        assert!(has(&mut cx, handle, "show-sidebar"));
        assert!(bounds_of(&mut cx, handle, "show-sidebar").top() >= strip.top());
    }
}

/// A workspace's header: under the pointer the branch gives way to `…` (no
/// × over it), its menu is New session, Reveal folder and Close workspace, and
/// the keyboard reaches it first (`⇥`), with `⌘.` opening the menu.
pub(crate) fn the_workspace_header_swaps_its_branch_for_a_menu(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-run"), None)]
    });
    let handle = rig.handle;
    assert!(has(&mut cx, handle, ("branch", 0_usize)));
    assert!(!has(&mut cx, handle, ("group-more", 0_usize)));
    assert!(!has(&mut cx, handle, ("close-workspace", 0_usize)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("group", 0_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("group-more", 0_usize)));
    assert!(
        !has(&mut cx, handle, ("branch", 0_usize)),
        "replaced, not covered"
    );

    // The keyboard: `⇥` from the search field lands on the header.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("session", 0_usize), cx);
    })
    .unwrap();
    press(&mut cx, handle, "cmd-shift-f");
    // The view button first, then the header.
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "down");
    assert!(has(&mut cx, handle, ("group-more", 0_usize)));
    press(&mut cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        [
            "New session",
            "New session in a worktree",
            "Reveal folder",
            "Edit project…",
            "Archive all done",
            "Close workspace"
        ]
    );
    let (header, sheet) = (
        bounds_of(&mut cx, handle, ("group", 0_usize)),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    assert!(sheet.top() >= header.bottom() - px(1.));
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    // `↓` goes on to the first row.
    press(&mut cx, handle, "down");
    assert!(has(&mut cx, handle, ("session-more", 0_usize)));
}

/// The board of the workspace header: the first workspace folded to its
/// header (the closed folder, its branch), the second open with the pointer on
/// its header, its branch replaced by `…` and its menu open.
pub(crate) fn workspace_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, design_rows(), Some("main".to_string()));
            shell.set_saved(
                &coco,
                saved(&[
                    ("s-bridge", "Refactor the bridge", "1h ago"),
                    ("s-c1", "What is this project about?", "24d ago"),
                ]),
                Some("bridge-rewrite".to_string()),
            );
            board_git(shell, &lulu, &coco);
        });
    });
    let handle = rig.handle;
    render(&mut cx, handle);
    // The first workspace is folded to its header, the closed folder before
    // its name; the second is open.
    // (Not by a click: the pointer would stay on its header, and the
    // header under the pointer shows `…` in its branch's place.)
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.toggle_collapse(0, cx));
    });
    render(&mut cx, handle);
    assert_eq!(folder_of(&mut cx, handle, 0), "collapsed");
    assert_eq!(folder_of(&mut cx, handle, 1), "open");
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("group", 1_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.open_group_menu(1, None, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("group-more", 1_usize)));
    assert!(!has(&mut cx, handle, ("branch", 1_usize)));
    assert!(
        has(&mut cx, handle, ("branch", 0_usize)),
        "the other keeps its"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-sidebar-workspace", dark),
    );
}

/// The board of a selection (`app.md` §11): the Sidebar board's window with two
/// open sessions selected (the one that ended and the one in front, the first
/// also in Needs you), the pointer on one of them and the selection's menu
/// open: Archive 2 sessions, Close 2 sessions, Delete 2 sessions….
pub(crate) fn selection_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = design_rig(&mut cx);
    let handle = rig.handle;
    assert_eq!(rig.row(&mut cx, 1).0, "Shell card says esc skip");
    assert_eq!(rig.row(&mut cx, 2).0, "Markdown in the app's own style");
    cmd_click(&mut cx, handle, ("session", 1_usize));
    cmd_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["s-t2", "s-md"]);
    right_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        [
            "Archive 2 sessions",
            "Close 2 sessions",
            "Delete 2 sessions…"
        ]
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-sidebar-selection", dark),
    );
}

/// The strip says where you are and acts on it: the session's title, the
/// workspace's folder and branch, the changes the session's tools made, and
/// the title's menu, whose Rename edits the title in the strip (also with the
/// sidebar hidden).
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn the_strip_says_where_you_are(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    assert_eq!(
        label_of(&mut cx, handle, "strip-title"),
        "Chips take syn_* colours"
    );
    assert!(has(&mut cx, handle, "strip-folder"));
    assert_eq!(label_of(&mut cx, handle, "strip-branch"), "main");
    assert!(
        !has(&mut cx, handle, "strip-changes"),
        "nothing changed: no pill"
    );
    // The rule along the strip's bottom edge is its border; the strip's
    // contents are inside it.
    let strip = bounds_of(&mut cx, handle, "strip");
    assert!(bounds_of(&mut cx, handle, "strip-title").bottom() <= strip.bottom());

    // What the tools changed: the pill, and a click opens the pane on Changes.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |ws, cx| {
            ws.set_changes(
                vec![
                    super::boards::changed("src/a.rs", 10, 1),
                    super::boards::changed("src/b.rs", 4, 2),
                ],
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        label_of(&mut cx, handle, "strip-changes"),
        "2 files · +14 −3"
    );
    click(&mut cx, handle, "strip-changes");
    assert!(cx.update(|cx| {
        let ws = rig.sessions[0].read(cx);
        ws.pane_open() && ws.pane_tab() == lulu_app::views::Tab::Changes
    }));
    click(&mut cx, handle, "pane-toggle");

    // The title's menu is the session's: Rename edits it in the strip, with
    // the sidebar hidden too.
    press(&mut cx, handle, "cmd-b");
    assert!(cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
    click(&mut cx, handle, "strip-title");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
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
    let (title, sheet) = (
        bounds_of(&mut cx, handle, "strip-title"),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    assert!(
        (title.left() - sheet.left()).as_f32().abs() < 1.5,
        "hung from it: {title:?} {sheet:?}"
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(has(&mut cx, handle, "strip-rename"));
    assert!(!has(&mut cx, handle, "strip-title"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("Strip rename", cx);
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert!(!has(&mut cx, handle, "strip-rename"));
    assert_eq!(label_of(&mut cx, handle, "strip-title"), "Strip rename");
    // `esc` leaves an edit as it was.
    click(&mut cx, handle, "strip-title");
    click(&mut cx, handle, ("menu-item", 0_usize));
    press(&mut cx, handle, "escape");
    assert_eq!(label_of(&mut cx, handle, "strip-title"), "Strip rename");
    press(&mut cx, handle, "cmd-b");
}

/// The board of the strip: the session's title with its menu open, the
/// workspace's folder and branch, and the changes the tools made.
pub(crate) fn strip_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        let ws = session(window, cx, &lulu, Some("s-md"), None);
        ws.update(cx, |ws, cx| {
            ws.set_changes(
                vec![
                    super::boards::changed("clients/app/src/views/strip.rs", 120, 6),
                    super::boards::changed("docs/design/app.md", 24, 9),
                    super::boards::changed("clients/app/tests/screenshots/sidebar.rs", 40, 0),
                ],
                cx,
            );
        });
        vec![ws]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, design_rows(), Some("main".to_string()));
            board_git(shell, &lulu, &folder("coco-mcp-inspector"));
        });
    });
    let handle = rig.handle;
    render(&mut cx, handle);
    click(&mut cx, handle, "strip-title");
    assert!(cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    assert_eq!(
        label_of(&mut cx, handle, "strip-changes"),
        "3 files · +184 −15"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-strip", dark),
    );
}

// -- archive (`app.md` §7, §13) ---------------------------------------------

/// Whether the memory capability has `id` archived; `None` when it has no
/// such session.
fn stored_archived(memory: &Memory, id: &'static str) -> Option<bool> {
    let store = Arc::clone(&memory.env.memory);
    memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(10), async move {
            store.session_meta(id).await
        })
        .unwrap()
        .map(|meta| meta.archived)
}

/// Put `id` away through the SDK, as the TUI's `/archive` does, and read the
/// lists again.
fn archive_through_the_sdk(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    memory: &Memory,
    id: &'static str,
) {
    let store = Arc::clone(&memory.env.memory);
    let said = memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(10), async move {
            agent::sessions::archive(store.as_ref(), id, true, false).await
        })
        .unwrap();
    assert!(
        matches!(said, agent::sessions::Outcome::Archived(_)),
        "{said:?}"
    );
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
}

/// The notices the session `at` shows.
pub(crate) fn notices_of(cx: &mut HeadlessAppContext, rig: &Rig, at: usize) -> Vec<String> {
    cx.update(|cx| rig.sessions[at].read(cx).notices.clone())
}

/// The notices of every session open in the window.
fn shown_notices(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<String> {
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        (0..shell.open_count())
            .filter_map(|at| shell.session(at))
            .flat_map(|ws| ws.read(cx).notices.clone())
            .collect()
    })
}

/// A right click on the element `id`, which opens its menu.
pub(crate) fn right_click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// The Archived board (`app.md` §11): the column lists the archived sessions
/// of both workspaces by time under the day groups, each row's meta its time
/// and its workspace, `← Back to sessions` on top, Needs you not drawn though
/// a session waits, and a row with its menu open (Restore, Reveal folder,
/// Copy session id, Delete…). It is reached as a person reaches it: the view
/// menu at the search field.
#[allow(clippy::too_many_lines, reason = "one board, read top to bottom")]
pub(crate) fn archived_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_archived(
                &lulu,
                saved(&[
                    ("a-1", "Plan the archive menu", "2h ago"),
                    ("a-2", "Explain capabilities/", "yesterday"),
                    ("a-3", "Image read: the sidebar dots", "3d ago"),
                    ("a-4", "Markdown in the app's own style", "12d ago"),
                ]),
            );
            shell.set_archived(
                &coco,
                saved(&[
                    ("a-5", "What is this project about?", "1h ago"),
                    ("a-6", "Headless screenshot flows", "5d ago"),
                    ("a-7", "Refactor the bridge, first try", "30d ago"),
                ]),
            );
        });
    });
    let handle = rig.handle;
    // A session waits, so that Needs you is there to be left out.
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, bridge_question(3));
    assert!(has(&mut cx, handle, "needs-you"));
    assert!(has(&mut cx, handle, ("session", 0_usize)));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Workspaces
    );

    // The view menu at the search field: By workspace (checked), a separator,
    // Archived.
    click(&mut cx, handle, "view-menu");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["By workspace", "By time", "Archived"]
    );
    let (button, sheet) = (
        bounds_of(&mut cx, handle, "view-menu"),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    assert!(
        (button.right() - sheet.right()).as_f32().abs() < 1.5,
        "the sheet ends where the button does: {button:?} {sheet:?}"
    );
    assert!(sheet.top() >= button.bottom());
    click(&mut cx, handle, ("menu-item", 2_usize));
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Archived
    );

    // The way back on top; Needs you and the workspaces are not drawn.
    assert_eq!(
        label_of(&mut cx, handle, "archived-back"),
        "Back to sessions"
    );
    assert!(!has(&mut cx, handle, "needs-you"), "Needs you is not drawn");
    assert!(!has(&mut cx, handle, ("session", 0_usize)));
    assert!(!has(&mut cx, handle, ("group", 0_usize)));
    // By time across both workspaces, under the day groups: the empty
    // group (this week's: three days and five are in it, none is empty here)
    // is left out only when it has nothing.
    let headings: Vec<String> = (0..4_usize)
        .map(|at| label_of(&mut cx, handle, ("age", at)))
        .collect();
    assert_eq!(headings, ["Today", "Yesterday", "Last 7 days", "Older"]);
    assert!(!has(&mut cx, handle, ("age", 4_usize)));
    let rows: Vec<(String, String, String)> = (0..7_usize)
        .map(|at| {
            (
                label_of(&mut cx, handle, ("archived-session", at)),
                value_of(&mut cx, handle, ("archived-session", at)),
                label_of(&mut cx, handle, ("archived-workspace", at)),
            )
        })
        .collect();
    let expected = [
        (
            "What is this project about?",
            "1h ago",
            "coco-mcp-inspector",
        ),
        ("Plan the archive menu", "2h ago", "lulu-coding-agent"),
        ("Explain capabilities/", "yesterday", "lulu-coding-agent"),
        (
            "Image read: the sidebar dots",
            "3 days ago",
            "lulu-coding-agent",
        ),
        (
            "Headless screenshot flows",
            "5 days ago",
            "coco-mcp-inspector",
        ),
        (
            "Markdown in the app's own style",
            "12 days ago",
            "lulu-coding-agent",
        ),
        (
            "Refactor the bridge, first try",
            "30 days ago",
            "coco-mcp-inspector",
        ),
    ];
    for (at, (title, time, workspace)) in expected.iter().enumerate() {
        assert_eq!(
            rows[at],
            (
                (*title).to_string(),
                (*time).to_string(),
                (*workspace).to_string()
            ),
            "row {at}"
        );
    }
    assert!(!has(&mut cx, handle, ("archived-session", 7_usize)));
    // No icon says a row is archived: every row of the view is. Its slot is
    // there, empty, until the `…` takes its place (never both, never neither).
    for at in 0..7_usize {
        assert_ne!(
            has(&mut cx, handle, ("archived-state", at)),
            has(&mut cx, handle, ("archived-more", at)),
            "row {at}"
        );
    }
    // The workspace is no wider than 90 px and the title keeps 120 px.
    for at in 0..7_usize {
        let (title, label) = (
            bounds_of(&mut cx, handle, ("archived-title", at)),
            bounds_of(&mut cx, handle, ("archived-workspace", at)),
        );
        assert!(label.size.width.as_f32() <= 90.5, "row {at}: {label:?}");
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > label.size.width,
            "row {at}: the title keeps 120 px and is wider than the label: {title:?} {label:?}"
        );
    }

    // A row's menu, hung from its `…`, which replaces the empty slot under the
    // pointer.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("archived-session", 1_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    click(&mut cx, handle, ("archived-more", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["Restore", "Reveal folder", "Copy session id", "Delete…"]
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-sidebar-archived", dark),
    );
}

/// Archive from a row's menu and from `⇧⌘A`, on real memory: the session
/// leaves the column at once and stays on disk marked, an open one is closed
/// first, the SDK's words are said, and a turn that runs refuses with the
/// SDK's notice and keeps the session open and unmarked.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn archiving_from_the_menu_and_the_key(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;

    // The menu of a saved row that is not open: Archive between Copy session
    // id and Delete…, with its key.
    right_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        [
            "Rename",
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 4_usize));
    assert_eq!(asked(&mut cx, &rig), None, "Archive asks nothing");
    // Gone from the column at once, before the lists are read again.
    assert!(
        !titles(&mut cx, &rig, 4)
            .iter()
            .any(|title| title == "Plan the sidebar rail"),
        "the row left the column"
    );
    wait_for(&mut cx, handle, "the mark", |_| {
        stored_archived(&memory, "w-1") == Some(true)
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[0];
            group.saved.len() == 2
        })
    });
    wait_for(&mut cx, handle, "the SDK's words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str) == Some("Archived Plan the sidebar rail")
    });
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 2);

    // The key archives the session in front: it is open, so it is closed
    // first, and the window lands on the other session.
    assert_eq!(rig.front(&mut cx), 0);
    click(&mut cx, handle, "composer");
    press(&mut cx, handle, "cmd-shift-a");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).open_count()),
        1,
        "the session left the window at once"
    );
    wait_for(&mut cx, handle, "the mark", |_| {
        stored_archived(&memory, "w-3") == Some(true)
    });
    assert_eq!(rig.front(&mut cx), 0, "the other session is in front");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].saved.len() == 1)
    });
    assert_eq!(
        titles(&mut cx, &rig, 3),
        [
            "Count unread turns",
            "Refactor the bridge",
            "Headless screenshot flows"
        ]
    );

    // A turn that runs refuses it, on the menu and on the key, with the
    // SDK's notice: nothing is closed, nothing is marked.
    rig.begin(&mut cx, 1, "keep running");
    // A turn started puts its session on top of its workspace.
    let running = titles(&mut cx, &rig, 3)
        .iter()
        .position(|title| title == "Headless screenshot flows")
        .unwrap();
    right_click(&mut cx, handle, ("session", running));
    let words = cx.update(|cx| rig.shell.read(cx).menu_words());
    let archive = words.iter().position(|word| *word == "Archive").unwrap();
    click(&mut cx, handle, ("menu-item", archive));
    assert_eq!(asked(&mut cx, &rig), None);
    let refusal = "Session p-2 is in use; finish or cancel the turn first.";
    wait_for(&mut cx, handle, "the refusal", |cx| {
        notices_of(cx, &rig, 1).last().map(String::as_str) == Some(refusal)
    });
    press(&mut cx, handle, "cmd-shift-a");
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 1);
    assert_eq!(stored_archived(&memory, "p-2"), Some(false));
    assert!(
        titles(&mut cx, &rig, 3)
            .iter()
            .any(|title| title == "Headless screenshot flows"),
        "its row stays"
    );

    // A question waiting on you refuses it too, with the same notice.
    cx.update(|cx| rig.sessions[1].update(cx, |ws, _| ws.notices.clear()));
    rig.play(&mut cx, 1, bridge_question(3));
    assert!(has(&mut cx, handle, ("needs-session", 0_usize)));
    press(&mut cx, handle, "cmd-shift-a");
    wait_for(&mut cx, handle, "the refusal while it waits", |cx| {
        notices_of(cx, &rig, 1).last().map(String::as_str) == Some(refusal)
    });
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 1);
    assert_eq!(stored_archived(&memory, "p-2"), Some(false));

    // The empty session reads the record of the newest session that is not
    // archived: w-3 and w-1 are away, so the workspace offers w-2's, which
    // changed one file; the archived ones have no record to offer.
    let (store, worktree) = (Arc::clone(&memory.env.memory), memory.worktree.clone());
    let layout = store.layout("w-2").expect("a layout");
    let changes = worktree.join(&layout.changes);
    std::fs::create_dir_all(&changes).unwrap();
    let changed = worktree.join("changed-by-w-2.txt");
    std::fs::write(&changed, "changed\n").unwrap();
    std::fs::write(
        changes.join("index.jsonl"),
        serde_json::json!({"op": "begin", "path": changed, "base": null}).to_string() + "\n",
    )
    .unwrap();
    let starters = memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(20), async move {
            lulu_app::starters::gather(worktree, store).await
        })
        .unwrap();
    assert_eq!(
        starters
            .chips
            .iter()
            .map(lulu_app::starters::Starter::text)
            .collect::<Vec<_>>(),
        ["Review the file the last session changed"],
        "an archived session is not offered"
    );

    // An id that was reserved and never saved is not closed for it: the SDK's
    // words, and the session stays open.
    let worktree = memory.worktree.clone();
    let ghost = rig_with_env(&mut cx, &memory, |window, cx| {
        vec![session(window, cx, &worktree, Some("ghost"), None)]
    });
    click(&mut cx, ghost.handle, "composer");
    press(&mut cx, ghost.handle, "cmd-shift-a");
    wait_for(&mut cx, ghost.handle, "the words", |cx| {
        notices_of(cx, &ghost, 0).last().map(String::as_str)
            == Some(agent::present::ARCHIVE_NOTHING_SAVED)
    });
    assert_eq!(cx.update(|cx| ghost.shell.read(cx).open_count()), 1);

    // Nothing said yet, nothing saved to put away: the SDK's words.
    let lulu = super::boards::repo();
    let scripted = super::sessions::rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, None, None)]
    });
    click(&mut cx, scripted.handle, "composer");
    press(&mut cx, scripted.handle, "cmd-shift-a");
    assert_eq!(
        notices_of(&mut cx, &scripted, 0).last().map(String::as_str),
        Some(agent::present::ARCHIVE_NOTHING_SAVED)
    );
}

/// Archive all done from the header's menu of the workspace at `group`: the
/// ask that comes up once the workspace's sessions are read, its title and its
/// words.
fn ask_to_archive_all(cx: &mut HeadlessAppContext, rig: &Rig, group: usize) -> (String, String) {
    right_click(cx, rig.handle, ("group", group));
    click(cx, rig.handle, ("menu-item", 4_usize));
    wait_for(cx, rig.handle, "the ask", |cx| asked(cx, rig).is_some());
    asked(cx, rig).unwrap()
}

/// Archive all done on a workspace's header, on real memory: one ask on the
/// Close ask's card that counts the idle sessions (`Archive 3 sessions?`,
/// Archive / Keep), `esc` keeps, the button archives them all, the open one
/// closes and the window lands on an empty session of the workspace; a
/// session that runs stays, and says so in the ask.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn archive_all_done_asks_once(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;

    let (title, body) = ask_to_archive_all(&mut cx, &rig, 0);
    assert_eq!(title, "Archive 3 sessions?");
    assert!(body.contains("Archived brings them back"), "{body}");
    assert_eq!(label_of(&mut cx, handle, "close-ask-yes"), "Archive");
    assert_eq!(label_of(&mut cx, handle, "close-ask-no"), "Keep");
    // `⏎`, `esc` and the close keys keep everything.
    press(&mut cx, handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None);
    ask_to_archive_all(&mut cx, &rig, 0);
    press(&mut cx, handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None, "⌘W keeps them");
    for id in ["w-1", "w-2", "w-3"] {
        assert_eq!(stored_archived(&memory, id), Some(false), "{id}");
    }
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 2);

    // Archive: all three, the open one included, which is in front.
    ask_to_archive_all(&mut cx, &rig, 0);
    click(&mut cx, handle, "close-ask-yes");
    assert_eq!(asked(&mut cx, &rig), None);
    for id in ["w-1", "w-2", "w-3"] {
        wait_for(&mut cx, handle, "the marks", |_| {
            stored_archived(&memory, id) == Some(true)
        });
    }
    wait_for(&mut cx, handle, "an empty session of the workspace", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            let Some(front) = shell.front() else {
                return false;
            };
            let front = front.read(cx);
            shell.open_count() == 2
                && front.current.is_none()
                && !front.conversation.has_turns()
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[0];
            group.saved.is_empty()
        })
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Archived 3 sessions".to_string())
    });
    // Nothing idle is left in it: a notice, no ask.
    right_click(&mut cx, handle, ("group", 0_usize));
    click(&mut cx, handle, ("menu-item", 4_usize));
    wait_for(&mut cx, handle, "the notice", |cx| {
        shown_notices(cx, &rig).contains(&"Nothing to archive in lulu-sidebar-wt.".to_string())
    });
    assert_eq!(asked(&mut cx, &rig), None);

    // A workspace with a session in use: the one that runs stays, and the ask
    // counts the other alone.
    rig.begin(&mut cx, 1, "keep running");
    let repository = cx.update(|cx| {
        rig.shell
            .read(cx)
            .groups()
            .iter()
            .position(|group| group.name == "coco-sidebar-repo")
            .unwrap()
    });
    let (title, body) = ask_to_archive_all(&mut cx, &rig, repository);
    assert_eq!(title, "Archive 1 session?");
    assert!(body.contains("1 session in use stays"), "{body}");
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the mark", |_| {
        stored_archived(&memory, "p-1") == Some(true)
    });
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 2);
    // Settled before the window goes: the words said, the lists read.
    wait_for(&mut cx, handle, "the words and the lists", |cx| {
        shown_notices(cx, &rig).contains(&"Archived Refactor the bridge".to_string())
            && cx.update(|cx| rig.shell.read(cx).groups()[repository].saved.len() == 1)
    });
}

/// The Archived view on real memory: reached from the view menu, rows with
/// their time and workspace, Restore from the menu and the button, Delete…
/// asking as it does in the column, `esc` from a row and the way back going
/// back, and the rail not drawing the view at all.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn restoring_from_the_archived_view(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[0];
            group.saved.len() == 1
        })
    });
    // Out of the column, in no row of it.
    assert!(!titles(&mut cx, &rig, 3)
        .iter()
        .any(|title| title == "Count unread turns" || title == "Plan the sidebar rail"));

    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    assert!(has(&mut cx, handle, "archived-back"));
    // The archived sessions are read when the view opens, not before.
    wait_for(&mut cx, handle, "the archived lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].archived.len() == 2)
    });
    let rows: Vec<(String, String)> = (0..2_usize)
        .map(|at| {
            (
                label_of(&mut cx, handle, ("archived-session", at)),
                value_of(&mut cx, handle, ("archived-session", at)),
            )
        })
        .collect();
    let titles_here: Vec<_> = rows.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles_here, ["Count unread turns", "Plan the sidebar rail"]);
    for at in 0..2_usize {
        assert_eq!(
            label_of(&mut cx, handle, ("archived-workspace", at)),
            "lulu-sidebar-wt",
            "each row names its workspace"
        );
    }

    // Restore from the menu: back in its workspace's list, with the SDK's
    // words, and gone from Archived.
    right_click(&mut cx, handle, ("archived-session", 1_usize));
    click(&mut cx, handle, ("menu-item", 0_usize));
    wait_for(&mut cx, handle, "the mark to go", |_| {
        stored_archived(&memory, "w-1") == Some(false)
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[0];
            group.saved.len() == 2 && group.archived.len() == 1
        })
    });
    assert_eq!(
        notices_of(&mut cx, &rig, 0).last().map(String::as_str),
        Some("Restored Plan the sidebar rail")
    );
    assert!(!has(&mut cx, handle, ("archived-session", 1_usize)));

    // The `…` alone replaces the meta under the pointer (no Restore button;
    // Restore is the menu's first item): another workspace's archived
    // session, put away through the SDK.
    archive_through_the_sdk(&mut cx, &rig, &memory, "p-1");
    wait_for(&mut cx, handle, "the second archived row", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[1].archived.len() == 1)
    });
    assert_eq!(
        label_of(&mut cx, handle, ("archived-session", 1_usize)),
        "Refactor the bridge"
    );
    assert_eq!(
        label_of(&mut cx, handle, ("archived-workspace", 1_usize)),
        "coco-sidebar-repo"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("archived-session", 1_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("archived-more", 1_usize)));
    assert!(!has(&mut cx, handle, ("archived-restore", 1_usize)));
    click(&mut cx, handle, ("archived-more", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words())[0],
        "Restore"
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    wait_for(&mut cx, handle, "the mark to go", |_| {
        stored_archived(&memory, "p-1") == Some(false)
    });
    wait_for(&mut cx, handle, "the row to go", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[1].archived.is_empty())
    });
    assert!(!has(&mut cx, handle, ("archived-session", 1_usize)));

    // Delete… asks as it does in the column, and `esc` keeps.
    right_click(&mut cx, handle, ("archived-session", 0_usize));
    click(&mut cx, handle, ("menu-item", 3_usize));
    assert_eq!(
        asked(&mut cx, &rig).map(|(title, _)| title),
        Some("Delete session w-2?".to_string())
    );
    press(&mut cx, handle, "escape");
    assert_eq!(stored_archived(&memory, "w-2"), Some(true));

    // The view button is a stop of the keyboard: `⇥` from the search field
    // lands on it and `⏎` opens its menu.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "enter");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["By workspace", "By time", "Archived"]
    );
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));

    // The keyboard: `⇥` from the search field lands on the view button, `↓` on
    // the way back, `↓` again on the first row, and `esc` there goes back to
    // the sessions.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "escape");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Workspaces
    );
    assert!(has(&mut cx, handle, ("session", 0_usize)));
    assert!(!has(&mut cx, handle, "archived-back"));
    assert!(titles(&mut cx, &rig, 4)
        .iter()
        .any(|title| title == "Plan the sidebar rail"));

    // The way back is a row as well; the view menu and the palette's Settings
    // group reach the view too.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    click(&mut cx, handle, "archived-back");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Workspaces
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::View::Archived),
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "archived-back"));

    // The rail has no view to show: it lists the open sessions as it does.
    let narrow = open_real_rig(&mut cx, &memory, 1100.);
    cx.update_window(narrow.handle.into(), |_, window, cx| {
        narrow.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::View::Archived),
                window,
                cx,
            );
        });
    })
    .unwrap();
    wait_for(&mut cx, narrow.handle, "the archived list", |cx| {
        cx.update(|cx| narrow.shell.read(cx).groups()[0].archived.len() == 1)
    });
    assert!(has(&mut cx, narrow.handle, "rail-hide"));
    assert!(!has(&mut cx, narrow.handle, "archived-back"));

    wait_for(&mut cx, handle, "the archived list", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].archived.len() == 1)
    });
    // A click on a row opens the session, which restores it (the agent's
    // `LoadSession` says so) and returns the column to the workspaces.
    click(&mut cx, handle, ("archived-session", 0_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Workspaces,
        "the column lists the workspaces again"
    );
    wait_for(&mut cx, handle, "the mark to go", |_| {
        stored_archived(&memory, "w-2") == Some(false)
    });
    wait_for(&mut cx, handle, "the session to open, restored", |cx| {
        cx.update(|cx| {
            rig.shell.read(cx).front().is_some_and(|front| {
                let front = front.read(cx);
                front.current.as_deref() == Some("w-2")
                    && front
                        .saying(cx)
                        .is_some_and(|said| said == "Restored Count unread turns")
            })
        })
    });
    wait_for(&mut cx, handle, "its row in the list", |cx| {
        cx.update(|cx| {
            rig.shell.read(cx).groups()[0]
                .saved
                .iter()
                .any(|row| row.id == "w-2")
        })
    });
}

/// Search finds an archived session by its title and by its transcript, marks
/// the result `archived` in its meta, and opening it restores it: the agent's
/// `LoadSession` takes the mark off and the window says so.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn search_finds_an_archived_session_and_opening_it_restores_it(
    mut cx: HeadlessAppContext,
) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].saved.len() == 1)
    });
    let found = |cx: &mut HeadlessAppContext, query: &str| {
        press(cx, handle, "cmd-shift-f");
        click(cx, handle, "search");
        cx.update_window(handle.into(), |_, window, cx| window.input(query, cx))
            .unwrap();
        cx.advance_clock(Duration::from_millis(300));
        wait_for(cx, handle, "the search to find it", |cx| {
            cx.advance_clock(Duration::from_millis(50));
            has(cx, handle, ("result", 0_usize))
        });
    };

    // By title: marked, and so is the one a transcript holds.
    found(&mut cx, "sidebar rail");
    assert_eq!(
        label_of(&mut cx, handle, ("result-meta", 0_usize))
            .split(" · ")
            .last(),
        Some("archived")
    );
    assert!(label_of(&mut cx, handle, ("result-meta", 0_usize)).starts_with("lulu-sidebar-wt · "));
    // A session that is not archived is not marked.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.clear_search(window, cx));
    })
    .unwrap();
    found(&mut cx, "bridge");
    let mut metas: Vec<String> = Vec::new();
    for at in 0..4_usize {
        if has(&mut cx, handle, ("result-meta", at)) {
            metas.push(label_of(&mut cx, handle, ("result-meta", at)));
        }
    }
    assert!(!metas.is_empty());
    assert!(
        metas.iter().any(|meta| !meta.ends_with("archived")),
        "{metas:?}"
    );

    // The transcript of the archived "Count unread turns" holds `unread`.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.clear_search(window, cx));
    })
    .unwrap();
    found(&mut cx, "state is done");
    assert!(has(&mut cx, handle, ("quote", 0_usize)), "a transcript hit");
    assert!(label_of(&mut cx, handle, ("result-meta", 0_usize)).ends_with("· archived"));

    // Opening it restores it: the mark is off, the window says so, the
    // session is open in front and listed again.
    click(&mut cx, handle, ("result", 0_usize));
    wait_for(&mut cx, handle, "the mark to go", |_| {
        stored_archived(&memory, "w-2") == Some(false)
    });
    wait_for(&mut cx, handle, "the session to open", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell
                .front()
                .is_some_and(|front| front.read(cx).current.as_deref() == Some("w-2"))
        })
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .front()
                .and_then(|front| front.read(cx).saying(cx))
                .is_some_and(|said| said == "Restored Count unread turns")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[0];
            group.saved.iter().any(|row| row.id == "w-2")
        })
    });
}

/// Archive all done reaches every session of the workspace: the ones the fold
/// hides and the ones past the sidebar's fifty. The repository holds fifty-seven
/// (the sidebar reads fifty), one of them open and running, and the ask counts
/// the fifty-six that are not in use.
pub(crate) fn archive_all_done_reaches_past_the_sidebars_fifty(mut cx: HeadlessAppContext) {
    let memory = memory_with(55);
    let rig = open_real_rig(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.groups().len() == 2 && shell.groups()[1].saved.len() == 50
        })
    });
    assert!(
        has(&mut cx, handle, ("fold", 1_usize)),
        "the fold hides most"
    );
    rig.begin(&mut cx, 1, "keep running");
    let (title, body) = ask_to_archive_all(&mut cx, &rig, 1);
    assert_eq!(title, "Archive 56 sessions?");
    assert!(body.ends_with(" 1 session in use stays."), "{body}");
    click(&mut cx, handle, "close-ask-yes");
    for id in ["p-1", "x-1", "x-55"] {
        wait_for(&mut cx, handle, "the marks", |_| {
            stored_archived(&memory, id) == Some(true)
        });
    }
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[1];
            group.saved.len() == 1 && group.saved[0].id == "p-2"
        })
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Archived 56 sessions".to_string())
    });
}

// -- By time -------------------------------------------------------------------

/// The two boards' workspaces for the By time checks: sessions from today to
/// a month ago in both, and four open: the one in front, one running, one
/// that ended while nobody looked and one that waits.
fn time_rig(cx: &mut HeadlessAppContext) -> Rig {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &lulu, Some("s-explain"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-t2"), None),
        ]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            let mut rows = saved(&[
                ("s-md", "Markdown in the app's own style", "now"),
                ("s-explain", "Explain capabilities/", "1m ago"),
                ("s-sidebar", "Sidebar sessions design", "3m ago"),
                ("s-t1", "What files did I just link?", "2h ago"),
                ("s-t2", "Shell card says esc skip", "4h ago"),
                ("s-t3", "Chips take syn_* colours", "9h ago"),
                ("s-y1", "Long paste as a chip", "yesterday"),
                ("s-w1", "Explain this project in ten lines", "3d ago"),
                ("s-o1", "Capabilities with Groq", "20d ago"),
            ]);
            // Two of them ran in worktrees, as on the Sidebar board: one with
            // commits of its own, one clean.
            for (id, name, branch) in [
                ("s-t1", WORKTREE_AHEAD, "lulu/link-files"),
                ("s-y1", WORKTREE_CLEAN, "lulu/syn-colours"),
            ] {
                if let Some(row) = rows.iter_mut().find(|row| row.id == id) {
                    row.tree = Some(lulu_app::sessions::Tree {
                        folder: super::boards::repo_dir().join(".lulu/worktrees").join(name),
                        branch: Some(branch.to_string()),
                    });
                }
            }
            shell.set_saved(&lulu, rows, Some("main".to_string()));
            shell.set_saved(
                &coco,
                saved(&[
                    ("s-bridge", "Refactor the bridge", "1h ago"),
                    ("s-c1", "What is this project about?", "5h ago"),
                    ("s-c2", "Headless screenshot flows", "yesterday"),
                    ("s-c3", "Revert told to the model", "6d ago"),
                    ("s-c4", "The first try at the bridge", "24d ago"),
                ]),
                Some("bridge-rewrite".to_string()),
            );
            board_git(shell, &lulu, &coco);
        });
    });
    // The window is behind, as it is for the whole board: the system
    // announces the question, and no card is over the sidebar.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.begin(cx, 1, "explain capabilities");
    rig.play(
        cx,
        1,
        vec![super::boards::read("c1", super::cards::SHELL_RS)],
    );
    // The light on the running title is caught mid-sweep, as on the Sidebar board.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |ws, cx| {
            ws.hold_light(LIGHT_AT);
            cx.notify();
        });
    });
    rig.begin(cx, 2, "refactor the bridge");
    rig.play(cx, 2, bridge_question(3));
    finish_turn(&rig, cx, 3, "say skip, not leave out");
    rig
}

/// The title and meta of the By time rows `0..count`.
fn time_rows(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    count: usize,
) -> Vec<(String, String)> {
    (0..count)
        .map(|at| {
            (
                label_of(cx, handle, ("session", at)),
                value_of(cx, handle, ("session", at)),
            )
        })
        .collect()
}

/// The By time board (`app.md` §11): every workspace's sessions in one list
/// under Today, Yesterday, Last 7 days and Older, newest first, each row naming
/// its workspace before its slot, Needs you on top and still
/// a mirror, no workspace header, a `+` at the search row, today's group folded
/// at six with `2 more`. It is reached as a person reaches it: the view menu at
/// the search field.
#[allow(clippy::too_many_lines, reason = "one board, read top to bottom")]
pub(crate) fn time_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = time_rig(&mut cx);
    let handle = rig.handle;
    assert!(has(&mut cx, handle, ("group", 0_usize)), "by workspace");
    assert!(!has(&mut cx, handle, "search-new"), "no + at the search");

    click(&mut cx, handle, "view-menu");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["By workspace", "By time", "Archived"]
    );
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Time
    );

    // No workspace header; the day groups, once each.
    assert!(!has(&mut cx, handle, ("group", 0_usize)));
    assert!(!has(&mut cx, handle, ("group", 1_usize)));
    let headings: Vec<String> = (0..4_usize)
        .map(|at| label_of(&mut cx, handle, ("age", at)))
        .collect();
    assert_eq!(headings, ["Today", "Yesterday", "Last 7 days", "Older"]);
    assert!(!has(&mut cx, handle, ("age", 4_usize)));

    // Needs you on top, a mirror: what waits and what ended, each naming its
    // workspace, and both rows are in their day group too.
    assert_eq!(label_of(&mut cx, handle, "needs-you"), "Needs you");
    assert_eq!(value_of(&mut cx, handle, "needs-you"), "2");
    assert_eq!(
        rig.needs_row(&mut cx, 0),
        (
            "Shell card says esc skip".to_string(),
            "done · main · 3 files changed".to_string()
        )
    );
    assert_eq!(
        rig.needs_row(&mut cx, 1),
        (
            "Refactor the bridge".to_string(),
            "waiting on you · bridge-rewrite · 2 commits ahead".to_string()
        )
    );
    assert_eq!(rig.needs_workspace(&mut cx, 0), "lulu-coding-agent");
    assert_eq!(rig.needs_workspace(&mut cx, 1), "coco-mcp-inspector");
    let (needs, first_heading) = (
        bounds_of(&mut cx, handle, "needs-you"),
        bounds_of(&mut cx, handle, ("age", 0_usize)),
    );
    assert!(needs.bottom() <= first_heading.top(), "Needs you is on top");

    // Today's group: the newest six of eight, newest activity first. The
    // running, the done and the waiting session lead (their agents did
    // something), then the saved ones by time; each row's tooltip says the
    // state or the time, and the row names its workspace.
    let rows = time_rows(&mut cx, handle, 13);
    let dirty = " · main · 3 files changed";
    let ahead = " · bridge-rewrite · 2 commits ahead";
    let said = |at: usize, title: &str, when: &str| {
        assert_eq!(
            (rows[at].0.as_str(), rows[at].1.as_str()),
            (title, when),
            "{rows:?}"
        );
    };
    said(0, "Explain capabilities/", &format!("running{dirty}"));
    said(1, "Shell card says esc skip", &format!("done{dirty}"));
    said(2, "Refactor the bridge", &format!("waiting on you{ahead}"));
    said(
        3,
        "Markdown in the app's own style",
        &format!("just now{dirty}"),
    );
    said(4, "Sidebar sessions design", &format!("3m ago{dirty}"));
    said(
        5,
        "What files did I just link?",
        "2h ago · lulu/link-files · 2 commits ahead",
    );
    assert_eq!(label_of(&mut cx, handle, ("day-fold", 0_usize)), "2 more");
    assert!(!has(&mut cx, handle, ("day-fold", 1_usize)), "two are few");
    // Then Yesterday, Last 7 days and Older, across both workspaces.
    said(6, "Long paste as a chip", "yesterday · lulu/syn-colours");
    said(7, "Headless screenshot flows", &format!("yesterday{ahead}"));
    said(
        8,
        "Explain this project in ten lines",
        &format!("3 days ago{dirty}"),
    );
    said(9, "Revert told to the model", &format!("6 days ago{ahead}"));
    said(10, "Capabilities with Groq", &format!("20 days ago{dirty}"));
    said(
        11,
        "The first try at the bridge",
        &format!("24 days ago{ahead}"),
    );
    // The slot holds the git icon, but for the rows that need you: the clean
    // worktree, the dirty workspace and the folder with commits ahead, in
    // their colours, and the light is on the running title.
    for (at, git) in [
        (0_usize, true),
        (1, false),
        (2, false),
        (3, true),
        (5, true),
    ] {
        assert_eq!(has(&mut cx, handle, ("session-git", at)), git, "row {at}");
    }
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            (("session-git", 0_usize).into(), Part::Whole, Role::Warn),
            (("session-git", 5_usize).into(), Part::Whole, Role::Ahead),
            (("session-git", 6_usize).into(), Part::Whole, Role::Hint),
            (("session-git", 7_usize).into(), Part::Whole, Role::Ahead),
        ],
    );
    assert!(
        super::theme::shows_role(
            &mut cx,
            handle,
            ("session-title", 0_usize).into(),
            Role::Glint
        ) > 0,
        "the light is on the running title"
    );
    assert!(!has(&mut cx, handle, ("session", 12_usize)), "no more rows");
    // Each row names its workspace, no wider than 90 px and cut to `…` before
    // the title is: the title, which says which session it is, keeps 120 px.
    for at in 0..12_usize {
        let (title, workspace) = (
            bounds_of(&mut cx, handle, ("session-title", at)),
            bounds_of(&mut cx, handle, ("session-workspace", at)),
        );
        assert!(
            workspace.size.width.as_f32() <= 90.5,
            "row {at}: the workspace is wider than 90 px: {workspace:?}"
        );
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > workspace.size.width,
            "row {at}: the title keeps 120 px and is wider than the workspace: {title:?} {workspace:?}"
        );
    }
    for (at, name) in [
        "lulu-coding-agent",
        "lulu-coding-agent",
        "coco-mcp-inspector",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(label_of(&mut cx, handle, ("session-workspace", at)), name);
    }
    // The session in front is marked, as in its workspace.
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("session", 3_usize))
            .and_then(|found| found.selected()))
            .unwrap(),
        Some(true)
    );
    // `+` is at the search row, with the view button after it.
    let (search, plus, view) = (
        bounds_of(&mut cx, handle, "search"),
        bounds_of(&mut cx, handle, "search-new"),
        bounds_of(&mut cx, handle, "view-menu"),
    );
    assert!(search.right() <= plus.left() && plus.right() <= view.left());
    assert_eq!(
        label_of(&mut cx, handle, "search-new"),
        "New session in lulu-coding-agent"
    );

    // The pointer is on a row of the second workspace: the slot gives way to
    // `…`, as in the workspaces' list, and the workspace's name stays. The
    // button is drawn in the slot's own box.
    let slot = bounds_of(&mut cx, handle, ("session-git", 7_usize));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("session", 7_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("session-more", 7_usize)));
    assert!(!has(&mut cx, handle, ("session-git", 7_usize)));
    assert!(has(&mut cx, handle, ("session-workspace", 7_usize)));
    assert_eq!(
        bounds_of(&mut cx, handle, ("session-more", 7_usize)),
        slot,
        "the `…` is where the slot was"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-sidebar-time", dark),
    );
}

/// Switching to By time and back: from the view menu, from the View menu of
/// the bar and from the palette's Settings group (each ends on the same view),
/// the fold of each day group on its own, `⌘1…9` counting the rows as drawn,
/// and the rail, which has no view to show.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
/// By time puts every workspace's rows in one list, and the list is a
/// scrolling column: when it is taller than the window, a row keeps the
/// height of §4 (`space::ROW`) instead of shrinking to fit (`flex_none`), so
/// the two views have the same rhythm.
pub(crate) fn a_crowded_by_time_list_keeps_its_rows_tall(mut cx: HeadlessAppContext) {
    use lulu_app::directory::View;
    let lulu = super::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("c-t0"), None)]
    });
    let handle = rig.handle;
    // Eight sessions in each of the four age groups: six shown and a fold
    // under each, more than a 900 px window holds.
    let mut rows = Vec::new();
    for (age, when) in [
        ("t", "1m ago"),
        ("y", "yesterday"),
        ("w", "3d ago"),
        ("o", "20d ago"),
    ] {
        for n in 0..8 {
            rows.push((format!("c-{age}{n}"), format!("Session {age} {n}"), when));
        }
    }
    let list: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), *when))
        .collect();
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_saved(&lulu, saved(&list), Some("main".to_string()));
            shell.run(lulu_app::keymap::Act::View(View::Time), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(cx.update(|cx| rig.shell.read(cx).view()), View::Time);
    let list = bounds_of(&mut cx, handle, "sessions");
    let last = bounds_of(&mut cx, handle, ("session", 23_usize));
    assert!(
        last.bottom() > list.bottom(),
        "the list overflows the window: last row ends at {}, the list at {}",
        last.bottom(),
        list.bottom()
    );
    for number in [0_usize, 5, 6, 12, 18, 23] {
        let row = bounds_of(&mut cx, handle, ("session", number));
        assert!(
            (row.size.height.as_f32()
                - lulu_app::theme::space::row(lulu_app::theme::TextSize::DEFAULT))
            .abs()
                < 0.5,
            "row {number} is {} tall in a crowded list",
            row.size.height
        );
    }
}

pub(crate) fn switching_to_by_time_and_back(mut cx: HeadlessAppContext) {
    use lulu_app::directory::View;
    let rig = time_rig(&mut cx);
    let handle = rig.handle;
    let view = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).view());
    assert_eq!(view(&mut cx), View::Workspaces);

    // The View menu of the bar (`Act::View`).
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(lulu_app::keymap::Act::View(View::Time), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(view(&mut cx), View::Time);
    assert!(has(&mut cx, handle, ("age", 0_usize)));
    // The view menu marks the one in use.
    click(&mut cx, handle, "view-menu");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["By workspace", "By time", "Archived"]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(view(&mut cx), View::Workspaces);
    assert!(has(&mut cx, handle, ("group", 0_usize)));
    assert!(!has(&mut cx, handle, ("age", 0_usize)));
    assert!(!has(&mut cx, handle, "search-new"));

    // The palette's Settings group: `Sidebar › By time`.
    press(&mut cx, handle, "cmd-k");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("sidebar by time", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    press(&mut cx, handle, "enter");
    assert_eq!(view(&mut cx), View::Time, "the palette's row");
    assert!(!has(&mut cx, handle, "palette-overlay"));

    // Each day group folds on its own: Today holds eight rows.
    assert_eq!(label_of(&mut cx, handle, ("day-fold", 0_usize)), "2 more");
    assert!(!has(&mut cx, handle, ("session", 12_usize)));
    click(&mut cx, handle, ("day-fold", 0_usize));
    assert_eq!(
        label_of(&mut cx, handle, ("day-fold", 0_usize)),
        "Show fewer"
    );
    let rows = time_rows(&mut cx, handle, 14);
    assert_eq!(rows[6].0, "What is this project about?");
    assert_eq!(rows[7].0, "Chips take syn_* colours");
    assert_eq!(rows[8].0, "Long paste as a chip", "Yesterday follows");
    assert!(!has(&mut cx, handle, ("session", 14_usize)));
    click(&mut cx, handle, ("day-fold", 0_usize));
    assert_eq!(label_of(&mut cx, handle, ("day-fold", 0_usize)), "2 more");

    // `⌘1…9` counts the rows as drawn: the fourth is today's fourth.
    press(&mut cx, handle, "cmd-4");
    assert_eq!(rig.front(&mut cx), 0, "Markdown in the app's own style");
    press(&mut cx, handle, "cmd-1");
    assert_eq!(rig.front(&mut cx), 1, "the running one, first of all");

    // The Archived view goes back to the grouping it came from.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    assert_eq!(view(&mut cx), View::Archived);
    click(&mut cx, handle, "archived-back");
    assert_eq!(view(&mut cx), View::Time, "back to what it was grouped by");

    // The rail has no view to show: the open sessions as ever.
    let narrow = {
        let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
        let narrow = rig_at_width(&mut cx, &lulu, &coco);
        cx.update_window(narrow.handle.into(), |_, window, cx| {
            narrow.shell.update(cx, |shell, cx| {
                shell.run(lulu_app::keymap::Act::View(View::Time), window, cx);
            });
        })
        .unwrap();
        render(&mut cx, narrow.handle);
        narrow
    };
    assert!(has(&mut cx, narrow.handle, "rail-hide"));
    assert!(!has(&mut cx, narrow.handle, ("age", 0_usize)));
    assert!(!has(&mut cx, narrow.handle, "search-new"));
}

/// A window under 1180 px over two sessions.
fn rig_at_width(cx: &mut HeadlessAppContext, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 1100., 0, true, None, |window, cx| {
        vec![
            session(window, cx, lulu, Some("s-run"), None),
            session(window, cx, coco, Some("s-bridge"), None),
        ]
    })
}

/// `+` on the search row starts a session in the workspace of the one in
/// front, whichever workspace that is; it is a stop of the keyboard before the
/// view button.
pub(crate) fn plus_on_the_search_row_starts_a_session_in_the_workspace_in_front(
    mut cx: HeadlessAppContext,
) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    // An empty session in each workspace: with one there already, a new
    // session is that one, so which workspace was meant shows in which comes
    // to the front.
    let rig = rig(&mut cx, 1440., 2, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-run"), None),
        ]
    });
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::View::Time),
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, handle);
    // The coco session is in front: its workspace is the one named.
    assert_eq!(rig.front(&mut cx), 2);
    assert_eq!(
        label_of(&mut cx, handle, "search-new"),
        "New session in coco-mcp-inspector"
    );
    click(&mut cx, handle, "search-new");
    assert_eq!(rig.front(&mut cx), 1, "coco's empty session");
    // In front now: the other workspace's session, so `+` names it.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(3, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        label_of(&mut cx, handle, "search-new"),
        "New session in lulu-coding-agent"
    );
    click(&mut cx, handle, "search-new");
    assert_eq!(rig.front(&mut cx), 0, "lulu's empty session");

    // The keyboard: `⇥` from the search field reaches the `+`, then the view
    // button, then the rows.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    assert!(cx
        .update_window(handle.into(), |_, window, cx| {
            rig.shell.read(cx).row_is_focused("search-new", window)
        })
        .unwrap());
    press(&mut cx, handle, "down");
    assert!(cx
        .update_window(handle.into(), |_, window, cx| {
            rig.shell.read(cx).row_is_focused("view-menu", window)
        })
        .unwrap());

    // With no session in front the label names what `⌘N` will use: the first
    // workspace, not nothing.
    let none = self::rig(&mut cx, 1440., 0, true, None, |_, _| Vec::new());
    cx.update_window(none.handle.into(), |_, window, cx| {
        none.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::View::Time),
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, none.handle);
    assert!(cx.update(|cx| none.shell.read(cx).front().is_none()));
    assert_eq!(
        label_of(&mut cx, none.handle, "search-new"),
        "New session in lulu-coding-agent"
    );
}

/// `ctrl-tab` and `ctrl-shift-tab` cycle the open sessions in the order they
/// were last in front, across workspaces, with a chooser while `ctrl` is held.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn ctrl_tab_cycles_the_recent_sessions_across_workspaces(mut cx: HeadlessAppContext) {
    use gpui_kit::{Capslock, Modifiers, ModifiersChangedEvent, PlatformInput};
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-1"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    });
    let handle = rig.handle;
    let recent = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).recent_slots());
    let release = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                    modifiers: Modifiers::none(),
                    capslock: Capslock { on: false },
                }),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    // Adopted in order, each brought to the front, then the first again: the
    // list is the order they were last in front.
    assert_eq!(recent(&mut cx), [0, 3, 2, 1]);
    assert!(!has(&mut cx, handle, "recent-overlay"));

    // `ctrl-tab`: the session before this one, across workspaces (the fourth
    // is coco's, the first lulu's); the chooser lists every session in that
    // order with the one reached marked.
    press(&mut cx, handle, "ctrl-tab");
    assert_eq!(rig.front(&mut cx), 3);
    assert!(cx.update(|cx| rig.shell.read(cx).is_cycling()));
    assert!(has(&mut cx, handle, "recent-overlay"));
    let rows: Vec<(String, String)> = (0..4_usize)
        .map(|at| {
            (
                label_of(&mut cx, handle, ("recent-row", at)),
                value_of(&mut cx, handle, ("recent-row", at)),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "Shell card says esc skip".into(),
                "lulu-coding-agent".into()
            ),
            (
                "Headless screenshot flows".into(),
                "coco-mcp-inspector".into()
            ),
            (
                "Chips take syn_* colours".into(),
                "lulu-coding-agent".into()
            ),
            ("Refactor the bridge".into(), "coco-mcp-inspector".into()),
        ],
        "one row per session, in the order they were last in front"
    );
    // Each row is a sidebar row's shape: the workspace's name in its label,
    // and its value says the state before the workspace once there is one.
    for (at, name) in [
        "lulu-coding-agent",
        "coco-mcp-inspector",
        "lulu-coding-agent",
        "coco-mcp-inspector",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(label_of(&mut cx, handle, ("recent-workspace", at)), name);
    }
    rig.begin(&mut cx, 1, "refactor the bridge");
    assert_eq!(
        value_of(&mut cx, handle, ("recent-row", 3_usize)),
        "running · coco-mcp-inspector"
    );
    rig.play(
        &mut cx,
        1,
        vec![
            super::boards::text("Done."),
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
    let marked = |cx: &mut HeadlessAppContext| -> Vec<usize> {
        (0..4_usize)
            .filter(|at| {
                cx.update_window(handle.into(), |_, window, _| {
                    window
                        .try_find(("recent-row", *at))
                        .and_then(|found| found.selected())
                })
                .unwrap()
                    == Some(true)
            })
            .collect()
    };
    assert_eq!(marked(&mut cx), [1]);
    // Another press with `ctrl` held goes one further back, and the list is
    // not rewritten on the way.
    press(&mut cx, handle, "ctrl-tab");
    assert_eq!(rig.front(&mut cx), 2);
    assert_eq!(marked(&mut cx), [2]);
    press(&mut cx, handle, "ctrl-shift-tab");
    assert_eq!(rig.front(&mut cx), 3, "shift reverses it");
    assert_eq!(marked(&mut cx), [1]);
    assert_eq!(recent(&mut cx), [0, 3, 2, 1], "nothing reordered mid-cycle");
    // `ctrl` let go: the chooser is gone and the session reached is the one
    // last in front.
    release(&mut cx);
    assert!(!has(&mut cx, handle, "recent-overlay"));
    assert!(!cx.update(|cx| rig.shell.read(cx).is_cycling()));
    assert_eq!(rig.front(&mut cx), 3);
    assert_eq!(recent(&mut cx), [3, 0, 2, 1]);

    // Back and forth: `ctrl-tab` reaches the one just left, and again.
    press(&mut cx, handle, "ctrl-tab");
    release(&mut cx);
    assert_eq!(rig.front(&mut cx), 0);
    assert_eq!(recent(&mut cx), [0, 3, 2, 1]);
    press(&mut cx, handle, "ctrl-tab");
    release(&mut cx);
    assert_eq!(rig.front(&mut cx), 3);

    // `ctrl-shift-tab` first goes to the session least recently in front.
    press(&mut cx, handle, "ctrl-shift-tab");
    assert_eq!(rig.front(&mut cx), 1);
    assert_eq!(marked(&mut cx), [3]);
    release(&mut cx);
    assert_eq!(recent(&mut cx), [1, 3, 0, 2]);

    // Clicking a row of the sidebar is a session coming to the front too.
    click(&mut cx, handle, ("session", 0_usize));
    assert_eq!(recent(&mut cx)[0], rig.front(&mut cx));

    // With one session open there is nowhere to go.
    let alone = rig_at_one(&mut cx);
    press(&mut cx, alone.handle, "ctrl-tab");
    assert!(!has(&mut cx, alone.handle, "recent-overlay"));
    assert_eq!(alone.front(&mut cx), 0);

    // The window leaving the front while `ctrl` is held: the release is never
    // heard, so the cycle ends as if it had been, and the session reached is
    // the one last in front (and the next click moves the list as ever).
    press(&mut cx, handle, "ctrl-tab");
    assert!(cx.update(|cx| rig.shell.read(cx).is_cycling()));
    let reached = rig.front(&mut cx);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    render(&mut cx, handle);
    assert!(!cx.update(|cx| rig.shell.read(cx).is_cycling()));
    assert!(!has(&mut cx, handle, "recent-overlay"));
    assert_eq!(recent(&mut cx)[0], reached);
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| shell.set_active(true, cx));
    });
    render(&mut cx, handle);

    // Moving a workspace in the sidebar disturbs nothing: the list is by
    // session, not by place.
    let before = recent(&mut cx);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.move_workspace(0, 1, cx));
    });
    render(&mut cx, handle);
    assert_eq!(recent(&mut cx), before, "a workspace moved");
    let front_id = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .front()
                .and_then(|front| front.read(cx).current.clone())
        })
    };

    // A session closed mid-cycle leaves the chooser and the cycle where they
    // were: the mark stays on the session it was on, and the next press goes
    // on from there. Two presses reach the third of the list; the second goes.
    press(&mut cx, handle, "ctrl-tab");
    press(&mut cx, handle, "ctrl-tab");
    let (standing, order) = (front_id(&mut cx), recent(&mut cx));
    assert_eq!(marked(&mut cx), [2]);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.close_session(order[1], window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(cx.update(|cx| rig.shell.read(cx).is_cycling()));
    assert_eq!(front_id(&mut cx), standing, "the same session in front");
    assert_eq!(recent(&mut cx).len(), 3, "out of the list");
    assert!(
        !has(&mut cx, handle, ("recent-row", 3_usize)),
        "and the chooser"
    );
    assert_eq!(marked(&mut cx).len(), 1);
    assert_eq!(marked(&mut cx), [1], "the mark follows the session");
    // The next press goes on from there, not to a session that is gone.
    press(&mut cx, handle, "ctrl-tab");
    assert_ne!(front_id(&mut cx), standing);
    assert!(front_id(&mut cx).is_some());
    release(&mut cx);
    assert!(!has(&mut cx, handle, "recent-overlay"));
    assert_eq!(recent(&mut cx)[0], rig.front(&mut cx));
}

fn rig_at_one(cx: &mut HeadlessAppContext) -> Rig {
    let lulu = super::boards::repo();
    rig(cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-run"), None)]
    })
}

/// Three sessions (lulu, coco, lulu), the first in front: the history is
/// `[A, B, C, A]` with the cursor on the last.
fn rig_of_three(cx: &mut HeadlessAppContext, width: f32) -> Rig {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    rig(cx, width, 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-1"), None),
        ]
    })
}

/// Four sessions (lulu, coco, lulu, coco), the first in front: the history is
/// `[A, B, C, D, A]` with the cursor on the last.
fn rig_of_four(cx: &mut HeadlessAppContext) -> Rig {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-1"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    })
}

/// Back and Forward (`app.md` §7): `⌘[` and `⌘]`, the title row's buttons and
/// the mouse's buttons walk the sessions that were in front; a session opened
/// after Back drops what was ahead; a `ctrl-tab` cycle records only where it
/// ends; closing a session takes it out of the walk; the composer and a sheet
/// do not keep the keys from it or take them.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn back_and_forward_walk_the_sessions_that_were_in_front(mut cx: HeadlessAppContext) {
    use gpui_kit::{
        Capslock, InputEvent as _, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent,
        MouseMoveEvent, NavigationDirection, PlatformInput,
    };
    use lulu_app::history::Way;
    let rig = rig_of_three(&mut cx, 1440.);
    let handle = rig.handle;
    let can =
        |cx: &mut HeadlessAppContext, way: Way| cx.update(|cx| rig.shell.read(cx).can_go(way));

    // Two buttons after the sidebar's toggle, in the sidebar's title row,
    // with the window controls' room before them.
    assert!(can(&mut cx, Way::Back) && !can(&mut cx, Way::Forward));
    assert_eq!(label_of(&mut cx, handle, "history-back"), "Back");
    assert_eq!(label_of(&mut cx, handle, "history-forward"), "Forward");
    let toggle = bounds_of(&mut cx, handle, "sidebar-toggle");
    let back = bounds_of(&mut cx, handle, "history-back");
    let forward = bounds_of(&mut cx, handle, "history-forward");
    let sidebar = bounds_of(&mut cx, handle, "sidebar");
    assert!(toggle.left().as_f32() >= 80., "after the window controls");
    assert!(back.left() >= toggle.right() && forward.left() >= back.right());
    assert!(forward.right() <= sidebar.right());
    for button in [toggle, back, forward] {
        assert!(button.bottom().as_f32() <= 34., "in the title row");
    }

    // `⌘[` three times goes back along the sessions that were in front; the
    // fourth has nowhere to go.
    for want in [2, 1, 0] {
        press(&mut cx, handle, "cmd-[");
        assert_eq!(rig.front(&mut cx), want);
    }
    press(&mut cx, handle, "cmd-[");
    assert_eq!(rig.front(&mut cx), 0);
    assert!(!can(&mut cx, Way::Back) && can(&mut cx, Way::Forward));

    // `⌘]` goes forward again; another session opened from here drops what
    // was ahead, and `⌘[` returns to where it was opened from.
    press(&mut cx, handle, "cmd-]");
    assert_eq!(rig.front(&mut cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(2, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(!can(&mut cx, Way::Forward), "what was ahead was dropped");
    press(&mut cx, handle, "cmd-[");
    assert_eq!(rig.front(&mut cx), 1);

    // The buttons do what the keys do; one with nowhere to go does nothing.
    click(&mut cx, handle, "history-back");
    assert_eq!(rig.front(&mut cx), 0);
    click(&mut cx, handle, "history-back");
    assert_eq!(rig.front(&mut cx), 0, "nowhere to go");
    click(&mut cx, handle, "history-forward");
    click(&mut cx, handle, "history-forward");
    assert_eq!(rig.front(&mut cx), 2);
    click(&mut cx, handle, "history-forward");
    assert_eq!(rig.front(&mut cx), 2, "nowhere to go");
    // Dim or not, a button keeps its words.
    assert_eq!(label_of(&mut cx, handle, "history-forward"), "Forward");

    // The mouse's back and forward buttons.
    let navigate = |cx: &mut HeadlessAppContext, direction: NavigationDirection| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let position = gpui_kit::point(px(700.), px(400.));
            for event in [
                MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                MouseDownEvent {
                    button: MouseButton::Navigate(direction),
                    position,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
            ] {
                window.dispatch_event(event, cx);
                window.render_frame(cx);
            }
        })
        .unwrap();
        render(cx, handle);
    };
    navigate(&mut cx, NavigationDirection::Back);
    assert_eq!(rig.front(&mut cx), 1);
    navigate(&mut cx, NavigationDirection::Forward);
    assert_eq!(rig.front(&mut cx), 2);

    // The composer keeps `⌘[` and `⌘]` for the window: they are the editor's
    // block outdent and indent otherwise, and the message is left as typed.
    press(&mut cx, handle, "cmd-[");
    assert_eq!(rig.front(&mut cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[1].update(cx, |ws, cx| {
            ws.set_composer_text("hello", window, cx);
            ws.composer_takes_keyboard(window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    press(&mut cx, handle, "cmd-]");
    assert_eq!(rig.front(&mut cx), 2, "⌘] with the composer in focus");
    press(&mut cx, handle, "cmd-[");
    assert_eq!(rig.front(&mut cx), 1, "⌘[ with the composer in focus");
    assert_eq!(
        cx.update(|cx| rig.sessions[1].read(cx).composer_text(cx)),
        "hello"
    );

    // Help over the window: the keys are not heard under the sheet.
    click(&mut cx, handle, "help-button");
    assert!(cx.update(|cx| rig.shell.read(cx).sheet_open()));
    press(&mut cx, handle, "cmd-[");
    assert_eq!(rig.front(&mut cx), 1, "nothing moves under a sheet");
    navigate(&mut cx, NavigationDirection::Back);
    assert_eq!(rig.front(&mut cx), 1, "nor does the mouse's button");
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).sheet_open()));

    // A `ctrl-tab` cycle records only where it ends: two presses and the
    // release add one entry, and one `⌘[` returns to where it began.
    let cycle = rig_of_three(&mut cx, 1440.);
    let handle = cycle.handle;
    press(&mut cx, handle, "ctrl-tab");
    press(&mut cx, handle, "ctrl-tab");
    assert_eq!(cycle.front(&mut cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers: Modifiers::none(),
                capslock: Capslock { on: false },
            }),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(!cx.update(|cx| cycle.shell.read(cx).is_cycling()));
    assert_eq!(cycle.front(&mut cx), 1);
    press(&mut cx, handle, "cmd-[");
    assert_eq!(cycle.front(&mut cx), 0, "back to where the cycle began");

    // Closing a session behind the one in front takes it out of the walk,
    // and the sessions after it keep their places by key, not by position.
    let closing = rig_of_three(&mut cx, 1440.);
    let handle = closing.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        closing
            .shell
            .update(cx, |shell, cx| shell.close_session(1, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(cx.update(|cx| closing.shell.read(cx).open_count()), 2);
    assert_eq!(closing.front(&mut cx), 0);
    press(&mut cx, handle, "cmd-[");
    assert_eq!(
        cx.update(|cx| closing.shell.read(cx).front().cloned()),
        Some(closing.sessions[2].clone()),
        "Back lands on the third session, now second"
    );
    press(&mut cx, handle, "cmd-[");
    assert_eq!(closing.front(&mut cx), 0);
    assert!(!cx.update(|cx| closing.shell.read(cx).can_go(Way::Back)));

    // Closing the session in front: its neighbour comes to the front and
    // Back does not bring it back.
    let front = rig_of_three(&mut cx, 1440.);
    let handle = front.handle;
    press(&mut cx, handle, "cmd-[");
    press(&mut cx, handle, "cmd-[");
    assert_eq!(front.front(&mut cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        front
            .shell
            .update(cx, |shell, cx| shell.close_session(1, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(front.front(&mut cx), 0);
    assert!(!cx.update(|cx| front.shell.read(cx).can_go(Way::Back)));
    press(&mut cx, handle, "cmd-]");
    assert_eq!(
        cx.update(|cx| front.shell.read(cx).front().cloned()),
        Some(front.sessions[2].clone())
    );

    // The session in front closes while the history stands on another one that
    // is not its workspace's neighbour: the one the history stands on comes to
    // the front, and what is ahead of it is not lost.
    let four = rig_of_four(&mut cx);
    let handle = four.handle;
    for want in [3, 2, 1] {
        press(&mut cx, handle, "cmd-[");
        assert_eq!(four.front(&mut cx), want);
    }
    cx.update_window(handle.into(), |_, window, cx| {
        four.shell
            .update(cx, |shell, cx| shell.close_session(1, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let in_front = |cx: &mut HeadlessAppContext, at: usize| {
        cx.update(|cx| four.shell.read(cx).front().cloned()) == Some(four.sessions[at].clone())
    };
    assert!(
        in_front(&mut cx, 0),
        "the history's session, not coco's neighbour"
    );
    assert!(!cx.update(|cx| four.shell.read(cx).can_go(Way::Back)));
    for want in [2, 3, 0] {
        press(&mut cx, handle, "cmd-]");
        assert!(in_front(&mut cx, want), "Forward survives, at {want}");
    }

    // With the sidebar hidden the buttons are in the strip, where they were,
    // beside the toggle that shows it.
    let hidden = rig_of_three(&mut cx, 1440.);
    let handle = hidden.handle;
    let shown = bounds_of(&mut cx, handle, "history-back").left().as_f32();
    press(&mut cx, handle, "cmd-b");
    assert!(!has(&mut cx, handle, "sidebar-toggle"));
    let show = bounds_of(&mut cx, handle, "show-sidebar");
    let back = bounds_of(&mut cx, handle, "history-back");
    assert!((back.left().as_f32() - shown).abs() < 0.5, "same place");
    assert!(back.left() >= show.right());
    assert!(back.bottom().as_f32() <= 34.);
    click(&mut cx, handle, "history-back");
    assert_eq!(hidden.front(&mut cx), 2);

    // Under 1180 px the sidebar is a rail with no room for them: they start
    // the strip, and nothing shows the sidebar.
    let rail = rig_of_three(&mut cx, 1100.);
    let handle = rail.handle;
    assert!(!has(&mut cx, handle, "show-sidebar"));
    let back = bounds_of(&mut cx, handle, "history-back");
    let strip = bounds_of(&mut cx, handle, "strip");
    assert!(back.left() >= strip.left(), "in the strip, not the rail");
    assert!(back.left().as_f32() >= 72.);
    click(&mut cx, handle, "history-back");
    assert_eq!(rail.front(&mut cx), 2);
}

/// The grouping is kept in `app-state.json` and read back at the next launch;
/// the Archived view is a place to look and is not kept.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn the_grouping_survives_a_relaunch(mut cx: HeadlessAppContext) {
    use lulu_app::directory::{GroupBy, View};
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    assert_eq!(cx.update(|cx| rig.shell.read(cx).view()), View::Workspaces);
    // From the view menu: By time.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(cx.update(|cx| rig.shell.read(cx).view()), View::Time);
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.group_by == GroupBy::Time
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(text.contains(r#""group_by": "time""#), "{text}");

    // The Archived view is not what is kept: the file still says time.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    cx.settle();
    assert_eq!(
        WindowState::load(&memory.state).group_by,
        GroupBy::Time,
        "a place to look is not a way of grouping"
    );

    // The next launch reads it back: the column is by time at once.
    let (lulu, coco) = (memory.worktree.clone(), memory.repository.clone());
    let mut again = None;
    let reopened = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &lulu, Some("w-3"), None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, state.clone(), window, cx);
                shell.hold_clock_still();
                shell.set_saved(
                    &lulu,
                    saved(&[
                        ("w-3", "Read the gitdir pointer", "1m ago"),
                        ("w-1", "Plan the sidebar rail", "yesterday"),
                    ]),
                    None,
                );
                shell.set_saved(&coco, saved(&[("p-2", "Headless", "4m ago")]), None);
                shell.adopt(first, lulu.clone(), window, cx);
                shell
            });
            again = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, reopened);
    let again = again.unwrap();
    assert_eq!(cx.update(|cx| again.read(cx).view()), View::Time);
    assert!(has(&mut cx, reopened, "search-new"));
    assert!(!has(&mut cx, reopened, ("group", 0_usize)));
    assert_eq!(label_of(&mut cx, reopened, ("age", 0_usize)), "Today");
    assert_eq!(label_of(&mut cx, reopened, ("age", 1_usize)), "Yesterday");
    assert_eq!(
        (
            label_of(&mut cx, reopened, ("session", 0_usize)),
            value_of(&mut cx, reopened, ("session", 0_usize)),
        ),
        ("Read the gitdir pointer".to_string(), "1m ago".to_string())
    );
    assert_eq!(
        label_of(&mut cx, reopened, ("session-workspace", 0_usize)),
        "lulu-sidebar-wt"
    );

    // Back to By workspace, in the window that keeps its state: the default is
    // not written, so the next launch reads none.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(cx.update(|cx| rig.shell.read(cx).view()), View::Workspaces);
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.group_by == GroupBy::Workspace
    });
    assert_eq!(state.group_by, GroupBy::Workspace);
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(!text.contains("group_by"), "{text}");
}

/// The space between two collapsed workspaces is the same whether the list
/// fits or one open workspace makes it taller than the window: the headers and
/// the gap after each section keep their height (`flex_none`) instead of
/// shrinking to fit the scrolling column.
pub(crate) fn collapsed_workspaces_keep_their_spacing_in_a_crowded_list(
    mut cx: HeadlessAppContext,
) {
    let (lulu, coco, milo) = (
        super::boards::repo(),
        folder("coco-mcp-inspector"),
        folder("milo-guards"),
    );
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &coco, Some("c-1"), None),
            session(window, cx, &milo, Some("m-1"), None),
        ]
    });
    let handle = rig.handle;
    let list: Vec<(String, String, String)> = (1..=40)
        .map(|n| (format!("l-{n}"), format!("Work {n}"), format!("{n}h ago")))
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_saved(&lulu, saved(&borrowed), Some("main".to_string()));
            for at in 0..3 {
                shell.set_collapsed(at, true, cx);
            }
        });
    });
    render(&mut cx, handle);
    let top = |cx: &mut HeadlessAppContext, at: usize| {
        bounds_of(cx, handle, ("group", at)).origin.y.as_f32()
    };
    let spacing = |cx: &mut HeadlessAppContext| top(cx, 2) - top(cx, 1);
    let collapsed = spacing(&mut cx);

    // The first workspace open with all its rows: more than the window holds.
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_collapsed(0, false, cx);
            shell.toggle_fold(0, cx);
        });
    });
    render(&mut cx, handle);
    let sessions = bounds_of(&mut cx, handle, "sessions");
    let header = bounds_of(&mut cx, handle, ("group", 1_usize));
    assert!(
        header.top() > sessions.bottom(),
        "the list overflows the window: the second header starts at {}, the list ends at {}",
        header.top(),
        sessions.bottom()
    );
    let crowded = spacing(&mut cx);
    assert!(
        (crowded - collapsed).abs() < 0.5,
        "two collapsed workspaces are {crowded} apart in a crowded list, {collapsed} when it fits"
    );
}

/// Whether a workspace's folder says it is collapsed (closed) or open.
fn folder_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, at: usize) -> String {
    assert_eq!(label_of(cx, handle, ("group-folder", at)), "Folder");
    value_of(cx, handle, ("group-folder", at))
}

/// A workspace collapses to its header: a click on it, `⏎`, space, `←` and `→`
/// with the keyboard on it; its rows and its fold row are not drawn, Needs
/// you still lists what waits in it, `⌘1…9` and `⌘A` count what is drawn, a
/// selection loses the rows it hides, a session that comes to the front opens
/// it, and the By time view has no headers (coming back from it opens the
/// workspace of the session in front).
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn a_workspace_collapses_to_its_header(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &lulu, Some("l-2"), None),
            session(window, cx, &coco, Some("c-1"), None),
        ]
    });
    let handle = rig.handle;
    let list: Vec<(String, String, String)> = (1..=8)
        .map(|n| (format!("l-{n}"), format!("Work {n}"), format!("{n}h ago")))
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, saved(&borrowed), Some("main".to_string()));
            shell.set_saved(
                &coco,
                saved(&[
                    ("c-1", "Refactor the bridge", "2h ago"),
                    ("c-2", "Old idea", "5h ago"),
                ]),
                None,
            );
        });
    });
    render(&mut cx, handle);
    let collapsed = |cx: &mut HeadlessAppContext, at: usize| {
        cx.update(|cx| rig.shell.read(cx).groups()[at].collapsed)
    };

    // Both are open: a folder open, six rows and the fold row of the first.
    assert_eq!(folder_of(&mut cx, handle, 0), "open");
    assert_eq!(folder_of(&mut cx, handle, 1), "open");
    assert_eq!(titles_from(&mut cx, &rig, 0).len(), 6 + 2);
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "2 more");

    // A click on the header folds it: the closed folder, no row, no fold row;
    // the header stays, and so does the gap after it.
    click(&mut cx, handle, ("group", 0_usize));
    assert_eq!(folder_of(&mut cx, handle, 0), "collapsed");
    assert!(collapsed(&mut cx, 0));
    assert!(!has(&mut cx, handle, ("fold", 0_usize)));
    assert!(has(&mut cx, handle, ("session-end", 0_usize)));
    assert_eq!(
        titles_from(&mut cx, &rig, 0),
        ["Refactor the bridge", "Old idea"],
        "the second workspace's rows are the ones drawn, from number 0"
    );
    // `⌘1…9` counts what is drawn.
    press(&mut cx, handle, "cmd-1");
    assert_eq!(
        rig.front(&mut cx),
        2,
        "the first drawn row is the second workspace's"
    );
    // So does `⌘A`: only the rows drawn, none of the collapsed workspace's.
    tab_to_row(&mut cx, handle, 1);
    press(&mut cx, handle, "cmd-a");
    assert_eq!(selected_now(&mut cx, &rig), ["c-1", "c-2"]);
    assert!(
        selected_now(&mut cx, &rig)
            .iter()
            .all(|id| !id.starts_with("l-")),
        "nothing of what is not drawn"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    // A row selected and then collapsed away leaves the selection.
    cmd_click(&mut cx, handle, ("session", 0_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["c-1"]);
    click(&mut cx, handle, ("group", 1_usize));
    assert!(collapsed(&mut cx, 1));
    assert_eq!(
        selected_now(&mut cx, &rig),
        Vec::<String>::new(),
        "its workspace collapsed: the row is not drawn"
    );
    click(&mut cx, handle, ("group", 1_usize));
    assert!(!collapsed(&mut cx, 1));
    // `⌘`-click and `⇧`-click are the selection's gestures: not the header's.
    cmd_click(&mut cx, handle, ("group", 0_usize));
    assert!(collapsed(&mut cx, 0));
    shift_click(&mut cx, handle, ("group", 0_usize));
    assert!(collapsed(&mut cx, 0));
    assert!(!collapsed(&mut cx, 1));
    // The `+` and the `…` are buttons of their own: neither folds or opens.
    click(&mut cx, handle, ("new-session", 0_usize));
    assert!(collapsed(&mut cx, 0));
    click(&mut cx, handle, ("group", 0_usize));
    assert!(!collapsed(&mut cx, 0));
    assert_eq!(titles_from(&mut cx, &rig, 0).len(), 6 + 2);
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "2 more");
    click(&mut cx, handle, ("new-session", 0_usize));
    assert!(!collapsed(&mut cx, 0));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("group", 0_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    click(&mut cx, handle, ("group-more", 0_usize));
    assert!(cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    assert!(!collapsed(&mut cx, 0), "the menu's button does not fold");
    press(&mut cx, handle, "escape");

    // The keyboard: `⇥` and `↓` reach the first header. `⏎` and space fold
    // and open, `←` folds, `→` opens, each only when it changes something.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "down");
    assert!(
        has(&mut cx, handle, ("group-more", 0_usize)),
        "on the header"
    );
    for (key, then) in [
        ("enter", true),
        ("enter", false),
        ("space", true),
        ("left", true),
        ("right", false),
        ("right", false),
        ("left", true),
    ] {
        press(&mut cx, handle, key);
        assert_eq!(collapsed(&mut cx, 0), then, "after {key}");
        assert_eq!(
            folder_of(&mut cx, handle, 0),
            if then { "collapsed" } else { "open" }
        );
    }
    // Folded, the header is a stop of its own: `↓` goes to the next header,
    // not to a row that is not drawn.
    press(&mut cx, handle, "down");
    assert!(
        has(&mut cx, handle, ("group-more", 1_usize)),
        "the next header"
    );
    assert!(!has(&mut cx, handle, ("group-more", 0_usize)));
    press(&mut cx, handle, "up");
    assert!(has(&mut cx, handle, ("group-more", 0_usize)));
    press(&mut cx, handle, "right");
    assert!(!collapsed(&mut cx, 0));
    press(&mut cx, handle, "escape");

    // Needs you mirrors what waits in a folded workspace, and nothing leaves
    // it: the row is in Needs you and not in the workspace.
    click(&mut cx, handle, ("group", 1_usize));
    assert!(collapsed(&mut cx, 1));
    // The turn ends while the person is in the first session.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    finish_turn(&rig, &mut cx, 2, "refactor the bridge");
    assert_eq!(
        rig.needs_row(&mut cx, 0),
        ("Refactor the bridge".to_string(), "done".to_string())
    );
    assert_eq!(rig.needs_workspace(&mut cx, 0), "coco-mcp-inspector");
    assert_eq!(
        titles_from(&mut cx, &rig, 0).len(),
        6,
        "the first one's, six"
    );
    // A click on it brings the session to the front with its row in sight:
    // the workspace opens.
    click(&mut cx, handle, ("needs-session", 0_usize));
    assert_eq!(rig.front(&mut cx), 2);
    assert!(!collapsed(&mut cx, 1));
    assert_eq!(folder_of(&mut cx, handle, 1), "open");
    assert!(titles_from(&mut cx, &rig, 0).contains(&"Refactor the bridge".to_string()));

    // A session that comes to the front opens its workspace, whatever brings
    // it there (`switch_to`: a row, `⌘N`, `⌃⇥`, a search hit), a session in
    // the list or not.
    click(&mut cx, handle, ("group", 0_usize));
    assert!(collapsed(&mut cx, 0));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(1, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(rig.front(&mut cx), 1);
    assert!(!collapsed(&mut cx, 0));
    assert_eq!(folder_of(&mut cx, handle, 0), "open");
    // Renaming a session (`F2`, the menu) shows its row too.
    click(&mut cx, handle, ("group", 0_usize));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.rename_session("l-3", window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(!collapsed(&mut cx, 0));
    assert!(
        has(&mut cx, handle, ("session-rename", 2_usize)),
        "in sight"
    );
    press(&mut cx, handle, "escape");

    // By time has no headers and no folding: a collapsed workspace's rows
    // are all in their day groups.
    click(&mut cx, handle, ("group", 0_usize));
    click(&mut cx, handle, ("group", 1_usize));
    assert!(collapsed(&mut cx, 0));
    assert!(collapsed(&mut cx, 1));
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert!(!has(&mut cx, handle, ("group-folder", 0_usize)));
    assert!(!has(&mut cx, handle, ("group", 0_usize)));
    assert!(has(&mut cx, handle, ("session", 0_usize)));
    assert!(collapsed(&mut cx, 0), "the view does not open it");
    // Back to By workspace, the workspace of the session in front is open, so
    // its row is in sight; the other is as it was left.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(rig.front(&mut cx), 1);
    assert_eq!(folder_of(&mut cx, handle, 0), "open");
    assert_eq!(folder_of(&mut cx, handle, 1), "collapsed", "as it was left");
}

/// What is collapsed is kept in `app-state.json` and read back at the next
/// launch; opening it again removes the key, and the first session of a
/// launch does not open the workspace it is in.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn the_collapse_survives_a_relaunch(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    let (lulu, coco) = (memory.worktree.clone(), memory.repository.clone());
    assert!(cx.update(|cx| rig
        .shell
        .read(cx)
        .groups()
        .iter()
        .all(|group| !group.collapsed)));
    click(&mut cx, handle, ("group", 1_usize));
    assert_eq!(folder_of(&mut cx, handle, 1), "collapsed");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let place = cx.update(|cx| rig.shell.read(cx).groups()[1].path.clone());
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.collapsed == [place.clone()]
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(text.contains(r#""collapsed""#), "{text}");

    // The next launch reads it: the second workspace starts folded, with the
    // first session in the first.
    let launch = |cx: &mut HeadlessAppContext, in_folder: &Path| {
        let (state, lulu, coco, in_folder) = (
            state.clone(),
            lulu.clone(),
            coco.clone(),
            in_folder.to_path_buf(),
        );
        let mut made = None;
        let window = cx
            .open_window(size(px(1440.), px(900.)), |window, cx| {
                let first = session(window, cx, &in_folder, Some("w-3"), None);
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(None, state, window, cx);
                    shell.hold_clock_still();
                    shell.set_saved(
                        &lulu,
                        saved(&[("w-3", "Read the gitdir pointer", "1m ago")]),
                        None,
                    );
                    shell.set_saved(&coco, saved(&[("p-2", "Headless", "4m ago")]), None);
                    shell.adopt(first, in_folder.clone(), window, cx);
                    shell
                });
                made = Some(shell.clone());
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .unwrap();
        render(cx, window);
        (window, made.unwrap())
    };
    let (window, again) = launch(&mut cx, &lulu);
    let flags: Vec<bool> = cx.update(|cx| {
        again
            .read(cx)
            .groups()
            .iter()
            .map(|g| g.collapsed)
            .collect()
    });
    assert_eq!(flags, [false, true]);
    assert_eq!(folder_of(&mut cx, window, 0), "open");
    assert_eq!(folder_of(&mut cx, window, 1), "collapsed");
    assert!(has(&mut cx, window, ("session", 0_usize)));
    assert!(
        !has(&mut cx, window, ("session", 1_usize)),
        "folded: no row"
    );

    // A launch whose first session is in the folded workspace leaves it
    // folded: the person left it so. A session that comes later opens it.
    let (window, again) = launch(&mut cx, &coco);
    assert_eq!(folder_of(&mut cx, window, 1), "collapsed");
    cx.update_window(window.into(), |_, win, cx| {
        let later = session(win, cx, &coco, Some("p-9"), None);
        again.update(cx, |shell, cx| {
            shell.adopt(later, coco.clone(), win, cx);
        });
    })
    .unwrap();
    render(&mut cx, window);
    assert_eq!(folder_of(&mut cx, window, 1), "open");

    // Opened again in the window that keeps its state, the key goes: nothing
    // is written for what is not collapsed.
    click(&mut cx, handle, ("group", 1_usize));
    assert_eq!(folder_of(&mut cx, handle, 1), "open");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.collapsed.is_empty()
    });
    assert!(state.collapsed.is_empty());
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(!text.contains("collapsed"), "{text}");
}

// -- selecting sessions (`app.md` §7, §13) -----------------------------------

/// The saved sessions of [`memory`] by the title their row says.
const SELECTABLE: [(&str, &str); 5] = [
    ("Plan the sidebar rail", "w-1"),
    ("Count unread turns", "w-2"),
    ("Read the gitdir pointer", "w-3"),
    ("Refactor the bridge", "p-1"),
    ("Headless screenshot flows", "p-2"),
];

/// The id of the session whose row says `title`.
fn id_called(title: &str) -> Option<&'static str> {
    SELECTABLE
        .iter()
        .find(|(called, _)| *called == title)
        .map(|(_, id)| *id)
}

/// The numbers of the rows that say `wanted`, among the first `count` rows
/// drawn now.
fn rows_called(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    count: usize,
    wanted: &[&str],
) -> Vec<usize> {
    let drawn = titles(cx, rig, count);
    wanted
        .iter()
        .map(|title| {
            let at = drawn.iter().position(|row| row == title);
            assert!(at.is_some(), "no row says {title}: {drawn:?}");
            at.unwrap_or_default()
        })
        .collect()
}

/// `⌘`-click the rows that say `wanted`, one after the other.
fn select_rows(cx: &mut HeadlessAppContext, rig: &Rig, count: usize, wanted: &[&str]) {
    for at in rows_called(cx, rig, count, wanted) {
        cmd_click(cx, rig.handle, ("session", at));
    }
}

/// The ids selected now, in the order they were selected.
fn selected_now(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<String> {
    cx.update(|cx| rig.shell.read(cx).selected_ids().to_vec())
}

/// The ids of the saved sessions the first `count` rows say, in the order
/// drawn: what `⌘A` selects.
fn drawn_ids(cx: &mut HeadlessAppContext, rig: &Rig, count: usize) -> Vec<String> {
    titles(cx, rig, count)
        .iter()
        .filter_map(|title| id_called(title).map(str::to_string))
        .collect()
}

/// Selecting rows on real memory: `⌘`-click adds and takes off, `⇧`-click
/// selects from the row last clicked over the rows as drawn, a plain click and
/// `esc` clear, `⌘A` selects every row and `⇧↓` extends from the row the
/// keyboard is on; a session not saved yet cannot be selected; and the menu on
/// a selected row is the selection's, on a row that is not it is the row's own.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn selecting_rows_with_the_pointer_and_the_keyboard(mut cx: HeadlessAppContext) {
    let memory = memory();
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    // The two open sessions, and a third that has said nothing: not saved.
    let rig = rig_with_env(&mut cx, &memory, |window, cx| {
        vec![
            session(window, cx, &worktree, Some("w-3"), None),
            session(window, cx, &repository, Some("p-2"), None),
            session(window, cx, &worktree, None, None),
        ]
    });
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.groups()[0].saved.len() == 3 && shell.groups()[1].saved.len() >= 2
        })
    });
    let rows = 6;
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    let unsaved = titles(&mut cx, &rig, rows)
        .iter()
        .position(|title| id_called(title).is_none())
        .expect("the session that has said nothing has a row");

    // `⌘`-click selects two rows, in the order they were clicked, and the
    // menu on either is the selection's: neither is open, so no Close.
    select_rows(
        &mut cx,
        &rig,
        rows,
        &["Plan the sidebar rail", "Count unread turns"],
    );
    assert_eq!(selected_now(&mut cx, &rig), ["w-1", "w-2"]);
    let rail = rows_called(&mut cx, &rig, rows, &["Plan the sidebar rail"])[0];
    right_click(&mut cx, handle, ("session", rail));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["Archive 2 sessions", "Delete 2 sessions…"]
    );
    press(&mut cx, handle, "escape");
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["w-1", "w-2"],
        "esc closed the menu only"
    );

    // A right click on a row that is not selected opens its own menu and
    // leaves the selection alone.
    let bridge = rows_called(&mut cx, &rig, rows, &["Refactor the bridge"])[0];
    right_click(&mut cx, handle, ("session", bridge));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words())
            .first()
            .map(String::as_str),
        Some("Rename")
    );
    assert_eq!(selected_now(&mut cx, &rig), ["w-1", "w-2"]);
    press(&mut cx, handle, "escape");

    // `⌘`-click on a selected row takes it off; one row alone has its own
    // menu; a session not saved yet cannot be selected.
    select_rows(&mut cx, &rig, rows, &["Count unread turns"]);
    assert_eq!(selected_now(&mut cx, &rig), ["w-1"]);
    cmd_click(&mut cx, handle, ("session", unsaved));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["w-1"],
        "nothing was saved to select"
    );
    right_click(&mut cx, handle, ("session", rail));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words())
            .first()
            .map(String::as_str),
        Some("Rename"),
        "one row is no selection"
    );
    press(&mut cx, handle, "escape");

    // A plain click opens the session as it does and clears the selection;
    // it is where `⇧`-click selects from: every saved row down to the one
    // clicked, as drawn, the session not saved skipped.
    let flows = rows_called(&mut cx, &rig, rows, &["Headless screenshot flows"])[0];
    click(&mut cx, handle, ("session", flows));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    let gitdir = rows_called(&mut cx, &rig, rows, &["Read the gitdir pointer"])[0];
    shift_click(&mut cx, handle, ("session", gitdir));
    let drawn = titles(&mut cx, &rig, rows);
    let (low, high) = (flows.min(gitdir), flows.max(gitdir));
    let range: Vec<String> = drawn[low..=high]
        .iter()
        .filter_map(|title| id_called(title))
        .map(str::to_string)
        .collect();
    assert!(range.len() >= 2, "{drawn:?}");
    assert_eq!(
        selected_now(&mut cx, &rig),
        range,
        "the rows from one to the other, as drawn: {drawn:?}"
    );
    click(&mut cx, handle, ("session", flows));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // The keyboard: `⌘A` on a row selects every saved row, `esc` clears them
    // and the next one goes back to the composer.
    let first = titles(&mut cx, &rig, rows)
        .iter()
        .position(|title| id_called(title).is_some())
        .unwrap();
    tab_to_row(&mut cx, handle, first);
    press(&mut cx, handle, "cmd-a");
    assert_eq!(selected_now(&mut cx, &rig), drawn_ids(&mut cx, &rig, rows));
    assert_eq!(
        selected_now(&mut cx, &rig).len(),
        5,
        "the unsaved one is not"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // `⇧↓` puts the row the keyboard is on in the selection first, then moves
    // and takes the next row too.
    press(&mut cx, handle, "shift-down");
    let order = drawn_ids(&mut cx, &rig, rows);
    assert_eq!(selected_now(&mut cx, &rig), order[..2]);
    press(&mut cx, handle, "shift-down");
    assert_eq!(selected_now(&mut cx, &rig), order[..3]);
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // The selection goes with the view and with a search.
    select_rows(
        &mut cx,
        &rig,
        rows,
        &["Plan the sidebar rail", "Count unread turns"],
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.show_view(lulu_app::directory::View::Time, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        selected_now(&mut cx, &rig),
        Vec::<String>::new(),
        "another view"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.show_view(lulu_app::directory::View::Workspaces, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    select_rows(
        &mut cx,
        &rig,
        rows,
        &["Plan the sidebar rail", "Count unread turns"],
    );
    assert_eq!(selected_now(&mut cx, &rig).len(), 2);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_query("rail".to_string(), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        selected_now(&mut cx, &rig),
        Vec::<String>::new(),
        "a search"
    );
}

/// Needs you's mirror and the row in its workspace are one session: selected
/// by id, so either takes it in and out, and the menu on a mirror is the
/// selection's.
pub(crate) fn a_mirrored_row_is_selected_with_its_session(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1440.);
    let handle = rig.handle;
    render(&mut cx, handle);
    // Needs you's first two rows: both sessions are open.
    cmd_click(&mut cx, handle, ("needs-session", 0_usize));
    let first = selected_now(&mut cx, &rig);
    assert_eq!(first.len(), 1);
    // The same session's row in its workspace takes it off again.
    let title = rig.needs_row(&mut cx, 0).0;
    let drawn: Vec<String> = titles(&mut cx, &rig, 8);
    let own = drawn.iter().position(|row| *row == title).unwrap();
    cmd_click(&mut cx, handle, ("session", own));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    cmd_click(&mut cx, handle, ("session", own));
    assert_eq!(selected_now(&mut cx, &rig), first, "by id, from either row");
    cmd_click(&mut cx, handle, ("needs-session", 1_usize));
    assert_eq!(selected_now(&mut cx, &rig).len(), 2);
    right_click(&mut cx, handle, ("needs-session", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        [
            "Archive 2 sessions",
            "Close 2 sessions",
            "Delete 2 sessions…"
        ],
        "both are open: Close is offered, by the number of open ones"
    );
}

/// A session that waits is two rows, in Needs you and in its workspace, and a
/// range counts each as a place of its own: a `⇧`-click and `⇧↓` from the row
/// in the workspace run over the workspace's rows, not over Needs you's, and
/// the keyboard lands on the workspace's row. A range replaces the one before
/// it, the rows toggled with `⌘` stay, `⇧↑` after `⇧↓` shrinks it, and on a
/// session not saved yet the keyboard moves on without selecting it.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn ranges_run_over_the_rows_as_drawn_and_replace_each_other(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1440.);
    let handle = rig.handle;
    render(&mut cx, handle);
    // The workspaces' rows, as the rail's board lists them: the empty session
    // that is not saved, then `s-run`, `s-1`, `s-2`, and the coco workspace's
    // `s-bridge` (waiting, so in Needs you too) and `s-3`.
    let rows: Vec<String> = (0..6).map(|at| rig.row(&mut cx, at).0).collect();
    assert_eq!(rows[4], "Refactor the bridge", "{rows:?}");

    // A plain click, then `⇧`-click on the waiting session's row in its
    // workspace: the rows between them in the workspace, `s-1` and `s-2`
    // among them, and nothing of what Needs you lists after it.
    click(&mut cx, handle, ("session", 1_usize));
    shift_click(&mut cx, handle, ("session", 4_usize));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["s-run", "s-1", "s-2", "s-bridge"]
    );

    // A range replaces the one before it.
    shift_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["s-run", "s-1"]);

    // The rows toggled with `⌘` stay when the range moves.
    click(&mut cx, handle, ("session", 1_usize));
    cmd_click(&mut cx, handle, ("session", 5_usize));
    shift_click(&mut cx, handle, ("session", 1_usize));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["s-3", "s-run", "s-1", "s-2", "s-bridge"],
        "from the row toggled to the one clicked"
    );
    shift_click(&mut cx, handle, ("session", 3_usize));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["s-3", "s-2", "s-bridge"],
        "the range is the toggled row's to this one"
    );
    click(&mut cx, handle, ("session", 1_usize));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // `⇧↓` from the waiting session's row in its workspace goes to the next
    // row of that workspace, not to Needs you's.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("s-bridge", cx));
    });
    render(&mut cx, handle);
    press(&mut cx, handle, "shift-down");
    assert_eq!(selected_now(&mut cx, &rig), ["s-bridge", "s-3"]);
    let focused = |cx: &mut HeadlessAppContext, key: &str| {
        cx.update_window(handle.into(), |_, window, cx| {
            rig.shell.read(cx).row_is_focused(key, window)
        })
        .unwrap()
    };
    assert!(
        focused(&mut cx, "s-3"),
        "the workspace's row, not Needs you's"
    );
    // `⇧↑` takes it back.
    press(&mut cx, handle, "shift-up");
    assert_eq!(selected_now(&mut cx, &rig), ["s-bridge"], "it shrinks");
    assert!(focused(&mut cx, "s-bridge"));
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // On a session not saved yet nothing is selected, and the keyboard goes on
    // to the next row that can be.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("open-0", cx));
    });
    render(&mut cx, handle);
    assert!(focused(&mut cx, "open-0"));
    press(&mut cx, handle, "shift-down");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    assert!(focused(&mut cx, "s-run"), "it moved on");
}

/// The words of the menu of the row at `at` of the column, opened with a
/// right click.
fn menu_of_row(cx: &mut HeadlessAppContext, rig: &Rig, at: usize) -> Vec<String> {
    right_click(cx, rig.handle, ("session", at));
    cx.update(|cx| rig.shell.read(cx).menu_words())
}

/// Archive N on real memory: it asks nothing, the rows leave at once, the
/// sessions are marked on disk, an open one closes (the window lands on an
/// empty session of its workspace) and a session in use stays and is counted.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn archiving_the_selection_leaves_a_session_in_use(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    // The repository's open session runs: it stays.
    rig.begin(&mut cx, 1, "keep running");
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Plan the sidebar rail",
            "Read the gitdir pointer",
            "Headless screenshot flows",
        ],
    );
    assert_eq!(selected_now(&mut cx, &rig), ["w-1", "w-3", "p-2"]);
    let first = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    assert_eq!(
        menu_of_row(&mut cx, &rig, first),
        [
            "Archive 3 sessions",
            "Close 2 sessions",
            "Delete 3 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(asked(&mut cx, &rig), None, "Archive asks nothing");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    // Gone from the column at once; the one that runs stays in it.
    let drawn = titles(&mut cx, &rig, 5);
    assert!(
        !drawn
            .iter()
            .any(|title| title == "Plan the sidebar rail" || title == "Read the gitdir pointer"),
        "{drawn:?}"
    );
    assert!(drawn
        .iter()
        .any(|title| title == "Headless screenshot flows"));
    for id in ["w-1", "w-3"] {
        wait_for(&mut cx, handle, "the marks", |_| {
            stored_archived(&memory, id) == Some(true)
        });
    }
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    wait_for(&mut cx, handle, "the words", |cx| {
        let said = shown_notices(cx, &rig);
        said.contains(&"Archived 2 sessions".to_string())
            && said.contains(&"1 session in use stays.".to_string())
    });
    // The session in front went: the window lands on an empty session of the
    // workspace, and the one that runs is still open.
    wait_for(&mut cx, handle, "an empty session of the workspace", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            let Some(front) = shell.front() else {
                return false;
            };
            shell.open_count() == 2
                && front.read(cx).current.is_none()
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    // A session in use and one that is idle: the idle one goes.
    select_rows(
        &mut cx,
        &rig,
        4,
        &["Headless screenshot flows", "Refactor the bridge"],
    );
    let flows = rows_called(&mut cx, &rig, 4, &["Headless screenshot flows"])[0];
    assert_eq!(
        menu_of_row(&mut cx, &rig, flows),
        [
            "Archive 2 sessions",
            "Close 1 session",
            "Delete 2 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    wait_for(&mut cx, handle, "the mark", |_| {
        stored_archived(&memory, "p-1") == Some(true)
    });
    assert_eq!(stored_archived(&memory, "p-2"), Some(false));
}

/// Close N: the open sessions that are idle close without asking, one in use
/// stays and is counted, and a session that is not open is left as it is.
pub(crate) fn closing_the_selection_leaves_a_session_in_use(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    rig.begin(&mut cx, 1, "keep running");
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Read the gitdir pointer",
            "Headless screenshot flows",
            "Plan the sidebar rail",
        ],
    );
    let first = rows_called(&mut cx, &rig, 5, &["Read the gitdir pointer"])[0];
    assert_eq!(
        menu_of_row(&mut cx, &rig, first),
        [
            "Archive 3 sessions",
            "Close 2 sessions",
            "Delete 3 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(asked(&mut cx, &rig), None, "Close asks nothing");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Closed 1 session; 1 session in use stays.".to_string())
    });
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 1);
    // Closing leaves them saved and listed.
    for id in ["w-1", "w-3", "p-2"] {
        assert_eq!(stored_archived(&memory, id), Some(false), "{id}");
    }
    assert_eq!(titles(&mut cx, &rig, 5).len(), 5);
    assert!(titles(&mut cx, &rig, 5)
        .iter()
        .any(|title| title == "Read the gitdir pointer"));
}

/// Delete N…: one ask on the Close ask's card, the title counting them and
/// the body naming the first three and the rest; `esc` keeps, and so do `⏎` and
/// the close keys; `⌘⌫` on a selected row asks the same; the button deletes each
/// as one is deleted (an open one closes first), a session in use is counted
/// in the ask and left out.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn deleting_the_selection_asks_once(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Plan the sidebar rail",
            "Count unread turns",
            "Refactor the bridge",
            "Read the gitdir pointer",
        ],
    );
    let first = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    let words = menu_of_row(&mut cx, &rig, first);
    assert_eq!(
        words,
        [
            "Archive 4 sessions",
            "Close 1 session",
            "Delete 4 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 4 sessions?".to_string(),
            "Plan the sidebar rail, Count unread turns, Refactor the bridge and 1 more".to_string()
        ))
    );
    assert_eq!(label_of(&mut cx, handle, "close-ask-yes"), "Delete");
    assert_eq!(label_of(&mut cx, handle, "close-ask-no"), "Keep");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    // `⏎`, `esc` and the close keys keep everything.
    press(&mut cx, handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None);

    // `⌘⌫` on a selected row asks the same, about the selection.
    select_rows(
        &mut cx,
        &rig,
        5,
        &["Count unread turns", "Plan the sidebar rail"],
    );
    let plan = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    tab_to_row(&mut cx, handle, plan);
    press(&mut cx, handle, "cmd-backspace");
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 2 sessions?".to_string(),
            "Count unread turns, Plan the sidebar rail".to_string()
        ))
    );
    press(&mut cx, handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None, "⌘W keeps them");
    for id in ["w-1", "w-2", "w-3", "p-1", "p-2"] {
        assert_eq!(stored_archived(&memory, id), Some(false), "{id} is kept");
    }

    // A session in use is counted in the ask and left out; an open one that
    // is idle goes, and the window lands on an empty session of its workspace.
    rig.begin(&mut cx, 1, "keep running");
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Plan the sidebar rail",
            "Read the gitdir pointer",
            "Headless screenshot flows",
        ],
    );
    let plan = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    right_click(&mut cx, handle, ("session", plan));
    click(&mut cx, handle, ("menu-item", 2_usize));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 2 sessions?".to_string(),
            "Plan the sidebar rail, Read the gitdir pointer. 1 session in use stays.".to_string()
        ))
    );
    click(&mut cx, handle, "close-ask-yes");
    assert_eq!(asked(&mut cx, &rig), None);
    for id in ["w-1", "w-3"] {
        wait_for(&mut cx, handle, "the deletions", |_| {
            stored_archived(&memory, id).is_none()
        });
    }
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    assert_eq!(stored_archived(&memory, "w-2"), Some(false), "not selected");
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Deleted 2 sessions".to_string())
    });
    wait_for(&mut cx, handle, "an empty session of the workspace", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell
                .front()
                .is_some_and(|front| front.read(cx).current.is_none())
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].saved.len() == 1)
    });
}

/// The Archived view's selection: `⌘`-click and `⌘A` select, `esc` clears
/// without leaving, the menu is Restore N and Delete N…, Restore brings them
/// back with its words, and Delete… asks as it does in the column.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn selecting_in_the_archived_view(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].saved.len() == 1)
    });
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    wait_for(&mut cx, handle, "the archived lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].archived.len() == 2)
    });

    // Newest first: Count unread turns, then Plan the sidebar rail.
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    shift_click(&mut cx, handle, ("archived-session", 1_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["w-2", "w-1"]);
    right_click(&mut cx, handle, ("archived-session", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["Restore 2 sessions", "Delete 2 sessions…"]
    );
    press(&mut cx, handle, "escape");

    // `⌘A` on a row, then `esc` clears and stays in the view.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "cmd-a");
    assert_eq!(selected_now(&mut cx, &rig).len(), 2);
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).view()),
        lulu_app::directory::View::Archived,
        "esc cleared the selection and nothing else"
    );

    // Delete… asks once, and `esc` keeps.
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    cmd_click(&mut cx, handle, ("archived-session", 1_usize));
    right_click(&mut cx, handle, ("archived-session", 0_usize));
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 2 sessions?".to_string(),
            "Count unread turns, Plan the sidebar rail".to_string()
        ))
    );
    press(&mut cx, handle, "escape");
    assert_eq!(stored_archived(&memory, "w-1"), Some(true));

    // Restore N: back in the workspace's list, said once.
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    cmd_click(&mut cx, handle, ("archived-session", 1_usize));
    right_click(&mut cx, handle, ("archived-session", 1_usize));
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    for id in ["w-1", "w-2"] {
        wait_for(&mut cx, handle, "the marks to go", |_| {
            stored_archived(&memory, id) == Some(false)
        });
    }
    wait_for(&mut cx, handle, "the words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str) == Some("Restored 2 sessions")
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).groups()[0];
            group.saved.len() == 3 && group.archived.is_empty()
        })
    });

    // Put away again, then deleted from the view: the button deletes both.
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the archived lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].archived.len() == 2)
    });
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    cmd_click(&mut cx, handle, ("archived-session", 1_usize));
    right_click(&mut cx, handle, ("archived-session", 0_usize));
    click(&mut cx, handle, ("menu-item", 1_usize));
    click(&mut cx, handle, "close-ask-yes");
    for id in ["w-1", "w-2"] {
        wait_for(&mut cx, handle, "the deletions", |_| {
            stored_archived(&memory, id).is_none()
        });
    }
    wait_for(&mut cx, handle, "the words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str) == Some("Deleted 2 sessions")
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[0].archived.is_empty())
    });
}

/// A memory that lists the sessions it was given, newest first, and counts
/// the reads that make a store bring its index up to date: each listing (by
/// the limit it asked for) and each read of the pins.
struct Counted {
    sessions: Vec<agent::capabilities_core::SessionMeta>,
    listings: std::sync::Mutex<Vec<usize>>,
    pin_reads: std::sync::atomic::AtomicUsize,
}

impl Counted {
    fn counts(&self) -> (Vec<usize>, usize) {
        (
            self.listings.lock().unwrap().clone(),
            self.pin_reads.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

#[async_trait::async_trait]
impl SessionMemory for Counted {
    async fn reserve_session_id(
        &self,
        _cwd: &Path,
    ) -> Result<String, agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn save_transcript(
        &self,
        _session_id: &str,
        _messages: &[agent::model::Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn list_sessions(&self, limit: usize) -> Vec<agent::capabilities_core::SessionMeta> {
        self.listings.lock().unwrap().push(limit);
        self.sessions.iter().take(limit).cloned().collect()
    }

    async fn pinned_sessions(&self) -> Vec<agent::capabilities_core::SessionMeta> {
        self.pin_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.sessions
            .iter()
            .filter(|meta| meta.pinned.is_some())
            .cloned()
            .collect()
    }

    async fn set_title(
        &self,
        _session_id: &str,
        _title: &str,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn set_archived(
        &self,
        _session_id: &str,
        _archived: bool,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn set_pinned(
        &self,
        _session_id: &str,
        _pinned: bool,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn load_transcript(
        &self,
        session_id: &str,
    ) -> Result<Vec<agent::model::Message>, agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::NotFound(
            session_id.into(),
        ))
    }

    async fn delete_session(
        &self,
        _session_id: &str,
    ) -> Result<bool, agent::capabilities_core::MemoryError> {
        Ok(false)
    }

    fn layout(&self, _session_id: &str) -> Option<agent::capabilities_core::SessionLayout> {
        None
    }
}

/// One reading of the sidebar's lists is one growing listing of the store,
/// however many workspaces it lists: grown until every workspace has its
/// fifty or the store has no more, and one read of the pins. Each read makes
/// the store bring its index up to date with every session's log, so a
/// reading per workspace scanned the sessions folder over and over. Each
/// workspace still gets its own list: its worktrees' sessions, and a pin
/// older than its fifty after them.
pub(crate) fn one_reading_of_the_lists_is_one_listing_whatever_the_folders(
    mut cx: HeadlessAppContext,
) {
    let folders: Vec<PathBuf> = (0..6)
        .map(|n| {
            let dir = super::golden::scratch().join(format!("one-reading-{n}"));
            std::fs::create_dir_all(&dir).unwrap();
            lulu_app::directory::resolve(&dir)
        })
        .collect();
    let meta = |id: String, cwd: &Path, minutes: i64, pinned: Option<u64>| {
        let at = chrono::DateTime::parse_from_rfc3339("2026-10-17T12:00:00Z").unwrap()
            - chrono::Duration::minutes(minutes);
        agent::capabilities_core::SessionMeta {
            id,
            timestamp: at.to_rfc3339(),
            model: String::new(),
            cwd: cwd.to_string_lossy().into_owned(),
            turns: 1,
            title: None,
            archived: false,
            pinned,
        }
    };
    // The second workspace is the busy one: its sixty newest come first, so
    // the others are found only as the listing grows, and its pin is older
    // than its fifty. The first has a session in a worktree.
    let mut sessions: Vec<_> = (0..60)
        .map(|n| meta(format!("busy-{n}"), &folders[1], n, None))
        .collect();
    sessions.push(meta(
        "tree".to_string(),
        &folders[0].join(".lulu/worktrees/ab12cd34"),
        100,
        None,
    ));
    for (at, folder) in folders.iter().enumerate() {
        sessions.extend((0..2).map(|n| meta(format!("w{at}-{n}"), folder, 200 + n, None)));
    }
    sessions.push(meta("old-pin".to_string(), &folders[1], 900, Some(1)));
    let memory = Arc::new(Counted {
        sessions,
        listings: std::sync::Mutex::new(Vec::new()),
        pin_reads: std::sync::atomic::AtomicUsize::new(0),
    });

    let store = tempfile::tempdir().unwrap();
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let memory_capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        memory_capability,
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &folders[0],
    );
    let env = Env {
        fleet,
        bridge: Bridge::new().unwrap(),
        memory: Arc::clone(&memory) as Arc<dyn SessionMemory>,
        saver,
        state_path: None,
    };
    let mut out = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(Some(env), WindowState::default(), window, cx);
                for folder in &folders {
                    shell.set_saved(folder, Vec::new(), None);
                }
                shell
            });
            out = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let shell = out.unwrap();
    render(&mut cx, handle);
    assert_eq!(memory.counts(), (Vec::new(), 0), "nothing read yet");

    cx.update(|cx| shell.update(cx, Shell::refresh_groups));
    let ids = |cx: &mut HeadlessAppContext| -> Vec<Vec<String>> {
        cx.update(|cx| {
            shell
                .read(cx)
                .groups()
                .iter()
                .map(|group| group.saved.iter().map(|row| row.id.clone()).collect())
                .collect()
        })
    };
    wait_for(&mut cx, handle, "the lists", |cx| {
        ids(cx).iter().all(|listed| !listed.is_empty())
    });
    // The busy workspace's fifty fill the first window; the listing grows to
    // find the others and once more to see the store has no more.
    assert_eq!(memory.counts(), (vec![50, 200, 800], 1));
    let lists = ids(&mut cx);
    assert_eq!(lists[0], ["tree", "w0-0", "w0-1"]);
    assert_eq!(lists[1].len(), 51, "its fifty, then the pin past them");
    assert_eq!(lists[1][0], "busy-0");
    assert_eq!(lists[1][49], "busy-49");
    assert_eq!(lists[1][50], "old-pin");
    for (at, listed) in lists.iter().enumerate().skip(2) {
        assert_eq!(*listed, [format!("w{at}-0"), format!("w{at}-1")]);
    }
}
