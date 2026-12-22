//! The helpers the project checks share: workspaces, the dialog's draft, a live window.

use super::*;

/// The lulu workspace in front and the coco one beside it.
pub(super) fn two_workspaces(cx: &mut HeadlessAppContext, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, lulu, Some("s-run"), None),
            session(window, cx, coco, Some("s-bridge"), None),
        ]
    })
}

pub(super) fn draft(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<Draft> {
    cx.update(|cx| rig.shell.read(cx).project_dialog().draft(cx))
}

pub(super) fn ask(cx: &mut HeadlessAppContext, rig: &Rig, act: Act) {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(act)), cx);
    })
    .unwrap();
    cx.settle();
    render(cx, rig.handle);
}

/// The project of `folder` as the file at `file` has it now.
pub(super) fn on_disk(file: &Path, folder: &Path) -> agent::project::Project {
    let config = agent::config::load_config_files(file, None).unwrap();
    agent::project::Project::find(&config, folder)
}

/// A real window over a config file: real agents, the saver writing that
/// file, the window's first session in `lulu`.
pub(super) struct Live {
    pub(super) shell: gpui_kit::Entity<lulu_app::views::Shell>,
    pub(super) handle: gpui_kit::WindowHandle<gpui_kit::component::Root>,
    pub(super) fleet: lulu_app::fleet::Fleet,
    pub(super) bridge: lulu_app::bridge::Bridge,
}

impl Live {
    pub(super) fn draft(&self, cx: &mut HeadlessAppContext) -> Option<Draft> {
        cx.update(|cx| self.shell.read(cx).project_dialog().draft(cx))
    }

    /// The chooser of the dialog up answered `folder`.
    pub(super) fn choose(&self, cx: &mut HeadlessAppContext, folder: &Path) {
        cx.update_window(self.handle.into(), |_, window, cx| {
            self.shell.update(cx, |shell, cx| {
                let generation = shell.project_dialog().generation().unwrap();
                shell.chosen_project_folder(generation, Some(folder.to_path_buf()), window, cx);
            });
        })
        .unwrap();
        render(cx, self.handle);
    }

    /// What every open session was told of a save.
    pub(super) fn said(&self, cx: &mut HeadlessAppContext) -> usize {
        cx.update(|cx| {
            let shell = self.shell.read(cx);
            (0..shell.sessions().count())
                .filter_map(|at| shell.sessions().session(at))
                .flat_map(|session_view| session_view.read(cx).notices.clone())
                .filter(|notice| notice.starts_with("Saved project"))
                .count()
        })
    }

    pub(super) fn finish(self) {
        let Self { fleet, bridge, .. } = self;
        bridge
            .block_on_for(crate::live::DEADLINE, async move { fleet.shutdown().await })
            .unwrap();
    }
}

/// Open a window over the config `file` (in `store`) with its first session
/// in `lulu`.
pub(super) fn live(cx: &mut HeadlessAppContext, lulu: &Path, store: &Path, file: &Path) -> Live {
    use gpui_kit::AppContext as _;
    use lulu_app::views::{Env, Link, SessionView, Shell};
    use std::sync::Arc;

    let global = agent::config::load_config_files(file, None).unwrap();
    let saver = Arc::new(
        lulu_app::settings::Saver::new(
            global.clone(),
            global,
            agent::config_writer::ConfigWriter::new(file.to_path_buf()),
        )
        .reading(file.to_path_buf()),
    );
    let storage = agent::StorageDirs::at(store);
    let memory_capability = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let fleet = lulu_app::fleet::Fleet::new(
        Arc::clone(&memory_capability),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        storage,
        lulu,
    );
    let bridge = lulu_app::bridge::Bridge::new().unwrap();
    let first = {
        let (fleet, lulu) = (fleet.clone(), lulu.to_path_buf());
        bridge
            .block_on_for(
                crate::live::DEADLINE,
                async move { fleet.start(lulu).await },
            )
            .unwrap()
            .unwrap()
    };
    let memory = fleet.sessions();
    let env = Env {
        fleet: fleet.clone(),
        bridge: bridge.clone(),
        memory: Arc::clone(&memory),
        saver: Arc::clone(&saver),
        state_path: None,
    };
    let link = Link {
        bridge: bridge.clone(),
        op_tx: first.op_tx.clone(),
        memory,
        saver,
    };
    let events = bridge.forward(first.events, |event| event);
    let (folder, facts) = (first.workspace.clone(), first.facts);
    let mut made = None;
    let handle = cx
        .open_window(
            gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(900.)),
            |window, cx| {
                let session_view = cx.new(|cx| {
                    SessionView::new(Some(link), Some(events), facts, folder.clone(), window, cx)
                });
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(
                        Some(env),
                        lulu_app::window_state::WindowState::default(),
                        window,
                        cx,
                    );
                    shell.adopt_first(session_view.clone(), folder, window, cx);
                    shell
                });
                made = Some((shell.clone(), session_view));
                cx.new(|cx| gpui_kit::component::Root::new(shell, window, cx))
            },
        )
        .unwrap();
    let (shell, _first) = made.unwrap();
    Live {
        shell,
        handle,
        fleet,
        bridge,
    }
}

pub(super) fn ask_on(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::WindowHandle<gpui_kit::component::Root>,
    act: Act,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(act)), cx);
    })
    .unwrap();
    cx.settle();
    render(cx, handle);
}

/// The folders of `names` made under a temporary folder, with a store beside
/// them and a config file that has one record: `other`, with its folder.
pub(super) fn parent_with(names: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let parent = tempfile::tempdir().unwrap();
    for name in names.iter().chain(&["other", "store"]) {
        std::fs::create_dir_all(parent.path().join(name)).unwrap();
    }
    let store = dunce::canonicalize(parent.path().join("store")).unwrap();
    let file = store.join("config.yaml");
    let other = dunce::canonicalize(parent.path().join("other")).unwrap();
    std::fs::write(
        &file,
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: 'http://127.0.0.1:9/v1', models: {{}}}}}}\n\
             projects:\n  - name: other\n    folders: ['{}']\n",
            other.display()
        ),
    )
    .unwrap();
    (parent, store, file)
}
