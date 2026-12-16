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
#[path = "sidebar/by_time.rs"]
mod by_time;
#[path = "sidebar/collapse.rs"]
mod collapse;
#[path = "sidebar/design_and_parts.rs"]
mod design_and_parts;
#[path = "sidebar/layout.rs"]
mod layout;
#[path = "sidebar/navigation.rs"]
mod navigation;
#[path = "sidebar/panel.rs"]
mod panel;
#[path = "sidebar/renaming.rs"]
mod renaming;
#[path = "sidebar/rows.rs"]
mod rows;
#[path = "sidebar/selection.rs"]
mod selection;
pub(crate) use archived_view::*;
pub(crate) use archiving::*;
pub(crate) use arranging::*;
pub(crate) use by_time::*;
pub(crate) use collapse::*;
pub(crate) use design_and_parts::*;
pub(crate) use layout::*;
pub(crate) use navigation::*;
pub(crate) use panel::*;
pub(crate) use renaming::*;
pub(crate) use rows::*;
pub(crate) use selection::*;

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
    let status = |branch: &str, changed: usize, ahead: usize| agent::worktree::WorktreeStatus {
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
        rig.sessions[1].update(cx, |session_view, cx| {
            session_view.hold_light(LIGHT_AT);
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
    let memory = capability.session_memory();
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
        capability_mcp::McpCapability::shared(),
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
            .flat_map(|session_view| session_view.read(cx).notices.clone())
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

/// Whether a workspace's folder says it is collapsed (closed) or open.
fn folder_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, at: usize) -> String {
    assert_eq!(label_of(cx, handle, ("group-folder", at)), "Folder");
    value_of(cx, handle, ("group-folder", at))
}

/// The ids selected now, in the order they were selected.
fn selected_now(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<String> {
    cx.update(|cx| rig.shell.read(cx).rows().selection().ids().to_vec())
}
