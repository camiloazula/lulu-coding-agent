//! The sidebar (`app.md` §7), headless: its boards (docked, and floating over
//! a narrow window), the window's tick stepping in a background
//! session with nothing else redrawing, Needs you and the fold, the drag that arranges
//! workspaces and what the window keeps of it, the branch of a worktree, and
//! the words of a search marked in their quote.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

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
use lulu_app::views::{Env, SessionView, Shell};
use lulu_app::window_state::{self, WindowState};

use super::boards::{capture, has, value_of};
use super::cards::{click, cmd_click, press, render, shift_click, wait_for};
use super::sessions::{bridge_question, folder, folder_dir, rig, saved, session, Rig};
use super::theme::Part;

#[path = "sidebar/archived_view.rs"]
mod archived_view;
#[path = "sidebar/archiving.rs"]
mod archiving;
#[path = "sidebar/arranging.rs"]
mod arranging;
#[path = "sidebar/boards.rs"]
mod boards;
#[path = "sidebar/layout.rs"]
mod layout;
#[path = "sidebar/panel.rs"]
mod panel;
#[path = "sidebar/renaming.rs"]
mod renaming;
#[path = "sidebar/rows.rs"]
mod rows;
pub(crate) use archived_view::*;
pub(crate) use archiving::*;
pub(crate) use arranging::*;
pub(crate) use boards::*;
pub(crate) use layout::*;
pub(crate) use panel::*;
pub(crate) use renaming::*;
pub(crate) use rows::*;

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
        cx.update(|cx| rig.shell.read(cx).announcements().announced().is_empty()),
        "no card over the board"
    );
    rig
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

/// The titles of the sidebar's rows, in order.
pub(crate) fn titles(cx: &mut HeadlessAppContext, rig: &Rig, count: usize) -> Vec<String> {
    (0..count).map(|at| rig.row(cx, at).0).collect()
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

/// The ask up, if one is: its title and its words.
fn asked(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<(String, String)> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .closing()
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    })
}

/// A window over real memory at `width`, with the rows' keys at hand.
pub(crate) fn real_rig_at(cx: &mut HeadlessAppContext, memory: &Memory, width: f32) -> Rig {
    let rig = open_real_rig(cx, memory, width);
    wait_for(cx, rig.handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 2
                && shell.lists().groups()[0].saved.len() == 3
                && shell.lists().groups()[1].saved.len() >= 2
        })
    });
    rig
}

/// A window over real memory with the sessions `wire` makes.
fn rig_with_env(
    cx: &mut HeadlessAppContext,
    memory: &Memory,
    wire: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> Vec<Entity<SessionView>>,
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
        (0..shell.sessions().count())
            .filter_map(|at| shell.sessions().session(at))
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["By project", "By time", "Archived"]
    );
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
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
/// and a floating sidebar opening on the view.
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
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        View::Time
    );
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
    let view = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).lists().view());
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
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["By project", "By time", "Archived"]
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

    // A view chosen where the sidebar floats opens it, on that view.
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
    assert!(cx.update(|cx| narrow.shell.read(cx).dock().float_open()));
    assert!(has(&mut cx, narrow.handle, "search-new"));
}

/// A window too narrow for the sidebar beside the session, over two sessions.
fn rig_at_width(cx: &mut HeadlessAppContext, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 900., 0, true, None, |window, cx| {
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
    assert!(cx.update(|cx| none.shell.read(cx).sessions().front().is_none()));
    assert_eq!(
        label_of(&mut cx, none.handle, "search-new"),
        "New session in lulu-coding-agent"
    );
}

/// `ctrl-tab` and `ctrl-shift-tab` cycle the open sessions in the order they
/// were last in front, across workspaces, with a chooser while `ctrl` is held.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
    let recent =
        |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).recent_open_sessions());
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
    assert!(cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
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
    assert!(!cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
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
    assert!(cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
    let reached = rig.front(&mut cx);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    render(&mut cx, handle);
    assert!(!cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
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
                .sessions()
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
    assert!(cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn back_and_forward_walk_the_sessions_that_were_in_front(mut cx: HeadlessAppContext) {
    use gpui_kit::{
        Capslock, InputEvent as _, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent,
        MouseMoveEvent, NavigationDirection, PlatformInput,
    };
    use lulu_app::history::Way;
    let rig = rig_of_three(&mut cx, 1440.);
    let handle = rig.handle;
    let can = |cx: &mut HeadlessAppContext, way: Way| {
        cx.update(|cx| rig.shell.read(cx).history().can_go(way))
    };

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
    assert!(!cx.update(|cx| cycle.shell.read(cx).history().is_cycling()));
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
    assert_eq!(cx.update(|cx| closing.shell.read(cx).sessions().count()), 2);
    assert_eq!(closing.front(&mut cx), 0);
    press(&mut cx, handle, "cmd-[");
    assert_eq!(
        cx.update(|cx| closing.shell.read(cx).sessions().front().cloned()),
        Some(closing.sessions[2].clone()),
        "Back lands on the third session, now second"
    );
    press(&mut cx, handle, "cmd-[");
    assert_eq!(closing.front(&mut cx), 0);
    assert!(!cx.update(|cx| closing.shell.read(cx).history().can_go(Way::Back)));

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
    assert!(!cx.update(|cx| front.shell.read(cx).history().can_go(Way::Back)));
    press(&mut cx, handle, "cmd-]");
    assert_eq!(
        cx.update(|cx| front.shell.read(cx).sessions().front().cloned()),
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
        cx.update(|cx| four.shell.read(cx).sessions().front().cloned())
            == Some(four.sessions[at].clone())
    };
    assert!(
        in_front(&mut cx, 0),
        "the history's session, not coco's neighbour"
    );
    assert!(!cx.update(|cx| four.shell.read(cx).history().can_go(Way::Back)));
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

    // Where the sidebar floats they start the strip after the toggle that
    // opens it, as with the sidebar hidden.
    let floating = rig_of_three(&mut cx, 900.);
    let handle = floating.handle;
    let show = bounds_of(&mut cx, handle, "show-sidebar");
    let back = bounds_of(&mut cx, handle, "history-back");
    assert!((back.left().as_f32() - shown).abs() < 0.5, "same place");
    assert!(back.left() >= show.right());
    click(&mut cx, handle, "history-back");
    assert_eq!(floating.front(&mut cx), 2);
}

/// The grouping is kept in `app-state.json` and read back at the next launch;
/// the Archived view is a place to look and is not kept.
pub(crate) fn the_grouping_survives_a_relaunch(mut cx: HeadlessAppContext) {
    use lulu_app::directory::{GroupBy, View};
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        View::Workspaces
    );
    // From the view menu: By time.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        View::Time
    );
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
    assert_eq!(cx.update(|cx| again.read(cx).lists().view()), View::Time);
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
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        View::Workspaces
    );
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
        cx.update(|cx| rig.shell.read(cx).lists().groups()[at].collapsed)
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
    assert!(cx.update(|cx| rig.shell.read(cx).menus().is_open()));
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
pub(crate) fn the_collapse_survives_a_relaunch(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    let (lulu, coco) = (memory.worktree.clone(), memory.repository.clone());
    assert!(cx.update(|cx| rig
        .shell
        .read(cx)
        .lists()
        .groups()
        .iter()
        .all(|group| !group.collapsed)));
    click(&mut cx, handle, ("group", 1_usize));
    assert_eq!(folder_of(&mut cx, handle, 1), "collapsed");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let place = cx.update(|cx| rig.shell.read(cx).lists().groups()[1].path.clone());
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
            .lists()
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
    cx.update(|cx| rig.shell.read(cx).rows().selection().ids().to_vec())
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
            shell.lists().groups()[0].saved.len() == 3 && shell.lists().groups()[1].saved.len() >= 2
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
        cx.update(|cx| rig.shell.read(cx).menus().words()),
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
        cx.update(|cx| rig.shell.read(cx).menus().words())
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
        cx.update(|cx| rig.shell.read(cx).menus().words())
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
        cx.update(|cx| rig.shell.read(cx).menus().words()),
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
    cx.update(|cx| rig.shell.read(cx).menus().words())
}

/// Archive N on real memory: it asks nothing, the rows leave at once, the
/// sessions are marked on disk, an open one closes (the window lands on an
/// empty session of its workspace) and a session in use stays and is counted.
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
            let Some(front) = shell.sessions().front() else {
                return false;
            };
            shell.sessions().count() == 2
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
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 1);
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
                .sessions()
                .front()
                .is_some_and(|front| front.read(cx).current.is_none())
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
}
