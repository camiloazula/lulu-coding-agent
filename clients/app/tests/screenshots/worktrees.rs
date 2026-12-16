//! A session in a worktree (`app.md` §7, §13), headless: its row and strip in
//! a scripted window, then the flows on a real repository and real memory:
//! `⌥⌘N` makes a worktree and starts a session in it, the session is listed
//! under its workspace and not as a workspace of its own, a title renames its
//! branch, archiving or deleting it asks only when the worktree has files not
//! committed, and a saved session whose worktree is gone says so and runs in
//! the workspace's folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::sessions::Tree;
use lulu_app::settings::Saver;
use lulu_app::views::{Env, Shell};

use super::boards::has;
use super::cards::{click, cmd_click, press, render, wait_for};
use super::sessions::{folder, rig, saved, session, Rig};

#[path = "worktrees/removing.rs"]
mod removing;
#[path = "worktrees/starting.rs"]
mod starting;
pub(crate) use removing::*;
pub(crate) use starting::*;

/// The text of the element `id`: its accessible label.
fn label_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<String> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
    })
    .unwrap()
}

/// `git` in `dir`, which must succeed; what it printed.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

// -- a real repository -------------------------------------------------------------

/// A real repository, a store, and the window's environment over them.
pub(crate) struct Fixture {
    pub(crate) env: Env,
    pub(crate) repo: PathBuf,
    _store: tempfile::TempDir,
}

pub(crate) fn fixture(name: &str) -> Fixture {
    let repo = folder(name);
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    let store = tempfile::tempdir().unwrap();
    let capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let memory = capability.session_memory();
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
        &repo,
    );
    Fixture {
        env: Env {
            fleet,
            bridge: Bridge::new().unwrap(),
            memory,
            saver,
            state_path: None,
        },
        repo,
        _store: store,
    }
}

impl Fixture {
    /// Save a session of one exchange in `cwd`, `ago` seconds apart so that
    /// the list is in the order they were saved.
    fn save(&self, id: &str, asked: &str, cwd: &Path) {
        let memory = Arc::clone(&self.env.memory);
        let (id, cwd) = (id.to_string(), cwd.to_string_lossy().into_owned());
        let messages = vec![
            agent::model::Message::user(asked.to_string()),
            agent::model::Message::assistant_text("Done.".to_string()),
        ];
        self.env
            .bridge
            .block_on_for(Duration::from_secs(30), async move {
                // Saved as another process would: nothing is left held.
                let saved = memory.save_transcript(&id, &messages, "fake", &cwd).await;
                memory.let_go_session(&id);
                saved
            })
            .unwrap()
            .unwrap();
        std::thread::sleep(Duration::from_millis(1100));
    }

    /// What the memory capability has for `id`.
    fn meta(&self, id: &str) -> Option<agent::capabilities_core::SessionMeta> {
        let memory = Arc::clone(&self.env.memory);
        let id = id.to_string();
        self.env
            .bridge
            .block_on_for(Duration::from_secs(10), async move {
                memory.session_meta(&id).await
            })
            .unwrap()
    }

    /// A window over the repository with one empty session in it.
    pub(crate) fn window(&self, cx: &mut HeadlessAppContext) -> Rig {
        let repo = self.repo.clone();
        rig(
            cx,
            1440.,
            0,
            true,
            Some(self.env.clone()),
            move |window, app| vec![session(window, app, &repo, None, None)],
        )
    }
}

fn open_count(cx: &mut HeadlessAppContext, rig: &Rig) -> usize {
    cx.update(|cx| rig.shell.read(cx).sessions().count())
}

/// The notices of the open session `at`.
fn notices(cx: &mut HeadlessAppContext, rig: &Rig, at: usize) -> Vec<String> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .sessions()
            .session(at)
            .map(|session_view| session_view.read(cx).notices.clone())
            .unwrap_or_default()
    })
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

// -- the worktree is the unit --------------------------------------------------------

impl Fixture {
    fn tree_exists(&self, name: &str) -> bool {
        agent::worktree::folder_of(&self.repo, name).exists()
    }

    fn branch_exists(&self, name: &str) -> bool {
        !git(&self.repo, &["branch", "--list", &format!("lulu/{name}")]).is_empty()
    }
}
