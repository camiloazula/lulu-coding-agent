//! The sidebar (`app.md` §7), headless: its boards (full, and the rail of
//! state icons under 1180 px), the ring turning on the window's tick and
//! nothing else redrawing, the drag that arranges workspaces and sessions and
//! what the window keeps of it, the unread count of a workspace, the branch
//! of a worktree, and the words of a search marked in their quote.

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
use lulu_app::views::{Env, Shell, Workspace};
use lulu_app::window_state::{self, WindowState};

use super::boards::{capture, has, value_of};
use super::cards::{click, press, render, wait_for};
use super::sessions::{bridge_question, folder, rig, saved, session, Rig};

/// The text of the element `id`: its accessible label.
fn label_of(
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
fn finish_turn(rig: &Rig, cx: &mut HeadlessAppContext, at: usize, prompt: &str) {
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

/// The two boards of the sidebar: the full one at 1440 px
/// ([`design_board`]) and the rail of state icons the window shows under
/// 1180 px, with a count of unread turns on each workspace and the sessions
/// arranged by drag.
pub(crate) fn boards(mut cx: HeadlessAppContext, out: &Path, dark: bool, narrow: bool) {
    if !narrow {
        design_board(cx, out, dark);
        return;
    }
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = states(&mut cx, 1100.);
    // The session that ended last is dragged in front of the one running.
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.move_session(0, "s-2", Some("s-run"), cx);
        });
    });
    render(&mut cx, rig.handle);
    let rows: Vec<(String, String)> = (0..6).map(|at| rig.row(&mut cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    assert_eq!(words(0), ("New session", "now"));
    assert_eq!(words(1), ("Long paste as a chip", "done"), "{rows:?}");
    assert_eq!(words(2), ("Shell card says esc skip", "running"));
    assert_eq!(words(3), ("Chips take syn_* colours", "stopped early"));
    assert_eq!(words(4), ("Refactor the bridge", "waiting on you"));
    assert_eq!(words(5), ("Headless screenshot flows", "done"));
    for at in 0..6_usize {
        assert!(has(&mut cx, rig.handle, ("session-state", at)));
    }
    assert_eq!(
        label_of(&mut cx, rig.handle, ("unread", 0_usize)),
        "2 unread",
        "the lulu workspace: one turn ended done and one stopped early, unseen"
    );
    assert_eq!(
        label_of(&mut cx, rig.handle, ("unread", 1_usize)),
        "2 unread",
        "the coco workspace: two"
    );
    assert_eq!(cx.update(|cx| rig.shell.read(cx).unread_in(0, cx)), 2);
    assert_eq!(cx.update(|cx| rig.shell.read(cx).unread_in(1, cx)), 2);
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

/// The sessions of the design board's first workspace: three open (the first
/// in front, the second running, the third being renamed), then the saved
/// ones that are not: three today, two yesterday, three in the last week,
/// and thirty-four older, so that `Show all` counts forty-two.
fn design_rows() -> Vec<lulu_app::sessions::SessionRow> {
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
    list.extend((1..=34).map(|n| {
        (
            format!("s-o{n}"),
            format!("An older session, number {n}"),
            format!("{}d ago", 7 + n),
        )
    }));
    list.iter()
        .map(|(id, title, when)| lulu_app::sessions::SessionRow {
            id: id.clone(),
            title: title.clone(),
            when: when.clone(),
            age: super::sessions::age_of(when),
        })
        .collect()
}

/// The board of the design "Sessions in the sidebar" (`app.md` §11): the
/// open sessions first (one in front, one running, one being renamed), the
/// saved ones under their days with the newest eight and `Show all (42)`, a
/// row with the pointer on it and its menu open on Delete…, both panel
/// toggles in the window's corners and the review pane's tooltip showing.
#[allow(clippy::too_many_lines, reason = "one board, read top to bottom")]
fn design_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &lulu, Some("s-explain"), None),
            session(window, cx, &lulu, Some("s-sidebar"), None),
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
        });
    });
    rig.begin(&mut cx, 1, "explain capabilities");
    rig.play(
        &mut cx,
        1,
        vec![super::boards::read("c1", super::cards::SHELL_RS)],
    );
    // The window is behind, as it is for the whole board: the system
    // announces the question (a recorded notification), and no card is over
    // the sidebar.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.begin(&mut cx, 3, "refactor the bridge");
    rig.play(&mut cx, 3, bridge_question(3));
    let handle = rig.handle;
    render(&mut cx, handle);
    assert!(
        cx.update(|cx| rig.shell.read(cx).announced().is_empty()),
        "no card over the board"
    );

    // The rows: open sessions first, then each day's, newest eight, the rest
    // behind `Show all`.
    let rows: Vec<(String, String)> = (0..13).map(|at| rig.row(&mut cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    assert_eq!(words(0), ("Markdown in the app's own style", "now"));
    assert_eq!(words(1), ("Explain capabilities/", "running"));
    assert_eq!(words(2), ("Sidebar sessions design", "3m ago"));
    assert_eq!(words(3), ("What files did I just link?", "2h ago"));
    assert_eq!(words(10), ("Capabilities with Groq", "5d ago"));
    assert_eq!(words(11), ("Refactor the bridge", "waiting on you"));
    assert_eq!(words(12), ("What is this project about?", "24d ago"));
    for (at, heading) in [(0_usize, "TODAY"), (1, "YESTERDAY"), (2, "LAST 7 DAYS")] {
        assert_eq!(
            label_of(&mut cx, handle, ("span", at)),
            heading,
            "{heading}: a heading in hint"
        );
    }
    assert_eq!(
        label_of(&mut cx, handle, ("show-all", 0_usize)),
        "Show all (42)"
    );
    assert!(!has(&mut cx, handle, ("show-all", 1_usize)), "two are few");
    assert!(
        has(&mut cx, handle, ("span", 7_usize)),
        "OLDER, in the coco workspace"
    );
    assert!(!has(&mut cx, handle, ("session", 13_usize)), "no more rows");
    assert!(has(&mut cx, handle, "sidebar-toggle"));
    assert!(has(&mut cx, handle, "pane-toggle"));

    // The third open session is being renamed: its title is a field.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.rename_session("s-sidebar", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("session-rename", 2_usize)));
    assert!(!has(&mut cx, handle, ("session-title", 2_usize)));

    // The pointer is on a saved row; its menu is open on Delete….
    let row = cx
        .update_window(handle.into(), |_, window, _| {
            window.find(("session", 3_usize)).bounds()
        })
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        let at = gpui_kit::point(row.right() - px(10. + 180.), row.top() + px(30.));
        rig.shell
            .update(cx, |shell, cx| shell.open_menu_of("s-t1", at, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    press(&mut cx, handle, "up");
    assert!(cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["Rename", "Reveal folder", "Copy session id", "Delete…"]
    );
    // The review pane's toggle shows what it does and its key.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("pane-toggle", cx);
    })
    .unwrap();
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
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
    // state icon is there for the ones that have a state.
    let rows: Vec<(String, String)> = (0..6).map(|at| rig.row(&mut cx, at)).collect();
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
    // A click on a row brings its session to the front.
    assert_eq!(rig.front(&mut cx), 0);
    click(&mut cx, rig.handle, ("session", 4_usize));
    assert_eq!(rig.front(&mut cx), 2, "the waiting session");
    // Looking at the one that ended clears its mark.
    click(&mut cx, rig.handle, ("session", 5_usize));
    assert_eq!(rig.front(&mut cx), 3);
    assert!(
        !has(&mut cx, rig.handle, ("unread", 1_usize)),
        "the coco workspace has nothing left unread: {}",
        label_of(&mut cx, rig.handle, ("unread", 1_usize))
    );
    assert!(has(&mut cx, rig.handle, ("unread", 0_usize)));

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
    assert!(!has(&mut cx, rig.handle, "palette"));
    click(&mut cx, rig.handle, "rail-search");
    assert!(has(&mut cx, rig.handle, "palette"));
    press(&mut cx, rig.handle, "escape");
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

/// The running session's ring turns on the window's tick, 80 ms, once per
/// turn of it; the sidebar is drawn for each step, and nothing else is: not
/// the session in front (counted by its own renders), not while no turn runs,
/// and not while the sidebar is hidden.
pub(crate) fn the_ring_turns(mut cx: HeadlessAppContext) {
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
    let ring = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.sessions[1].read(cx).ring());
    // What the front session was drawn: a draw as the window makes one after
    // a notification, not the refreshing one a test's `render` makes.
    let front = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.sessions[0].read(cx).renders());
    let draw = |cx: &mut HeadlessAppContext| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    };
    let tick = Duration::from_millis(80);

    // Nothing runs: nothing is drawn for a second.
    drawn.set(0);
    cx.advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    draw(&mut cx);
    assert_eq!(
        (ring(&mut cx), drawn.get()),
        (0, 0),
        "an idle window is still"
    );

    // The second session runs in the background: the ring is one eighth
    // further on at each tick, the sidebar is drawn once for each, and the
    // session in front is not drawn again.
    rig.begin(&mut cx, 1, "refactor the bridge");
    draw(&mut cx);
    drawn.set(0);
    let before = front(&mut cx);
    for expected in 1..=3_u32 {
        cx.advance_clock(tick);
        cx.run_until_parked();
        draw(&mut cx);
        assert_eq!(ring(&mut cx), expected, "one step at each tick");
        assert_eq!(
            drawn.get() as u32,
            expected,
            "the sidebar, once at each step"
        );
        assert_eq!(
            front(&mut cx),
            before,
            "the session in front is drawn from its cache"
        );
    }
    // It comes round after one turn of eight steps.
    for _ in 4..=8 {
        cx.advance_clock(tick);
        cx.run_until_parked();
        draw(&mut cx);
    }
    assert_eq!(ring(&mut cx), 0, "eight ticks are one turn");
    // Over the 640 ms of eight ticks the composer's caret blinked once (its
    // own 500 ms timer notifies the editor the session draws): a draw for
    // that, not one for each tick.
    assert!(
        front(&mut cx) <= before + 1,
        "the session in front was drawn {} times for eight ticks",
        front(&mut cx) - before
    );
    let before = front(&mut cx);

    // The session in front is drawn again when it is itself notified.
    cx.update(|cx| rig.sessions[0].update(cx, |_, cx| cx.notify()));
    draw(&mut cx);
    assert_eq!(front(&mut cx), before + 1, "its own notification draws it");

    // With the sidebar hidden nothing draws it for the ring.
    press(&mut cx, rig.handle, "cmd-b");
    assert!(cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
    draw(&mut cx);
    drawn.set(0);
    for _ in 0..3 {
        cx.advance_clock(tick);
        cx.run_until_parked();
        draw(&mut cx);
    }
    assert_eq!(ring(&mut cx), 3, "the session goes on ticking");
    assert_eq!(
        drawn.get(),
        0,
        "and the window around it is not drawn for it"
    );
    press(&mut cx, rig.handle, "cmd-b");

    // The turn ends: the ring stops, and with it everything.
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
    drawn.set(0);
    cx.advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    draw(&mut cx);
    assert_eq!((ring(&mut cx), drawn.get()), (0, 0), "still again");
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
            memory.save_transcript(&id, &messages, "fake", &cwd).await
        })
        .unwrap()
        .unwrap();
}

/// A window over real memory: the sessions saved in a store, two workspaces
/// (a git worktree and a repository) with one scripted session open in each.
struct Memory {
    env: Env,
    code: Option<Arc<dyn agent::capabilities_core::CodeIntelligence>>,
    state: PathBuf,
    worktree: PathBuf,
    repository: PathBuf,
    _store: tempfile::TempDir,
}

fn memory() -> Memory {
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
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        capability,
        capability_mcp::register(),
        capability_browser::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &worktree,
    );
    let state = store.path().join(window_state::FILE);
    Memory {
        env: Env {
            fleet,
            bridge,
            memory,
            saver,
            state_path: Some(state.clone()),
        },
        code: None,
        state,
        worktree,
        repository,
        _store: store,
    }
}

/// The sidebar over real memory: the branch of a worktree, the drag that
/// arranges workspaces and sessions and what the window keeps of it, and a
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
        Some((memory.env.clone(), memory.code.clone())),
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
fn titles(cx: &mut HeadlessAppContext, rig: &Rig, count: usize) -> Vec<String> {
    (0..count).map(|at| rig.row(cx, at).0).collect()
}

/// Dragging a session or a workspace, and what the window keeps. A saved
/// session moves within its group of days; the open ones are above them.
fn arrange(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // The open session of each workspace first, then the saved ones newest
    // first, as the memory capability lists them; the open session that is
    // saved is one row, not two.
    let before = titles(cx, rig, 5);
    assert_eq!(
        before,
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
            "Headless screenshot flows",
            "Refactor the bridge",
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

    // A row dragged onto another of its group goes in front of it.
    drag(cx, ("session", 2), ("session", 1));
    assert_eq!(
        titles(cx, rig, 5),
        [
            "Read the gitdir pointer",
            "Plan the sidebar rail",
            "Count unread turns",
            "Headless screenshot flows",
            "Refactor the bridge",
        ]
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).arranged().to_vec()),
        ["w-3", "w-1", "w-2"],
        "the workspace's order, whole"
    );
    // A saved session dropped among the open ones, or on another
    // workspace's row, stays where it is.
    drag(cx, ("session", 1), ("session", 0));
    assert_eq!(titles(cx, rig, 3)[1], "Plan the sidebar rail");
    drag(cx, ("session", 1), ("session", 4));
    assert_eq!(titles(cx, rig, 3)[1], "Plan the sidebar rail");
    // Dropped on its workspace's header it goes first of its group.
    drag(cx, ("session", 2), ("group", 0));
    assert_eq!(
        titles(cx, rig, 3),
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail"
        ]
    );
    // Dropped on the gap after the last row it goes last, and it can come back.
    drag(cx, ("session", 1), ("session-end", 0));
    assert_eq!(
        titles(cx, rig, 3),
        [
            "Read the gitdir pointer",
            "Plan the sidebar rail",
            "Count unread turns"
        ]
    );
    drag(cx, ("session", 2), ("group", 0));
    assert_eq!(titles(cx, rig, 2)[1], "Count unread turns");
    // The click on the open row still opens its session.
    click(cx, handle, ("session", 0_usize));
    assert_eq!(rig.front(cx), 0, "the open one is in front");

    // A workspace dragged onto another takes its place; the sessions open in
    // them keep their agents and their rows.
    let front = cx.update(|cx| rig.shell.read(cx).front().cloned().unwrap());
    drag(cx, ("group", 1), ("group", 0));
    let names: Vec<_> = cx.update(|cx| {
        rig.shell
            .read(cx)
            .groups()
            .iter()
            .map(lulu_app::directory::Group::name)
            .collect()
    });
    assert_eq!(names, ["coco-sidebar-repo", "lulu-sidebar-wt"]);
    assert_eq!(
        titles(cx, rig, 5),
        [
            "Headless screenshot flows",
            "Refactor the bridge",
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
    click(cx, handle, ("session", 0_usize));
    assert_eq!(
        rig.front(cx),
        1,
        "a click opens the open session its row names, after the move"
    );

    // Kept: the order of the sessions and of the workspaces.
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(cx, handle, &memory.state, |state| {
        state.order == ["w-2", "w-3", "w-1"]
    });
    assert_eq!(
        state.workspaces,
        [memory.repository.clone(), memory.worktree.clone()],
        "the workspaces in their new order"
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
            .map(lulu_app::directory::Group::name)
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
        "arranged as they were left"
    );
}

/// Wait until `path` holds a window state that `ready` accepts, and read it.
fn wait_for_state(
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

/// What a window over real memory shows once its lists are read: the
/// worktree's three sessions (the newest, `w-3`, open) and the repository's
/// two (`p-2` open).
fn real_rig(cx: &mut HeadlessAppContext, memory: &Memory) -> Rig {
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    let rig = rig(
        cx,
        1440.,
        0,
        true,
        Some((memory.env.clone(), memory.code.clone())),
        |window, cx| {
            vec![
                session(window, cx, &worktree, Some("w-3"), None),
                session(window, cx, &repository, Some("p-2"), None),
            ]
        },
    );
    wait_for(cx, rig.handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.groups().len() == 2
                && shell.groups()[0].saved.len() == 3
                && shell.groups()[1].saved.len() == 2
        })
    });
    rig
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
        .inspect(|_| cx.run_until_parked())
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

/// A session's row: its name edited in place (`⏎` on the focused row, or
/// Rename in its menu), saved through `/title`'s own code and read back from
/// the memory capability; `esc` leaves it; Delete… asks once and removes the
/// session; a turn that runs refuses it; Close leaves the session saved.
#[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
pub(crate) fn renaming_and_deleting(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig(&mut cx, &memory);
    let handle = rig.handle;
    assert_eq!(
        titles(&mut cx, &rig, 5),
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
            "Headless screenshot flows",
            "Refactor the bridge",
        ]
    );

    // `⏎` on the focused row edits its title where it stands; `⏎` saves.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("w-2", cx));
    });
    render(&mut cx, handle);
    press(&mut cx, handle, "enter");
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

    // Rename in the menu of a row (a right click), left with `esc`: nothing
    // is saved.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["Rename", "Reveal folder", "Copy session id", "Delete…"]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(has(&mut cx, handle, ("session-rename", 2_usize)));
    cx.update_window(handle.into(), |_, window, cx| window.input("not saved", cx))
        .unwrap();
    press(&mut cx, handle, "escape");
    assert!(!has(&mut cx, handle, ("session-rename", 2_usize)));
    assert_eq!(rig.row(&mut cx, 2).0, "Plan the sidebar rail");
    assert_eq!(
        stored_title(&mut cx, &memory, "w-1").as_deref(),
        Some("Plan the sidebar rail")
    );

    // Delete… asks once, in the TUI's words, and `esc` keeps the session.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(&mut cx, handle, ("menu-item", 3_usize));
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
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("w-1", cx));
    });
    render(&mut cx, handle);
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
            "Count the unread turns",
            "Headless screenshot flows",
            "Refactor the bridge",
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
    assert_eq!(words.last(), Some(&"Delete…"));
    assert!(words.contains(&"Close"), "an open session can be closed");
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    assert_eq!(asked(&mut cx, &rig), None, "nothing is asked");
    let notices = cx.update(|cx| rig.sessions[0].read(cx).notices.clone());
    assert_eq!(
        notices.last().map(String::as_str),
        Some("Session p-2 is in use; finish or cancel the turn first.")
    );
    assert!(stored_title(&mut cx, &memory, "p-2").is_some());

    // Close stops the agent of an idle open session and keeps it saved.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menu_words());
    let close = words.iter().position(|word| *word == "Close").unwrap();
    assert_eq!(words[close + 1], "Delete…", "Close above Delete…");
    click(&mut cx, handle, ("menu-item", close));
    assert_eq!(cx.update(|cx| rig.shell.read(cx).open_count()), 1);
    assert!(
        stored_title(&mut cx, &memory, "w-3").is_some(),
        "the session is still saved"
    );
    wait_for(&mut cx, handle, "its row to stay", |cx| {
        titles(cx, &rig, 3)
            .iter()
            .any(|title| title == "Read the gitdir pointer")
    });

    // A press elsewhere closes the menu, and so does `esc`.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 1_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(cx.update(|cx| rig.shell.read(cx).is_menu_open()));
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).is_menu_open()));
}

/// The list: the newest eight saved sessions and `Show all (N)`, which lists
/// the rest, `Show fewer` which does not, kept per workspace between
/// launches; and the rail, which lists the open sessions only.
pub(crate) fn the_list_shows_the_newest_eight_and_all_on_request(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
    let many: Vec<(String, String, String)> = (1..=12)
        .map(|n| {
            (
                format!("s-{n}"),
                format!("Session {n}"),
                format!("{n}h ago"),
            )
        })
        .collect();
    let rows: Vec<(&str, &str, &str)> = many
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, None, None)]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, saved(&rows), None);
        });
    });
    render(&mut cx, rig.handle);
    let handle = rig.handle;
    // The empty session, then the newest eight; nothing past them.
    assert_eq!(rig.row(&mut cx, 8).0, "Session 8");
    let mut drawn = Vec::new();
    for at in 0..14_usize {
        if has(&mut cx, handle, ("session", at)) {
            drawn.push(rig.row(&mut cx, at).0);
        }
    }
    assert!(!drawn.contains(&"Session 9".to_string()), "{drawn:?}");
    assert_eq!(
        label_of(&mut cx, handle, ("show-all", 0_usize)),
        "Show all (12)"
    );
    click(&mut cx, handle, ("show-all", 0_usize));
    assert_eq!(rig.row(&mut cx, 12).0, "Session 12");
    assert_eq!(
        label_of(&mut cx, handle, ("show-all", 0_usize)),
        "Show fewer"
    );
    // Search reaches every session either way (it matches titles at once).
    click(&mut cx, handle, ("show-all", 0_usize));
    assert_ne!(rig.row(&mut cx, 9).0, "Session 9");

    // Kept per workspace: the next launch lists them all again.
    click(&mut cx, handle, ("show-all", 0_usize));
    let kept = WindowState {
        show_all: vec![lulu.clone()],
        workspaces: vec![lulu.clone()],
        ..WindowState::default()
    };
    let mut again = None;
    let reopened = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &lulu, None, None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, kept.clone(), window, cx);
                shell.hold_clock_still();
                shell.set_saved(&lulu, saved(&rows), None);
                shell.adopt(first, lulu.clone(), window, cx);
                shell
            });
            again = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, reopened);
    assert!(cx.update(|cx| again.unwrap().read(cx).groups()[0].show_all));
    assert!(has(&mut cx, reopened, ("session", 12_usize)));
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
    assert_eq!(label_of(&mut cx, handle, "pane-toggle"), "Show review pane");
    click(&mut cx, handle, "sidebar-toggle");
    assert!(cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));
    assert!(!has(&mut cx, handle, "sidebar-toggle"));
    assert_eq!(label_of(&mut cx, handle, "show-sidebar"), "Show sidebar");
    click(&mut cx, handle, "show-sidebar");
    assert!(!cx.update(|cx| rig.shell.read(cx).sidebar_hidden()));

    // The pane opens on the toggle, and the toggle then hides it.
    assert!(!cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    click(&mut cx, handle, "pane-toggle");
    assert!(cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    assert_eq!(label_of(&mut cx, handle, "pane-toggle"), "Hide review pane");
    click(&mut cx, handle, "pane-toggle");
    assert!(!cx.update(|cx| rig.sessions[0].read(cx).pane_open()));

    // The rail has the saved sessions out of sight: its rows are the open
    // ones.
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
