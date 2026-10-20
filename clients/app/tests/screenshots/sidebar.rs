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

/// The sessions of the design board's first workspace: two open (the first
/// in front, the second running), then the saved ones that are not: four
/// today (the newest being renamed), two yesterday, three in the last week
/// (the eight newest are listed) and thirty-three older, so that `Show all`
/// counts forty-two.
/// They are read by the app's own code from timestamps.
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
    saved(&borrowed)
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
    rig.begin(&mut cx, 2, "refactor the bridge");
    rig.play(&mut cx, 2, bridge_question(3));
    let handle = rig.handle;
    render(&mut cx, handle);
    assert!(
        cx.update(|cx| rig.shell.read(cx).announced().is_empty()),
        "no card over the board"
    );

    // The rows: open sessions first, then each day's, newest eight, the rest
    // behind `Show all`.
    let rows: Vec<(String, String)> = (0..12).map(|at| rig.row(&mut cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    assert_eq!(words(0), ("Markdown in the app's own style", "just now"));
    assert_eq!(words(1), ("Explain capabilities/", "running"));
    assert_eq!(words(2), ("Sidebar sessions design", "3m ago"));
    assert_eq!(words(3), ("What files did I just link?", "2h ago"));
    assert_eq!(words(7), ("Revert told to the model", "yesterday"));
    assert_eq!(words(9), ("Image read: the sidebar dots", "3 days ago"));
    assert_eq!(words(10), ("Refactor the bridge", "waiting on you"));
    assert_eq!(words(11), ("What is this project about?", "24 days ago"));
    for (at, heading) in [(0_usize, "TODAY"), (1, "YESTERDAY"), (2, "LAST 7 DAYS")] {
        assert_eq!(
            label_of(&mut cx, handle, ("span", at)),
            heading,
            "{heading}: a heading in hint"
        );
    }
    assert_eq!(
        label_of(&mut cx, handle, ("span", 7_usize)),
        "OLDER",
        "in the coco workspace"
    );
    assert_eq!(
        label_of(&mut cx, handle, ("show-all", 0_usize)),
        "Show all (42)"
    );
    assert!(!has(&mut cx, handle, ("show-all", 1_usize)), "two are few");
    assert!(!has(&mut cx, handle, ("session", 12_usize)), "no more rows");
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
    assert!(has(&mut cx, handle, ("session-rename", 2_usize)));
    assert!(!has(&mut cx, handle, ("session-title", 2_usize)));

    // The pointer is on a saved row; its menu is open on Delete….
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.open_menu_of("s-t1", window, cx));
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
    assert!(!has(&mut cx, rig.handle, "palette-overlay"));
    click(&mut cx, rig.handle, "rail-search");
    assert!(has(&mut cx, rig.handle, "palette-overlay"));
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
    /// Where the memory capability keeps the transcripts and the titles.
    sessions: PathBuf,
    code: Option<Arc<dyn agent::capabilities_core::CodeIntelligence>>,
    state: PathBuf,
    worktree: PathBuf,
    repository: PathBuf,
    _store: tempfile::TempDir,
}

fn memory() -> Memory {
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
        capability_browser::register(),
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

/// A window over real memory at `width`, with the rows' keys at hand.
fn real_rig_at(cx: &mut HeadlessAppContext, memory: &Memory, width: f32) -> Rig {
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    let rig = rig(
        cx,
        width,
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
                && shell.groups()[1].saved.len() >= 2
        })
    });
    rig
}

/// The keyboard goes from the search field to the first row with `⇥`, and
/// `↓` moves down the rows: `downs` of them.
fn tab_to_row(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, downs: usize) {
    press(cx, handle, "cmd-shift-f");
    // The first stop is the workspace's header, the next the first row.
    press(cx, handle, "tab");
    press(cx, handle, "down");
    for _ in 0..downs {
        press(cx, handle, "down");
    }
}

/// The right and top edges of the element `id`.
fn bounds_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| window.find(id).bounds())
        .unwrap()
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
            "Headless screenshot flows",
            "Refactor the bridge",
        ]
    );

    // `⇥` from the search field reaches the first row, `↓` the second, and
    // `F2` edits its title where it stands; `⏎` saves.
    tab_to_row(&mut cx, handle, 1);
    assert!(
        has(&mut cx, handle, ("session-more", 1_usize)),
        "actions show"
    );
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
        ["Rename", "Reveal folder", "Copy session id", "Delete…"]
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
    assert!(
        !memory.sessions.join("w-3.title").exists(),
        "nothing was saved"
    );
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
    assert!(!memory.sessions.join("w-2.title").exists());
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
    assert!(!memory.sessions.join("w-2.title").exists());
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
    assert!(!memory.sessions.join("w-3.json").exists());
    // Nothing brought it back: read the lists again, twice.
    for _ in 0..2 {
        cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
        cx.run_until_parked();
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
        Some((memory.env.clone(), memory.code.clone())),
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

/// The list: the newest eight saved sessions and `Show all (N)`, which lists
/// the rest, `Show fewer` which does not, and what the window wrote of the
/// choice, read back by the next launch; and the rail, which lists the open
/// sessions only.
pub(crate) fn the_list_shows_the_newest_eight_and_all_on_request(mut cx: HeadlessAppContext) {
    // The repository has two sessions open or saved and ten more: twelve.
    let memory = memory_with(10);
    let repository = memory.repository.clone();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "all the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).groups()[1].saved.len() == 12)
    });
    // The worktree's three (one open), then the repository's open session and
    // the newest eight of its eleven others; nothing past them.
    let titles_drawn = |cx: &mut HeadlessAppContext| {
        let mut drawn = Vec::new();
        for at in 0..30_usize {
            if has(cx, handle, ("session", at)) {
                drawn.push(rig.row(cx, at).0);
            }
        }
        drawn
    };
    assert_eq!(titles_drawn(&mut cx).len(), 3 + 1 + 8);
    assert_eq!(
        label_of(&mut cx, handle, ("show-all", 1_usize)),
        "Show all (11)"
    );
    assert!(
        !has(&mut cx, handle, ("show-all", 0_usize)),
        "three are few"
    );
    click(&mut cx, handle, ("show-all", 1_usize));
    assert_eq!(titles_drawn(&mut cx).len(), 3 + 1 + 11);
    assert_eq!(
        label_of(&mut cx, handle, ("show-all", 1_usize)),
        "Show fewer"
    );

    // What the window wrote is what the next launch reads.
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.show_all == [repository.clone()]
    });
    click(&mut cx, handle, ("show-all", 1_usize));
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.show_all.is_empty()
    });
    click(&mut cx, handle, ("show-all", 1_usize));
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.show_all == [repository.clone()]
    });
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
            .any(|group| group.path == repository && group.show_all)
    }));
    assert!(
        has(&mut cx, reopened, ("session", 12_usize)),
        "the next launch lists them all"
    );
}

/// The days of the groups come from what the memory capability saved, read
/// by the app's own code: transcripts dated today, yesterday, three days
/// and three weeks ago are listed under TODAY, YESTERDAY, LAST 7 DAYS and
/// OLDER, in the person's zone.
pub(crate) fn the_groups_are_the_days_the_sessions_were_saved_on(mut cx: HeadlessAppContext) {
    use chrono::Local;
    let memory = memory();
    // Each transcript is dated a whole number of 24 hours before now, so the
    // age it is read at is the same at any hour (a fixed noon was "12h ago"
    // before noon, not "yesterday"). An instant, not a calendar day: the same
    // wall time a day back can fall in a DST gap, where there is none.
    let days_ago = |days: i64| (Local::now() - chrono::TimeDelta::days(days)).to_rfc3339();
    for (id, days) in [("w-2", 1), ("w-1", 3), ("p-1", 21)] {
        let path = memory.sessions.join(format!("{id}.json"));
        let mut file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["timestamp"] = serde_json::Value::String(days_ago(days));
        std::fs::write(&path, file.to_string()).unwrap();
    }
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    // The worktree: w-3 open, then w-2 yesterday and w-1 in the last week;
    // the repository: p-2 open (today), then p-1 older.
    assert_eq!(label_of(&mut cx, handle, ("span", 1_usize)), "YESTERDAY");
    assert_eq!(label_of(&mut cx, handle, ("span", 2_usize)), "LAST 7 DAYS");
    assert_eq!(label_of(&mut cx, handle, ("span", 7_usize)), "OLDER");
    assert!(
        !has(&mut cx, handle, ("span", 0_usize)),
        "nothing saved today"
    );
    assert_eq!(rig.row(&mut cx, 1).1, "yesterday");
    assert_eq!(rig.row(&mut cx, 2).1, "3 days ago");
    assert_eq!(rig.row(&mut cx, 4).1, "21 days ago");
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
    cx.run_until_parked();
    render(&mut cx, rig.handle);
    std::thread::sleep(Duration::from_millis(300));
    cx.run_until_parked();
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
    press(&mut cx, handle, "tab");
    assert!(has(&mut cx, handle, ("group-more", 0_usize)));
    press(&mut cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menu_words()),
        ["New session", "Reveal folder", "Close workspace"]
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

/// The board of the workspace header: the pointer on the second workspace's
/// header, its branch replaced by `…` and its menu open.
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
        });
    });
    let handle = rig.handle;
    render(&mut cx, handle);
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
            "Reveal folder",
            "Copy session id",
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
