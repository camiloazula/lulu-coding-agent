//! Projects in the window (`app.md` §7, §9.20, `docs/design/projects.md`),
//! headless: the Create project / Edit project dialog's board, and the acts
//! that reach it through the dispatcher, on scripted sessions.

use crate::Settle as _;
use std::path::{Path, PathBuf};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::HeadlessAppContext;
use lulu_app::keymap::{Act, Do};
use lulu_app::project_dialog::Draft;

use super::boards::{capture, has};
use super::cards::{click, press, render};
use super::sessions::{folder, rig, session, Rig};
use super::sidebar::notices_of;

/// The lulu workspace in front and the coco one beside it.
fn two_workspaces(cx: &mut HeadlessAppContext, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, lulu, Some("s-run"), None),
            session(window, cx, coco, Some("s-bridge"), None),
        ]
    })
}

fn draft(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<Draft> {
    cx.update(|cx| rig.shell.read(cx).project_dialog().draft(cx))
}

fn ask(cx: &mut HeadlessAppContext, rig: &Rig, act: Act) {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(act)), cx);
    })
    .unwrap();
    cx.settle();
    render(cx, rig.handle);
}

/// The dialog's board: the lulu workspace named by its project in the
/// sidebar, and Edit project over it with the name and two folders, the
/// first marked `primary`, the second with its remove button.
pub(crate) fn dialog_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, &lulu, &coco);
    // Paths under the held clock's home, so the board reads the same on
    // every machine.
    let home = Path::new(lulu_app::clock::STILL_HOME).join("Development");
    let shown = Draft {
        editing: true,
        name: "lulu".to_string(),
        folders: vec![home.join("lulu-coding-agent"), home.join("milo-guards")],
        ..Draft::default()
    };
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_project_name(&lulu, "lulu");
            shell.open_project_dialog(shown, window, cx);
        });
    })
    .unwrap();
    cx.settle();
    render(&mut cx, rig.handle);
    for part in [
        "project-dialog",
        "project-name",
        "project-primary",
        "project-add",
        "project-cancel",
        "project-save",
    ] {
        assert!(has(&mut cx, rig.handle, part), "{part} is drawn");
    }
    capture(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-project-dialog", dark),
    );
}

/// The Open project board: `⌘O`'s dialog before a folder is chosen, over two
/// workspaces: Main folder with nothing yet and Choose… (it has the keyboard),
/// Other folders with Add folder… off, an empty Name, and Open off.
pub(crate) fn open_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, &lulu, &coco);
    ask(&mut cx, &rig, Act::OpenWorkspace);
    for part in [
        "project-dialog",
        "project-main-empty",
        "project-choose",
        "project-folders",
        "project-add",
        "project-name",
        "project-cancel",
        "project-save",
    ] {
        assert!(has(&mut cx, rig.handle, part), "{part} is drawn");
    }
    assert!(!has(&mut cx, rig.handle, "project-main-folder"));
    capture(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-project-open", dark),
    );
}

/// `⌘O` and the sidebar's Open project… show the dialog and nothing else: no
/// platform chooser comes up over it, Open is off until a main folder is
/// chosen, and Choose… has the keyboard, so `⌘O`, `enter`, a folder picked
/// and `enter` is the quick path. With the dialog up `⌘O` is Choose….
pub(crate) fn open_project_shows_the_dialog_before_any_chooser(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, &lulu, &coco);
    let choosing = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| rig.shell.read(cx).project_dialog().choosing())
    };
    let on_choose = |cx: &mut HeadlessAppContext| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.shell.read(cx).project_dialog().choose_focused(window)
        })
        .unwrap()
    };

    press(&mut cx, rig.handle, "cmd-o");
    let empty = draft(&mut cx, &rig).expect("⌘O shows the dialog");
    assert_eq!((empty.title(), empty.confirm()), ("Open project", "Open"));
    assert!(empty.folders.is_empty());
    assert!(!empty.can_confirm(), "Open is off with no main folder");
    assert!(!choosing(&mut cx), "no chooser came up with it");
    assert!(on_choose(&mut cx), "Choose… has the keyboard");
    for part in ["project-main-empty", "project-choose", "project-add"] {
        assert!(has(&mut cx, rig.handle, part), "{part} is drawn");
    }

    // `esc` on Choose… cancels, as it does on the name.
    press(&mut cx, rig.handle, "escape");
    assert_eq!(draft(&mut cx, &rig), None, "esc cancels");
    press(&mut cx, rig.handle, "cmd-o");
    assert!(on_choose(&mut cx));

    // Open off: a press on it, and `enter` over the name, open nothing.
    click(&mut cx, rig.handle, "project-save");
    assert_eq!(draft(&mut cx, &rig).unwrap().error, None);

    // `enter` on Choose… asks for the chooser, and the folder chosen is the
    // main one: the name has the keyboard, and Open is on.
    press(&mut cx, rig.handle, "enter");
    assert!(choosing(&mut cx));
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            let generation = shell.project_dialog().generation().unwrap();
            shell.chosen_project_folder(generation, Some(coco.clone()), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, rig.handle);
    let chosen = draft(&mut cx, &rig).unwrap();
    assert_eq!(chosen.folders, std::slice::from_ref(&coco));
    assert!(chosen.can_confirm() && !chosen.writes_record());
    assert!(!choosing(&mut cx));
    assert!(has(&mut cx, rig.handle, "project-main-folder"));
    assert!(!has(&mut cx, rig.handle, "project-main-empty"));
    assert!(
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.shell.read(cx).project_dialog().name_focused(window, cx)
        })
        .unwrap(),
        "the name has the keyboard: enter opens"
    );

    // With the dialog up `⌘O` is Choose…, and a chooser that is up is not
    // asked for twice.
    press(&mut cx, rig.handle, "cmd-o");
    assert!(choosing(&mut cx));
    press(&mut cx, rig.handle, "cmd-o");
    assert!(choosing(&mut cx));
    assert!(
        draft(&mut cx, &rig).is_some(),
        "the same dialog, not a new one"
    );

    // Escape leaves nothing up.
    press(&mut cx, rig.handle, "escape");
    assert_eq!(draft(&mut cx, &rig), None);
}

/// Create project and Edit project reach the dialog through the dispatcher;
/// `esc` cancels; a refusal is said in the dialog in the SDK's words and
/// keeps it up; a save closes it, names the workspace and tells the session
/// in front.
pub(crate) fn the_acts_reach_the_dialog(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = two_workspaces(&mut cx, &lulu, &coco);

    // One overlay at a time: Create project over Settings closes the sheet,
    // and the dialog's name field has the keyboard.
    let dir = tempfile::tempdir().unwrap();
    let (backend, _saver) = super::settings::backend(&super::settings::board_config(), dir.path());
    let opened = cx.update(|cx| {
        lulu_app::views::settings::open_with(
            backend,
            lulu_app::views::settings::Show {
                section: None,
                place: lulu_app::views::settings::Place::Top,
            },
            cx,
        )
    });
    assert!(opened.is_some(), "Settings opens on the window");
    render(&mut cx, rig.handle);
    assert!(
        cx.update(|cx| rig.shell.read(cx).sheet_open()),
        "Settings is up"
    );
    // The sheet is modal: the window's chords and menu items do not reach
    // the shell under it, so the dialog is asked for as the shell's own act.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(Act::CreateProject, window, cx);
        });
    })
    .unwrap();
    cx.settle();
    render(&mut cx, rig.handle);
    assert!(
        !cx.update(|cx| rig.shell.read(cx).sheet_open()),
        "the sheet gave way"
    );
    let focused = cx
        .update_window(rig.handle.into(), |_, window, cx| {
            rig.shell.read(cx).project_dialog().name_focused(window, cx)
        })
        .unwrap();
    assert!(focused, "the name has the keyboard");
    // A chooser that answers for a dialog since closed adds nothing to the
    // one up now.
    let stale = cx
        .update(|cx| rig.shell.read(cx).project_dialog().generation())
        .unwrap();
    press(&mut cx, rig.handle, "escape");
    ask(&mut cx, &rig, Act::CreateProject);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.chosen_project_folder(stale, Some(coco.clone()), window, cx);
        });
    })
    .unwrap();
    let empty = draft(&mut cx, &rig).expect("Create project is up");
    assert_eq!(empty.title(), "Create project");
    assert!(empty.folders.is_empty(), "Add folder… picks the primary");
    assert!(has(&mut cx, rig.handle, "project-dialog"));
    press(&mut cx, rig.handle, "escape");
    assert_eq!(draft(&mut cx, &rig), None, "esc cancels");

    // The workspace in front has no project: Edit project creates one with
    // its folder as the primary.
    ask(&mut cx, &rig, Act::EditProject);
    let new = draft(&mut cx, &rig).expect("Edit project is up");
    assert_eq!((new.title(), new.confirm()), ("Create project", "Create"));
    assert_eq!(new.folders, std::slice::from_ref(&lulu));
    assert_eq!(new.name, "lulu-coding-agent", "named after the folder");

    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.add_project_folder(coco.clone(), window, cx);
            shell.add_project_folder(PathBuf::from("relative/folder"), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, rig.handle);
    assert_eq!(draft(&mut cx, &rig).unwrap().folders.len(), 3);
    click(&mut cx, rig.handle, "project-save");
    assert_eq!(
        draft(&mut cx, &rig).unwrap().error.as_deref(),
        Some("The project is not saved: relative/folder is not an absolute path."),
        "refused in the SDK's words"
    );
    assert!(has(&mut cx, rig.handle, "project-error"));
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.remove_project_folder(2, cx));
    });
    render(&mut cx, rig.handle);
    assert_eq!(draft(&mut cx, &rig).unwrap().folders, [lulu.clone(), coco]);

    // The field holds the folder's name, selected: typing replaces it.
    cx.update_window(rig.handle.into(), |_, window, cx| window.input("lulu", cx))
        .unwrap();
    click(&mut cx, rig.handle, "project-save");
    assert_eq!(draft(&mut cx, &rig), None, "saved and gone");
    let name = cx.update(|cx| {
        let shell = rig.shell.read(cx);
        shell.lists().groups()[0].name.clone()
    });
    assert_eq!(name, "lulu", "the workspace is named by its project");
    assert_eq!(
        notices_of(&mut cx, &rig, 0).last().map(String::as_str),
        Some("Saved project \"lulu\". Its folders apply to new sessions.")
    );
}

/// The project of `folder` as the file at `file` has it now.
fn on_disk(file: &Path, folder: &Path) -> agent::project::Project {
    let config = agent::config::load_config_files(file, None).unwrap();
    agent::project::Project::find(&config, folder)
}

/// A real window over a config file: real agents, the saver writing that
/// file, the window's first session in `lulu`.
struct Live {
    shell: gpui_kit::Entity<lulu_app::views::Shell>,
    handle: gpui_kit::WindowHandle<gpui_kit::component::Root>,
    fleet: lulu_app::fleet::Fleet,
    bridge: lulu_app::bridge::Bridge,
}

impl Live {
    fn draft(&self, cx: &mut HeadlessAppContext) -> Option<Draft> {
        cx.update(|cx| self.shell.read(cx).project_dialog().draft(cx))
    }

    /// The chooser of the dialog up answered `folder`.
    fn choose(&self, cx: &mut HeadlessAppContext, folder: &Path) {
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
    fn said(&self, cx: &mut HeadlessAppContext) -> usize {
        cx.update(|cx| {
            let shell = self.shell.read(cx);
            (0..shell.sessions().count())
                .filter_map(|at| shell.sessions().session(at))
                .flat_map(|ws| ws.read(cx).notices.clone())
                .filter(|notice| notice.starts_with("Saved project"))
                .count()
        })
    }

    fn finish(self) {
        let Self { fleet, bridge, .. } = self;
        bridge
            .block_on_for(super::live::DEADLINE, async move { fleet.shutdown().await })
            .unwrap();
    }
}

/// Open a window over the config `file` (in `store`) with its first session
/// in `lulu`.
fn live(cx: &mut HeadlessAppContext, lulu: &Path, store: &Path, file: &Path) -> Live {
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
        capability_mcp::register(),
        Arc::clone(&saver),
        storage,
        lulu,
    );
    let bridge = lulu_app::bridge::Bridge::new().unwrap();
    let first = {
        let (fleet, lulu) = (fleet.clone(), lulu.to_path_buf());
        bridge
            .block_on_for(
                super::live::DEADLINE,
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
                let ws = cx.new(|cx| {
                    SessionView::new(Some(link), Some(events), facts, folder.clone(), window, cx)
                });
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(
                        Some(env),
                        lulu_app::window_state::WindowState::default(),
                        window,
                        cx,
                    );
                    shell.adopt_first(ws.clone(), folder, window, cx);
                    shell
                });
                made = Some((shell.clone(), ws));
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

/// What the steps of [`a_save_reaches_the_file_the_sidebar_and_new_agents`]
/// share: the window over the config file, the folders and the file.
struct ProjectSave {
    cx: HeadlessAppContext,
    live: Live,
    /// The folder the others are made in, kept for the steps.
    _parent: tempfile::TempDir,
    lulu: PathBuf,
    guards: PathBuf,
    other: PathBuf,
    /// The config file the saver writes.
    file: PathBuf,
    /// What the start says of the entry the SDK skips.
    skipped: &'static str,
}

impl ProjectSave {
    /// The folders, a config with one project and one entry the SDK skips,
    /// what the start says of it, and a real window over the file.
    fn open(mut cx: HeadlessAppContext) -> Self {
        let parent = tempfile::tempdir().unwrap();
        for name in ["lulu", "guards", "other", "store"] {
            std::fs::create_dir_all(parent.path().join(name)).unwrap();
        }
        let at = |name: &str| parent.path().join(name).canonicalize().unwrap();
        let (lulu, guards, other, store) = (at("lulu"), at("guards"), at("other"), at("store"));
        let file = store.join("config.yaml");
        std::fs::write(
            &file,
            format!(
                "model: {{provider: openai, id: fake}}\n\
                 providers: {{openai: {{base_url: 'http://127.0.0.1:9/v1', models: {{}}}}}}\n\
                 projects:\n  - name: other\n    folders: ['{}']\n  - name: ''\n    folders: ['{}']\n",
                other.display(),
                guards.display()
            ),
        )
        .unwrap();
        let global = agent::config::load_config_files(&file, None).unwrap();
        let skipped = "Project number 2 in your config is skipped: it has no name.";
        assert_eq!(
            lulu_app::boot::start_notices(agent::start_notices::StartFacts {
                folder: lulu.clone(),
                merged: global.clone(),
                global,
                key_notices: Vec::new(),
                export_notice: None,
            }),
            [skipped],
            "what the start says of it"
        );
        let live = live(&mut cx, &lulu, &store, &file);
        Self {
            cx,
            live,
            _parent: parent,
            lulu,
            guards,
            other,
            file,
            skipped,
        }
    }

    /// Create project: the primary first, then a source, and a name typed on.
    fn create_project(&mut self) {
        let (cx, live) = (&mut self.cx, &self.live);
        let (shell, handle, fleet, bridge) = (&live.shell, live.handle, &live.fleet, &live.bridge);
        ask_on(cx, handle, Act::CreateProject);
        live.choose(cx, &self.lulu);
        live.choose(cx, &self.guards);
        cx.update_window(handle.into(), |_, window, cx| window.input("-app", cx))
            .unwrap();
        let name = live.draft(cx).unwrap().name;
        assert_ne!(name, "lulu", "typed on");
        click(cx, handle, "project-save");
        super::cards::wait_for(cx, handle, "the save", |cx| live.draft(cx).is_none());
        let saved = on_disk(&self.file, &self.lulu);
        assert!(saved.defined, "the file holds the record");
        assert_eq!(
            (saved.name.as_str(), saved.folders.len()),
            (name.as_str(), 2)
        );
        assert_eq!(
            cx.update(|cx| shell.read(cx).lists().groups()[0].name.clone()),
            name,
            "the workspace is named by its project"
        );
        assert_eq!(live.said(cx), 1, "the folders changed");
        assert_eq!(
            fleet.sources(&self.lulu),
            [self.lulu.clone(), self.guards.clone()]
        );
        let started = {
            let (fleet, lulu) = (fleet.clone(), self.lulu.clone());
            bridge
                .block_on_for(
                    super::live::DEADLINE,
                    async move { fleet.start(lulu).await },
                )
                .unwrap()
                .unwrap()
        };
        assert!(
            !started.notices.iter().any(|notice| notice == self.skipped),
            "the skipped entry is not said again"
        );
    }

    /// Add folder… on another record's primary edits that record; saved with
    /// its folders as they were it says nothing of new sessions, and its
    /// primary, not in the sidebar, is opened.
    fn add_folder_on_another_records_primary(&mut self) {
        let (cx, live) = (&mut self.cx, &self.live);
        let (shell, handle) = (&live.shell, live.handle);
        ask_on(cx, handle, Act::CreateProject);
        live.choose(cx, &self.other);
        let found = live.draft(cx).unwrap();
        assert!(found.editing, "the record of that primary");
        assert_eq!(found.name, "other");
        click(cx, handle, "project-save");
        // Its session in front, too: the next save's notice goes to the session
        // in front, and one that repeats the last notice a session holds is not
        // said twice, so the count below would miss it on the first session.
        super::cards::wait_for(cx, handle, "the other workspace", |cx| {
            live.draft(cx).is_none()
                && cx.update(|cx| {
                    let shell = shell.read(cx);
                    lulu_app::directory::position(shell.lists().groups(), &self.other).is_some()
                        && shell
                            .sessions()
                            .front()
                            .is_some_and(|ws| ws.read(cx).folder() == self.other)
                })
        });
        assert_eq!(live.said(cx), 1, "the same folders say nothing");
        assert!(
            on_disk(&self.file, &self.other).defined,
            "still the user's record"
        );
        assert!(
            on_disk(&self.file, &self.lulu).defined,
            "and the first one too"
        );
    }

    /// Edit project on the first header: its record; a folder off, saved.
    fn edit_project_on_the_first_header(&mut self) {
        let (cx, live) = (&mut self.cx, &self.live);
        let (shell, handle, fleet) = (&live.shell, live.handle, &live.fleet);
        cx.update_window(handle.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.edit_project(0, window, cx));
        })
        .unwrap();
        render(cx, handle);
        let editing = live.draft(cx).unwrap();
        assert!(editing.editing);
        assert_eq!(editing.folders, [self.lulu.clone(), self.guards.clone()]);
        cx.update(|cx| shell.update(cx, |shell, cx| shell.remove_project_folder(1, cx)));
        click(cx, handle, "project-save");
        super::cards::wait_for(cx, handle, "the edit", |cx| live.draft(cx).is_none());
        assert_eq!(
            on_disk(&self.file, &self.lulu).folders,
            std::slice::from_ref(&self.lulu)
        );
        assert_eq!(fleet.sources(&self.lulu), std::slice::from_ref(&self.lulu));
        assert_eq!(live.said(cx), 2);
    }
}

/// The save on a real window: real agents over a config file in a temporary
/// folder, the saver writing that file, with one project and one entry the
/// SDK skips. Create project writes the file, renames the workspace and
/// gives new agents both folders; Add folder… on another record's primary
/// edits that record, whose primary, not in the sidebar, is opened; Edit
/// project on the header takes a folder off again. (The app's start, which
/// says the skipped entry once, is `boot`'s, which a process runs once: the
/// live turn's. `boot::start_notices` has the unit test.)
pub(crate) fn a_save_reaches_the_file_the_sidebar_and_new_agents(cx: HeadlessAppContext) {
    let mut save = ProjectSave::open(cx);
    save.create_project();
    save.add_folder_on_another_records_primary();
    save.edit_project_on_the_first_header();
    save.live.finish();
}

fn ask_on(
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
fn parent_with(names: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let parent = tempfile::tempdir().unwrap();
    for name in names.iter().chain(&["other", "store"]) {
        std::fs::create_dir_all(parent.path().join(name)).unwrap();
    }
    let store = parent.path().join("store").canonicalize().unwrap();
    let file = store.join("config.yaml");
    let other = parent.path().join("other").canonicalize().unwrap();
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

/// Open project (`⌘O`, the sidebar's button) is the Create / Edit project
/// dialog with only the primary required, on a real window and a real config
/// file. Three ways out of it: a folder picked and Open pressed with nothing
/// else changed opens it as an implicit project and writes nothing; a folder
/// added or a name given writes the record, and the sidebar names the
/// workspace by it; a primary that has a record opens the dialog filled in,
/// and opened as it is writes nothing either.
pub(crate) fn open_project_writes_a_record_only_when_one_is_asked_for(mut cx: HeadlessAppContext) {
    let (parent, store, file) = parent_with(&["lulu", "plain", "named", "extra"]);
    let at = |name: &str| parent.path().join(name).canonicalize().unwrap();
    let (lulu, plain, named, extra, other) = (
        at("lulu"),
        at("plain"),
        at("named"),
        at("extra"),
        at("other"),
    );
    let live = live(&mut cx, &lulu, &store, &file);
    let handle = live.handle;
    let bytes = || std::fs::read_to_string(&file).unwrap();
    let front = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            live.shell
                .read(cx)
                .sessions()
                .front()
                .map(|ws| ws.read(cx).folder().to_path_buf())
        })
    };
    let before = bytes();

    // The dialog is Open project, and no chooser came up with it: the main
    // folder is Choose…, Open waits for it.
    ask_on(&mut cx, handle, Act::OpenWorkspace);
    let asked = live.draft(&mut cx).expect("Open project is up");
    assert_eq!((asked.title(), asked.confirm()), ("Open project", "Open"));
    assert!(asked.folders.is_empty() && !asked.editing && !asked.can_confirm());
    assert!(cx.update(|cx| live.shell.read(cx).project_dialog().opening()));
    assert!(!cx.update(|cx| live.shell.read(cx).project_dialog().choosing()));
    click(&mut cx, handle, "project-save");
    assert_eq!(
        live.draft(&mut cx).unwrap().error,
        None,
        "Open is off: nothing was pressed"
    );
    // `enter` is Choose… on a dialog with no folder, and `⌘O` is Choose… on
    // one that is up.
    press(&mut cx, handle, "enter");
    assert!(cx.update(|cx| live.shell.read(cx).project_dialog().choosing()));
    live.choose(&mut cx, &lulu);
    assert!(
        cx.update_window(handle.into(), |_, window, cx| {
            live.shell
                .read(cx)
                .project_dialog()
                .name_focused(window, cx)
        })
        .unwrap(),
        "the name has the keyboard: enter opens"
    );
    ask_on(&mut cx, handle, Act::OpenWorkspace);
    assert!(
        cx.update(|cx| live.shell.read(cx).project_dialog().choosing()),
        "⌘O on the dialog asks for the main folder"
    );
    live.choose(&mut cx, &plain);
    assert_eq!(
        live.draft(&mut cx).unwrap().folders,
        std::slice::from_ref(&plain),
        "a second main folder replaces the first"
    );

    // A folder and Open, nothing else: an implicit project, no config write.
    let picked = live.draft(&mut cx).unwrap();
    assert_eq!(picked.folders, std::slice::from_ref(&plain));
    assert!(!picked.writes_record(), "as today: the folder alone");
    click(&mut cx, handle, "project-save");
    super::cards::wait_for(&mut cx, handle, "the folder opened", |cx| {
        live.draft(cx).is_none() && front(cx).as_deref() == Some(plain.as_path())
    });
    assert_eq!(bytes(), before, "no config was written");
    assert!(!on_disk(&file, &plain).defined, "an implicit project");
    assert_eq!(
        cx.update(|cx| lulu_app::directory::position(live.shell.read(cx).lists().groups(), &plain)),
        Some(1),
        "in the sidebar"
    );

    // A folder added: the record is written, the workspace named by it.
    ask_on(&mut cx, handle, Act::OpenWorkspace);
    live.choose(&mut cx, &named);
    live.choose(&mut cx, &extra);
    let two = live.draft(&mut cx).unwrap();
    assert_eq!(two.folders, [named.clone(), extra.clone()]);
    assert!(two.writes_record());
    click(&mut cx, handle, "project-save");
    super::cards::wait_for(&mut cx, handle, "the record saved and opened", |cx| {
        live.draft(cx).is_none() && front(cx).as_deref() == Some(named.as_path())
    });
    let saved = on_disk(&file, &named);
    assert!(saved.defined, "the file holds the record");
    assert_eq!(saved.folders, [named.clone(), extra.clone()]);
    assert_eq!(
        cx.update(|cx| {
            let shell = live.shell.read(cx);
            let at = lulu_app::directory::position(shell.lists().groups(), &named).unwrap();
            shell.lists().groups()[at].name.clone()
        }),
        saved.name,
        "the sidebar names it by its project"
    );
    assert_eq!(live.fleet.sources(&named), [named.clone(), extra]);

    // A name given, one folder: the record is written too.
    let alone = at("lulu");
    ask_on(&mut cx, handle, Act::OpenWorkspace);
    live.choose(&mut cx, &alone);
    cx.update_window(handle.into(), |_, window, cx| window.input("-named", cx))
        .unwrap();
    assert!(live.draft(&mut cx).unwrap().writes_record(), "named");
    click(&mut cx, handle, "project-save");
    super::cards::wait_for(&mut cx, handle, "the named record", |cx| {
        live.draft(cx).is_none()
    });
    assert!(on_disk(&file, &alone).defined);

    // The primary has a record: the dialog is filled in, and opened as it is
    // it writes nothing.
    let written = bytes();
    ask_on(&mut cx, handle, Act::OpenWorkspace);
    live.choose(&mut cx, &other);
    let found = live.draft(&mut cx).unwrap();
    assert!(found.editing, "the record of that primary");
    assert_eq!(found.name, "other");
    assert_eq!(found.folders, std::slice::from_ref(&other));
    assert!(!found.writes_record());
    click(&mut cx, handle, "project-save");
    super::cards::wait_for(&mut cx, handle, "the project opened", |cx| {
        live.draft(cx).is_none() && front(cx).as_deref() == Some(other.as_path())
    });
    assert_eq!(bytes(), written, "opened as it is: nothing written");

    live.finish();
}

/// `@` lists the files of every folder of the project, on a real window and
/// agent: a file only in the second folder is found under the folder's name,
/// and choosing it writes its absolute path; a window over a project with the
/// primary alone lists just the primary's files.
pub(crate) fn the_at_picker_lists_every_folder_of_the_project(mut cx: HeadlessAppContext) {
    let (parent, store, file) = parent_with(&["lulu", "guards"]);
    let at = |name: &str| parent.path().join(name).canonicalize().unwrap();
    let (lulu, guards) = (at("lulu"), at("guards"));
    std::fs::write(lulu.join("main.rs"), "fn main() {}").unwrap();
    std::fs::write(guards.join("parser.rs"), "pub fn parse() {}").unwrap();
    std::fs::write(
        &file,
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: 'http://127.0.0.1:9/v1', models: {{}}}}}}\n\
             projects:\n  - name: pair\n    folders: ['{}', '{}']\n",
            lulu.display(),
            guards.display()
        ),
    )
    .unwrap();
    let live = live(&mut cx, &lulu, &store, &file);
    let handle = live.handle;
    let front = cx.update(|cx| live.shell.read(cx).sessions().front().cloned().unwrap());
    // The folders the agent started with (the fleet hands them over).
    cx.update(|cx| {
        front.update(cx, |ws, _| {
            ws.set_run_folders(vec![lulu.clone(), guards.clone()]);
        });
    });
    let rows = |cx: &mut HeadlessAppContext| cx.update(|cx| front.read(cx).file_rows());

    // Typed, as a person does: the caret follows the text.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("read @pars", cx);
    })
    .unwrap();
    let wanted = guards.join("parser.rs");
    super::cards::wait_for(&mut cx, handle, "the second folder's files", |cx| {
        rows(cx) == ["guards/parser.rs"]
    });
    press(&mut cx, handle, "enter");
    assert_eq!(
        cx.update(|cx| front.read(cx).draft(cx)),
        format!("read @{} ", wanted.display()),
        "the file outside the primary is written by its absolute path"
    );
    // The primary's own files are as they were: relative.
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("@mai", cx);
    })
    .unwrap();
    super::cards::wait_for(&mut cx, handle, "the primary's files", |cx| {
        rows(cx) == ["main.rs"]
    });

    live.finish();
}
