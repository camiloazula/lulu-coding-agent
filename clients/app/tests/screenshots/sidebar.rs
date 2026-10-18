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

/// The two boards of the sidebar: the full one at 1440 px, with a count of
/// unread turns on each workspace and the sessions arranged by drag, and the
/// rail of state icons the window shows under 1180 px.
pub(crate) fn boards(mut cx: HeadlessAppContext, out: &Path, dark: bool, narrow: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = states(&mut cx, if narrow { 1100. } else { 1440. });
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
    let _ = std::fs::remove_dir_all(dir.join(".git"));
    std::fs::write(dir.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    dir
}

/// A repository on `branch`.
fn repository(name: &str, branch: &str) -> PathBuf {
    let dir = folder(name);
    let _ = std::fs::remove_file(dir.join(".git"));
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

/// Dragging a session or a workspace, and what the window keeps.
fn arrange(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // Newest first, as the memory capability lists them; the open session
    // that is saved is one row, not two.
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

    // A row dragged onto another goes in front of it.
    drag(cx, ("session", 2), ("session", 0));
    assert_eq!(
        titles(cx, rig, 5),
        [
            "Plan the sidebar rail",
            "Read the gitdir pointer",
            "Count unread turns",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).arranged().to_vec()),
        ["w-1", "w-3", "w-2"],
        "the workspace's order, whole"
    );
    // A session dropped on another workspace's row stays where it is.
    drag(cx, ("session", 0), ("session", 4));
    assert_eq!(titles(cx, rig, 5)[0], "Plan the sidebar rail");
    // Dropped on its workspace's header it goes first.
    drag(cx, ("session", 2), ("group", 0));
    assert_eq!(
        titles(cx, rig, 3),
        [
            "Count unread turns",
            "Plan the sidebar rail",
            "Read the gitdir pointer"
        ]
    );
    // Dropped on the gap after the last row it goes last, and it can come back.
    drag(cx, ("session", 0), ("session-end", 0));
    assert_eq!(
        titles(cx, rig, 3),
        [
            "Plan the sidebar rail",
            "Read the gitdir pointer",
            "Count unread turns"
        ]
    );
    drag(cx, ("session", 2), ("group", 0));
    assert_eq!(titles(cx, rig, 1), ["Count unread turns"]);
    // The click on a row still opens its session, wherever it was dragged.
    click(cx, handle, ("session", 2_usize));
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
            "Refactor the bridge",
            "Headless screenshot flows",
            "Count unread turns",
            "Plan the sidebar rail",
            "Read the gitdir pointer",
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

    // Kept: the order of the sessions and of the workspaces.
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(cx, handle, &memory.state, |state| {
        state.order == ["w-2", "w-1", "w-3"]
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
            "Count unread turns",
            "Plan the sidebar rail",
            "Read the gitdir pointer"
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
