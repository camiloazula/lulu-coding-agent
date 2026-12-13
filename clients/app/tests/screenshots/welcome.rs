//! The welcome (`docs/design/app.md` §9.16), headless: its setup row and the
//! menu of its workspace button, the menus of the tray and the lists over the
//! composer opening fully with the composer in the middle of the column, and
//! what the row does on a real repository and a real store: choosing another
//! workspace moves the empty session there with what was typed and leaves no
//! stray empty session behind, and ticking Worktree puts the session in a
//! worktree of its own and unticking brings it back to a plain one, leaving
//! the clean worktree removed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::views::{SessionView, Shell, Which};

use super::boards::{capture, has};
use super::cards::{click, press, render, wait_for};
use super::sessions::{folder, rig, session};
use super::worktrees::{fixture, git};
use crate::Settle as _;

/// A window `height` tall over one scripted empty session: the welcome in a
/// column of that height.
fn window_of(
    cx: &mut HeadlessAppContext,
    height: f32,
) -> (WindowHandle<Root>, Entity<SessionView>, Entity<Shell>) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let folder = super::boards::repo();
    let mut made = None;
    let handle = cx
        .open_window(size(px(1440.), px(height)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = SessionView::new(None, None, facts, folder, window, cx);
                ws.hold_clock_still();
                ws
            });
            let shell = Shell::over(workspace.clone(), window, cx);
            shell.update(cx, |shell, _| shell.hold_clock_still());
            made = Some((workspace, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    cx.update(lulu_app::keymap::bind);
    let (ws, shell) = made.unwrap();
    render(cx, handle);
    (handle, ws, shell)
}

/// The id of the row of the workspace menu for the workspace in `folder`.
fn row_of(folder: &Path) -> String {
    format!("popover-row-workspace:{}", folder.display())
}

/// Where the element `id` is drawn, as (top, bottom).
fn span(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &str) -> (f32, f32) {
    let id = gpui_kit::SharedString::from(id.to_string());
    cx.update_window(handle.into(), |_, window, _| {
        let bounds = window.find(id).bounds();
        (bounds.top().as_f32(), bounds.bottom().as_f32())
    })
    .unwrap()
}

/// The menus of the tray, the Add menu, the `/` list and the meter's card open
/// fully on screen with the composer in the middle of the column: above it
/// where there is room, under it where there is not (a short window), and
/// never cut.
pub(crate) fn the_menus_open_fully_with_the_composer_in_the_middle(mut cx: HeadlessAppContext) {
    for height in [900., 520.] {
        let (handle, ws, _shell) = window_of(&mut cx, height);
        let (tray_top, tray_bottom) = span(&mut cx, handle, "tray");
        let (composer_top, composer_bottom) = span(&mut cx, handle, "composer");
        assert!(
            composer_top > 80. && composer_bottom < height - 80.,
            "the composer is in the middle at {height}: {composer_top}..{composer_bottom}"
        );
        // The mark is 56 px wide and 16 px over the setup row, and adds its
        // room under the block without moving what is under it: the block
        // from the setup row down (the composer, its tray, what is under
        // them: the chip, when the last session changed files) is centred
        // 48 px above the column's middle (`composer_middle`'s row), as it
        // was before the mark.
        let (mark_top, mark_bottom) = span(&mut cx, handle, "welcome-mark");
        let (setup_top, _) = span(&mut cx, handle, "setup");
        let (_, block_bottom) = span(&mut cx, handle, "welcome-block");
        assert!(
            (mark_bottom - mark_top - 44.).abs() < 0.5,
            "the mark is 44 px high: {mark_top}..{mark_bottom}"
        );
        assert!(
            (setup_top - mark_bottom - 16.).abs() < 0.5,
            "16 px over the setup row: {mark_bottom} {setup_top}"
        );
        let (column_top, column_bottom) = span(&mut cx, handle, "empty-session");
        let middle = f32::midpoint(setup_top, block_bottom) - column_top;
        let expected = (column_bottom - column_top) / 2. - 48.;
        assert!(
            (middle - expected).abs() < 0.5,
            "the block under the mark is where it was at {height}: {middle} vs {expected}"
        );
        for which in [Which::Mode, Which::Provider, Which::Model, Which::Effort] {
            cx.update_window(handle.into(), |_, window, cx| {
                ws.update(cx, |ws, cx| ws.open_popover(which, window, cx));
            })
            .unwrap();
            render(&mut cx, handle);
            let (top, bottom) = span(&mut cx, handle, "popover");
            assert!(
                top >= 0. && bottom <= height,
                "{which:?} at {height}: {top}..{bottom} is cut"
            );
            assert!(
                bottom <= tray_top + 1. || top >= tray_bottom - 1.,
                "{which:?} at {height}: {top}..{bottom} covers the tray {tray_top}..{tray_bottom}"
            );
            if height > 800. {
                assert!(bottom <= tray_top + 1., "{which:?} rises over its fact");
            }
            press(&mut cx, handle, "escape");
        }
        // The Add menu stands over (or under) the composer's box.
        click(&mut cx, handle, "composer-add");
        let (top, bottom) = span(&mut cx, handle, "popover");
        assert!(top >= 0. && bottom <= height, "the Add menu at {height}");
        assert!(
            bottom <= composer_top + 1. || top >= composer_bottom - 1.,
            "the Add menu at {height} covers the composer"
        );
        press(&mut cx, handle, "escape");
        // The meter's card.
        click(&mut cx, handle, "meter");
        let (top, bottom) = span(&mut cx, handle, "meter-card");
        assert!(
            top >= 0. && bottom <= height,
            "the card at {height}: {top}..{bottom}"
        );
        click(&mut cx, handle, "meter");
        // The `/` list, drawn from what is typed.
        cx.update_window(handle.into(), |_, window, cx| window.input("/", cx))
            .unwrap();
        render(&mut cx, handle);
        assert!(has(&mut cx, handle, "slash-menu"), "the / list at {height}");
        let (top, bottom) = span(&mut cx, handle, "slash-menu");
        assert!(
            top >= 0. && bottom <= height,
            "the / list at {height}: {top}..{bottom}"
        );
        assert!(
            bottom <= composer_top + 1. || top >= composer_bottom - 1.,
            "the / list at {height} covers the composer: {top}..{bottom}"
        );
    }
}

/// Where the element `id` is drawn, as (left, right).
fn across(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &str) -> (f32, f32) {
    let id = gpui_kit::SharedString::from(id.to_string());
    cx.update_window(handle.into(), |_, window, _| {
        let bounds = window.find(id).bounds();
        (bounds.left().as_f32(), bounds.right().as_f32())
    })
    .unwrap()
}

/// The pane opened beside the empty session leaves the welcome in the column
/// left of it, its block in the middle of that column and the neurons under
/// that column only; expanded, the pane takes the column and the welcome goes;
/// closed again, the welcome is back.
pub(crate) fn the_welcome_stays_beside_the_pane(mut cx: HeadlessAppContext) {
    let (handle, ws, shell) = window_of(&mut cx, 900.);
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_pane(lulu_app::views::Tab::Steps, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "pane"), "the pane is open");
    assert!(
        has(&mut cx, handle, "welcome-block"),
        "the welcome stays beside the pane"
    );
    let (column_left, column_right) = across(&mut cx, handle, "empty-session");
    let (pane_left, _) = across(&mut cx, handle, "pane");
    assert!(
        column_right <= pane_left + 0.5,
        "the welcome is left of the pane: {column_right} vs {pane_left}"
    );
    let (block_left, block_right) = across(&mut cx, handle, "welcome-block");
    let middle = f32::midpoint(block_left, block_right);
    let expected = f32::midpoint(column_left, column_right);
    assert!(
        (middle - expected).abs() < 0.5,
        "the block is in the middle of the column: {middle} vs {expected}"
    );
    // The field is built for its size rounded up to 64 px.
    let field = cx.update(|cx| {
        shell
            .read(cx)
            .views()
            .neurons()
            .read(cx)
            .field()
            .map(|field| field.width)
    });
    let column = column_right - column_left;
    assert!(
        field.is_some_and(|width| width >= column && width < column + 64.),
        "the neurons lie under the column only: {field:?} for {column}"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_pane_expanded(true, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(
        !has(&mut cx, handle, "welcome-block"),
        "the pane expanded takes the column"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_pane_expanded(false, window, cx);
            ws.close_pane(window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(
        has(&mut cx, handle, "welcome-block"),
        "the welcome is back with the pane closed"
    );
}

/// The scripted window of the boards: two workspaces in the sidebar (one with
/// a branch), the empty session in the first.
fn two_workspaces(cx: &mut HeadlessAppContext, folders: (&Path, &Path)) -> super::sessions::Rig {
    let (lulu, coco) = (folders.0.to_path_buf(), folders.1.to_path_buf());
    rig(cx, 1440., 0, true, None, move |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    })
}

/// The workspace menu (a board): every workspace open in the sidebar with its
/// branch on the right, the one the session is in ticked, and Open project…
/// with its key under a rule.
pub(crate) fn workspace_menu_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, (&lulu, &coco));
    let handle = rig.handle;
    for part in ["setup", "setup-workspace", "setup-branch", "setup-worktree"] {
        assert!(has(&mut cx, handle, part), "{part} is drawn");
    }
    click(&mut cx, handle, "setup-workspace");
    // A row is addressed by its folder, not by its place in the list.
    let (first, second) = (row_of(&lulu), row_of(&coco));
    for part in [&first, &second, "popover-row-open-folder"].map(String::from) {
        assert!(has(&mut cx, handle, part.clone()), "{part} is in the menu");
    }
    assert!(
        !has(&mut cx, handle, row_of(&folder("welcome-nowhere"))),
        "two"
    );
    let ticked: Vec<bool> = cx
        .update_window(handle.into(), |_, window, _| {
            [first.clone(), second.clone()]
                .map(|id| window.find(id).expanded() == Some(true))
                .to_vec()
        })
        .unwrap();
    assert_eq!(
        ticked,
        [true, false],
        "the session's workspace is the chosen"
    );
    // The menu is over the setup row, within the window.
    let (setup_top, _) = span(&mut cx, handle, "setup-workspace");
    let (top, bottom) = span(&mut cx, handle, "popover");
    assert!(
        top >= 0. && bottom <= setup_top,
        "above its button: {top}..{bottom}"
    );
    capture(
        &mut cx,
        handle,
        out,
        if dark {
            "app-workspace-menu-dark"
        } else {
            "app-workspace-menu-light"
        },
    );
    press(&mut cx, handle, "escape");
    assert!(!has(&mut cx, handle, "popover"), "esc closes it");
}

/// The setup row of a window with the boards' workspaces: it names the
/// workspace and the branch, its checkbox is the session's truth, and a
/// folder that is not a repository leaves it disabled.
pub(crate) fn the_setup_row_tells_where_the_session_is(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, (&lulu, &coco));
    let handle = rig.handle;
    let label = |cx: &mut HeadlessAppContext, id: &str| {
        let id = gpui_kit::SharedString::from(id.to_string());
        cx.update_window(handle.into(), |_, window, _| {
            window.find(id).label().map(ToString::to_string)
        })
        .unwrap()
    };
    assert_eq!(
        label(&mut cx, "setup-workspace").as_deref(),
        Some("Project lulu-coding-agent")
    );
    assert_eq!(label(&mut cx, "setup-branch").as_deref(), Some("main"));
    let selected = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, _| {
            window.find("setup-worktree").selected()
        })
        .unwrap()
    };
    assert_eq!(selected(&mut cx), Some(false), "in the workspace's folder");
    // The row is the empty session's alone: the first message takes it away.
    cx.update(|cx| rig.sessions[0].update(cx, |ws, cx| ws.begin_turn("hello", cx)));
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "setup"), "no row once it has begun");
    assert!(!has(&mut cx, handle, "starters"));
}

/// Choosing another workspace in the menu: on a real repository and store,
/// the empty session goes there with what was typed, the one left behind is
/// closed (no stray `New session`), and Open project… is the `⌘O` act.
pub(crate) fn choosing_another_workspace_moves_the_empty_session(mut cx: HeadlessAppContext) {
    let fx = fixture("welcome-move");
    let other = folder("welcome-other");
    let rig = fx.window(&mut cx);
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, _| shell.set_saved(&other, Vec::new(), None));
    });
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("fix the strip", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| rig.sessions[0].read(cx).draft(cx)),
        "fix the strip"
    );

    click(&mut cx, handle, "setup-workspace");
    click(&mut cx, handle, row_of(&other));
    wait_for(
        &mut cx,
        handle,
        "the session in the other workspace",
        |cx| {
            cx.update(|cx| {
                let shell = rig.shell.read(cx);
                shell.sessions().count() == 1
                    && shell
                        .sessions()
                        .front()
                        .is_some_and(|ws| ws.read(cx).folder() == other.as_path())
            })
        },
    );
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        let front = shell.sessions().front().unwrap().read(cx);
        assert_eq!(
            front.draft(cx),
            "fix the strip",
            "what was typed went along"
        );
        assert!(front.is_empty() && front.current.is_none());
        assert_eq!(
            shell.sessions().count(),
            1,
            "the empty session left behind is closed"
        );
    });
    // And back: the one in the first workspace is made again, with the text.
    wait_for(&mut cx, handle, "the row in the new place", |cx| {
        has(cx, handle, "setup-workspace")
    });
    click(&mut cx, handle, "setup-workspace");
    click(&mut cx, handle, row_of(&fx.repo));
    wait_for(
        &mut cx,
        handle,
        "the session back in the repository",
        |cx| {
            cx.update(|cx| {
                let shell = rig.shell.read(cx);
                shell.sessions().count() == 1
                    && shell
                        .sessions()
                        .front()
                        .is_some_and(|ws| ws.read(cx).folder() == fx.repo.as_path())
            })
        },
    );
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .front()
            .unwrap()
            .read(cx)
            .draft(cx)),
        "fix the strip"
    );
}

/// Ticking Worktree: the session goes into a worktree of its own (with
/// what was typed, and no plain empty session left); unticking brings it back
/// to a plain session and the clean worktree, with its branch, is removed.
pub(crate) fn ticking_new_worktree_moves_the_session_into_one_and_back(mut cx: HeadlessAppContext) {
    let fx = fixture("welcome-tree");
    let rig = fx.window(&mut cx);
    let handle = rig.handle;
    // The workspace's branch is read off the window's thread.
    wait_for(&mut cx, handle, "the branch", |cx| {
        has(cx, handle, "setup-branch")
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("wrap the chips", cx);
    })
    .unwrap();
    render(&mut cx, handle);

    let in_tree = |cx: &mut HeadlessAppContext, rig: &super::sessions::Rig| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell
                .sessions()
                .front()
                .is_some_and(|ws| agent::worktree::of_cwd(ws.read(cx).folder()).is_some())
        })
    };
    assert!(!in_tree(&mut cx, &rig));
    click(&mut cx, handle, "setup-worktree");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        in_tree(cx, &rig) && cx.update(|cx| rig.shell.read(cx).sessions().count()) == 1
    });
    let trees = agent::worktree::list(&fx.repo);
    assert_eq!(trees.len(), 1, "{trees:?}");
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .front()
            .unwrap()
            .read(cx)
            .draft(cx)),
        "wrap the chips",
        "what was typed went along"
    );
    wait_for(&mut cx, handle, "the box ticked", |cx| {
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find("setup-worktree")
                .and_then(|found| found.selected())
        })
        .unwrap()
            == Some(true)
    });

    click(&mut cx, handle, "setup-worktree");
    wait_for(&mut cx, handle, "the session in the folder again", |cx| {
        !in_tree(cx, &rig) && cx.update(|cx| rig.shell.read(cx).sessions().count()) == 1
    });
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .front()
            .unwrap()
            .read(cx)
            .draft(cx)),
        "wrap the chips"
    );
    // Closing the empty worktree session abandoned its clean worktree, and
    // then its branch (`worktree::abandon` removes one, then deletes the
    // other, so both are waited for).
    wait_for(
        &mut cx,
        handle,
        "the worktree removed, and its branch",
        |_| {
            agent::worktree::list(&fx.repo).is_empty()
                && git(&fx.repo, &["branch", "--list", "lulu/*"]).is_empty()
        },
    );
    std::thread::sleep(Duration::from_millis(50));
    cx.settle();
}

/// A folder that is not a repository cannot have a worktree: the box is
/// disabled (a press does nothing, nothing is made).
pub(crate) fn outside_a_repository_the_box_is_disabled(mut cx: HeadlessAppContext) {
    let fx = fixture("welcome-plain");
    std::fs::remove_dir_all(fx.repo.join(".git")).unwrap();
    let rig = fx.window(&mut cx);
    let handle = rig.handle;
    assert!(has(&mut cx, handle, "setup-worktree"), "still drawn");
    click(&mut cx, handle, "setup-worktree");
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    render(&mut cx, handle);
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 1);
    assert!(!fx.repo.join(".lulu").exists(), "no worktree was made");
}

// -- moving the empty session: what goes along, and when -----------------------

/// The workspaces of a real window: the repository the session is in and
/// `name`, a second one open in the sidebar.
fn with_other(
    cx: &mut HeadlessAppContext,
    name: &str,
    other: &str,
) -> (super::worktrees::Fixture, super::sessions::Rig, PathBuf) {
    let fx = fixture(name);
    let other = folder(other);
    let rig = fx.window(cx);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, _| shell.set_saved(&other, Vec::new(), None));
    });
    render(cx, rig.handle);
    (fx, rig, other)
}

/// Choose the workspace in `folder` on the setup row's menu.
fn choose(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, folder: &Path) {
    click(cx, handle, "setup-workspace");
    click(cx, handle, row_of(folder));
}

/// The sessions open, as (folder, draft), in the window's order.
fn sessions_open(
    cx: &mut HeadlessAppContext,
    rig: &super::sessions::Rig,
) -> Vec<(PathBuf, String)> {
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        (0..shell.sessions().count())
            .filter_map(|at| shell.sessions().session(at))
            .map(|ws| (ws.read(cx).folder().to_path_buf(), ws.read(cx).draft(cx)))
            .collect()
    })
}

/// Wait until the session in front is in `folder`, and what is there then.
fn wait_in(
    cx: &mut HeadlessAppContext,
    rig: &super::sessions::Rig,
    folder: &Path,
) -> Vec<(PathBuf, String)> {
    wait_for(cx, rig.handle, "the session in the folder", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .is_some_and(|ws| ws.read(cx).folder() == folder)
        })
    });
    sessions_open(cx, rig)
}

/// Type `text` into the session in front.
fn type_in(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, text: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
    render(cx, handle);
}

/// Moving the empty session takes its images and its long pastes along under
/// the chips they had, and the caret ends where the text ends, however many
/// lines it has.
pub(crate) fn a_move_carries_the_images_and_pastes_and_the_caret_goes_to_the_end(
    mut cx: HeadlessAppContext,
) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-held", "welcome-held-other");
    let handle = rig.handle;
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(
        &shot,
        super::composer::png(32, 24, |x, y| [x as u8 * 8, y as u8 * 10, 99]),
    )
    .unwrap();
    let log = "error[E0599]: no method named `layout`\n".repeat(30);
    type_in(&mut cx, handle, "look\nat this ");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |ws, cx| {
            ws.attach_paths(std::slice::from_ref(&shot), window, cx);
            assert!(ws.paste_text(&log, window, cx), "a long paste is held");
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let typed = cx.update(|cx| rig.sessions[0].read(cx).draft(cx));
    assert!(typed.contains("[Image #1]") && typed.contains("[Pasted text #2"));
    for chip in ["attached-1", "pasted-2"] {
        assert!(has(&mut cx, handle, chip), "{chip} is under the text");
    }

    choose(&mut cx, handle, &other);
    let open = wait_in(&mut cx, &rig, &other);
    assert_eq!(open.len(), 1, "the one left behind is closed: {open:?}");
    assert_eq!(open[0].1, typed, "the words went along");
    render(&mut cx, handle);
    for chip in ["attached-1", "pasted-2"] {
        assert!(has(&mut cx, handle, chip), "{chip} went along too");
    }
    // The caret is at the end: what is typed next follows the text.
    type_in(&mut cx, handle, "!");
    assert_eq!(
        sessions_open(&mut cx, &rig)[0].1,
        format!("{typed}!"),
        "the caret is at the end of the text"
    );
}

/// What is typed while the new session is on its way goes along: the text is
/// read when the session is there, not when the move was asked for.
pub(crate) fn text_typed_while_the_start_is_pending_goes_along(mut cx: HeadlessAppContext) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-late", "welcome-late-other");
    let handle = rig.handle;
    type_in(&mut cx, handle, "fix the");
    choose(&mut cx, handle, &other);
    type_in(&mut cx, handle, " strip");
    let open = wait_in(&mut cx, &rig, &other);
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].1, "fix the strip", "what was typed meanwhile too");
}

/// A session that has said something while the new one started is left as it
/// is: nothing is taken from it, it is not closed, and the front stays with
/// the person, who is working in it. The new session stays empty beside it.
pub(crate) fn a_session_used_while_the_start_is_pending_is_left_as_it_is(
    mut cx: HeadlessAppContext,
) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-used", "welcome-used-other");
    let handle = rig.handle;
    type_in(&mut cx, handle, "draft");
    choose(&mut cx, handle, &other);
    cx.update(|cx| {
        rig.sessions[0].update(cx, |ws, cx| ws.begin_turn("hello", cx));
    });
    wait_for(&mut cx, handle, "the new session", |cx| {
        cx.update(|cx| rig.shell.read(cx).sessions().count()) == 2
    });
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(
            shell.sessions().front(),
            Some(&rig.sessions[0]),
            "the person's session keeps the front"
        );
        let new = shell.sessions().session(1).unwrap().read(cx);
        assert!(new.folder() == other.as_path() && new.is_empty());
        assert_eq!(new.draft(cx), "", "nothing was taken from the used one");
    });
}

/// One move of a session is on its way at a time: while it is, the row is
/// busy (the workspace button opens no menu) and a second move asked of the
/// window is ignored, so no second session starts.
pub(crate) fn one_move_is_on_its_way_at_a_time(mut cx: HeadlessAppContext) {
    let (fx, rig, other) = with_other(&mut cx, "welcome-once", "welcome-once-other");
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the branch", |cx| {
        has(cx, handle, "setup-branch")
    });
    click(&mut cx, handle, "setup-worktree");
    // Busy: the button does not open its menu...
    click(&mut cx, handle, "setup-workspace");
    assert!(!has(&mut cx, handle, "popover"), "the row is busy");
    // ...and the window ignores a second move of that session.
    let (shell, ws) = (rig.shell.clone(), rig.sessions[0].clone());
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.move_empty(&ws, other.clone(), false, window, cx);
        });
    })
    .unwrap();
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .is_some_and(|ws| agent::worktree::of_cwd(ws.read(cx).folder()).is_some())
        })
    });
    // Give a second start every chance to land.
    std::thread::sleep(Duration::from_millis(400));
    cx.settle();
    render(&mut cx, handle);
    let open = sessions_open(&mut cx, &rig);
    assert_eq!(open.len(), 1, "no second session came: {open:?}");
    assert_eq!(agent::worktree::list(&fx.repo).len(), 1);
    // Landed: the row is free again.
    wait_for(&mut cx, handle, "the row free", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .is_some_and(|ws| ws.read(cx).draft(cx).is_empty())
        })
    });
    click(&mut cx, handle, "setup-workspace");
    assert!(has(&mut cx, handle, "popover"), "its menu opens again");
}

/// A workspace that has an empty session with a draft of its own keeps it:
/// the move starts a session instead of writing over the draft.
pub(crate) fn an_empty_session_with_a_draft_is_not_reused(mut cx: HeadlessAppContext) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-draft", "welcome-draft-other");
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.new_session(other.clone(), window, cx));
    })
    .unwrap();
    wait_in(&mut cx, &rig, &other);
    type_in(&mut cx, handle, "keep me");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    type_in(&mut cx, handle, "mine");

    choose(&mut cx, handle, &other);
    wait_for(&mut cx, handle, "the move", |cx| {
        sessions_open(cx, &rig)
            .iter()
            .any(|(_, draft)| draft == "mine")
            && cx.update(|cx| rig.shell.read(cx).sessions().count()) == 2
    });
    let mut drafts: Vec<String> = sessions_open(&mut cx, &rig)
        .into_iter()
        .map(|(_, draft)| draft)
        .collect();
    drafts.sort();
    assert_eq!(
        drafts,
        ["keep me", "mine"],
        "the draft was not written over"
    );
}

/// A start already on its way for the place (`⌘N` in it) takes the empty
/// session's words and closes it, as one started for the move would.
pub(crate) fn a_start_already_on_its_way_takes_the_carry(mut cx: HeadlessAppContext) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-busy", "welcome-busy-other");
    let handle = rig.handle;
    type_in(&mut cx, handle, "carry me");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.new_session(other.clone(), window, cx));
    })
    .unwrap();
    choose(&mut cx, handle, &other);
    let open = wait_in(&mut cx, &rig, &other);
    assert_eq!(open.len(), 1, "the empty one is closed: {open:?}");
    assert_eq!(open[0].1, "carry me");
}

/// A long workspace name gives way, with an ellipsis, before the branch and
/// the box are pushed out of the row, at the window's least width.
pub(crate) fn a_long_workspace_name_is_cut_before_it_pushes_the_box_out(
    mut cx: HeadlessAppContext,
) {
    let long = folder(&"a-very-long-workspace-name-".repeat(4));
    let rig = rig(&mut cx, 1100., 0, true, None, move |window, cx| {
        vec![session(window, cx, &long, None, None)]
    });
    let handle = rig.handle;
    let edges = |cx: &mut HeadlessAppContext, id: &str| {
        let id = gpui_kit::SharedString::from(id.to_string());
        cx.update_window(handle.into(), |_, window, _| {
            let bounds = window.find(id).bounds();
            (bounds.left().as_f32(), bounds.right().as_f32())
        })
        .unwrap()
    };
    let (_, name_right) = edges(&mut cx, "setup-workspace");
    let (box_left, box_right) = edges(&mut cx, "setup-worktree");
    let (_, row_right) = edges(&mut cx, "setup");
    assert!(
        name_right <= box_left,
        "the name ends at {name_right}, the box starts at {box_left}"
    );
    assert!(box_right <= row_right + 0.5, "the box is inside the row");
}

/// The `/` list is drawn on one side of the composer for as long as it is
/// open, at the window's least height: the side is chosen for the list whole,
/// not for the rows the text leaves.
pub(crate) fn the_slash_list_keeps_its_side_while_typed_to(mut cx: HeadlessAppContext) {
    let (handle, _ws, _shell) = window_of(&mut cx, 640.);
    let (composer_top, _) = span(&mut cx, handle, "composer");
    let mut sides = Vec::new();
    for typed in ["/", "m", "o", "d", "e", "l"] {
        type_in(&mut cx, handle, typed);
        assert!(has(&mut cx, handle, "slash-menu"), "still open at {typed}");
        let (_, bottom) = span(&mut cx, handle, "slash-menu");
        sides.push(bottom <= composer_top + 1.);
    }
    assert!(
        sides.iter().all(|above| *above == sides[0]),
        "the list jumped sides while typed to: {sides:?}"
    );
}

/// The strip's project chip (§7): the project's name with `+N folders` when
/// it has sources; its menu is Switch project, Edit project… and Reveal
/// folder; Switch project works on a session that has said nothing and is
/// disabled, with its reason, after the first message; Edit project… opens
/// the dialog (Create project for an implicit project); Reveal folder shows
/// the primary; and the session's own menu (its title) has no Reveal folder.
pub(crate) fn the_project_chip_is_a_menu_of_the_project(mut cx: HeadlessAppContext) {
    use super::sidebar::label_of;

    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, (&lulu, &coco));
    let handle = rig.handle;
    let words = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).menus().words());
    let chip = |cx: &mut HeadlessAppContext| label_of(cx, handle, "strip-project");

    // The name alone for a project with the primary only, then with its
    // folders counted.
    assert_eq!(chip(&mut cx), "lulu-coding-agent");
    for (extra, said) in [
        (1, "lulu-coding-agent +1 folder"),
        (2, "lulu-coding-agent +2 folders"),
    ] {
        cx.update(|cx| {
            rig.shell
                .update(cx, |shell, _| shell.set_project_extra(&lulu, extra));
        });
        render(&mut cx, handle);
        assert_eq!(chip(&mut cx), said);
    }
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, _| shell.set_project_extra(&lulu, 0));
    });
    render(&mut cx, handle);
    assert_eq!(
        chip(&mut cx),
        "lulu-coding-agent",
        "back to the primary alone"
    );

    // The menu: three items, none disabled on a session that said nothing.
    click(&mut cx, handle, "strip-project");
    assert!(cx.update(|cx| rig.shell.read(cx).menus().is_for_project()));
    assert_eq!(
        words(&mut cx),
        ["Switch project", "Edit project…", "Reveal folder"]
    );
    assert!(cx
        .update(|cx| rig.shell.read(cx).menus().disabled())
        .is_empty());

    // Switch project: the project list of the welcome's setup row, with Open
    // project… in it (the dialog of `⌘O`).
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert!(has(&mut cx, handle, "popover"), "the project list is up");
    assert!(has(&mut cx, handle, row_of(&lulu)));
    assert!(has(&mut cx, handle, row_of(&coco)));
    click(&mut cx, handle, "popover-row-open-folder");
    assert!(
        cx.update(|cx| rig.shell.read(cx).project_dialog().opening()),
        "Open project… is the dialog of ⌘O"
    );
    press(&mut cx, handle, "escape");
    assert!(cx
        .update(|cx| rig.shell.read(cx).project_dialog().draft(cx))
        .is_none());

    // Edit project…: Create project, for a folder no project has.
    click(&mut cx, handle, "strip-project");
    click(&mut cx, handle, ("menu-item", 1_usize));
    let draft = cx
        .update(|cx| rig.shell.read(cx).project_dialog().draft(cx))
        .expect("the dialog is up");
    assert_eq!(
        (draft.title(), draft.confirm()),
        ("Create project", "Create")
    );
    assert_eq!(draft.folders, std::slice::from_ref(&lulu));
    press(&mut cx, handle, "escape");

    // Reveal folder is the menu's third item and the chip's alone (the
    // headless platform cannot reveal a path, so it is not chosen here).
    click(&mut cx, handle, "strip-project");
    let chip_menu = words(&mut cx);
    assert_eq!(
        chip_menu.iter().position(|word| word == "Reveal folder"),
        Some(2),
        "{chip_menu:?}"
    );
    press(&mut cx, handle, "escape");

    // The session's own menu, at its title: no Reveal folder, but Close.
    click(&mut cx, handle, "strip-title");
    let session_menu = words(&mut cx);
    assert!(
        !session_menu.iter().any(|word| word == "Reveal folder"),
        "the folder is the chip's to reveal: {session_menu:?}"
    );
    assert!(
        session_menu.iter().any(|word| word == "Close"),
        "{session_menu:?}"
    );
    press(&mut cx, handle, "escape");

    // After the first message the session is in its project for good: Switch
    // project is disabled, says why, and does nothing; the others work.
    cx.update(|cx| rig.sessions[0].update(cx, |ws, cx| ws.begin_turn("hello", cx)));
    render(&mut cx, handle);
    click(&mut cx, handle, "strip-project");
    assert_eq!(
        words(&mut cx),
        ["Switch project", "Edit project…", "Reveal folder"]
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().disabled()),
        [(
            "Switch project".to_string(),
            "only before the first message".to_string()
        )]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(
        cx.update(|cx| rig.shell.read(cx).menus().is_for_project()),
        "a disabled item leaves the menu up"
    );
    assert!(!has(&mut cx, handle, "popover"), "and opens no list");
}
