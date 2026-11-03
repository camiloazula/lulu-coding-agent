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
    cx.update(|cx| rig.shell.read(cx).project_draft(cx))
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
        folders: vec![
            home.join("lulu-coding-agent"),
            home.join("milo-local-guards"),
        ],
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
            rig.shell.read(cx).project_name_focused(window, cx)
        })
        .unwrap();
    assert!(focused, "the name has the keyboard");
    // A chooser that answers for a dialog since closed adds nothing to the
    // one up now.
    let stale = cx
        .update(|cx| rig.shell.read(cx).project_generation())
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
        shell.groups()[0].name.clone()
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

/// The save on a real window: real agents over a config file in a temporary
/// folder, the saver writing that file, with one project and one entry the
/// SDK skips. Create project writes the file, renames the workspace and
/// gives new agents both folders; Add folder… on another record's primary
/// edits that record, whose primary, not in the sidebar, is opened; Edit
/// project on the header takes a folder off again. (The app's start, which
/// says the skipped entry once, is `boot`'s, which a process runs once: the
/// live turn's. `boot::start_notices` has the unit test.)
pub(crate) fn a_save_reaches_the_file_the_sidebar_and_new_agents(mut cx: HeadlessAppContext) {
    use gpui_kit::AppContext as _;
    use lulu_app::views::{Env, Link, Shell, Workspace};
    use std::sync::Arc;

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
        lulu_app::boot::start_notices(&global),
        [skipped],
        "what the start says of it"
    );
    let saver = Arc::new(
        lulu_app::settings::Saver::new(
            global.clone(),
            global,
            agent::config_writer::ConfigWriter::new(file.clone()),
        )
        .reading(file.clone()),
    );
    let storage = agent::StorageDirs::at(&store);
    let memory_capability = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let fleet = lulu_app::fleet::Fleet::new(
        Arc::clone(&memory_capability),
        capability_mcp::register(),
        capability_browser::register(),
        Arc::clone(&saver),
        storage,
        &lulu,
    );
    let bridge = lulu_app::bridge::Bridge::new().unwrap();
    let first = {
        let (fleet, lulu) = (fleet.clone(), lulu.clone());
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
    let (folder, facts, code) = (first.workspace.clone(), first.facts, first.code);
    let mut made = None;
    let handle = cx
        .open_window(
            gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(900.)),
            |window, cx| {
                let ws = cx.new(|cx| {
                    Workspace::new(Some(link), Some(events), facts, folder.clone(), window, cx)
                });
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(
                        Some(env),
                        lulu_app::window_state::WindowState::default(),
                        window,
                        cx,
                    );
                    shell.adopt_first(ws.clone(), folder, code, window, cx);
                    shell
                });
                made = Some((shell.clone(), ws));
                cx.new(|cx| gpui_kit::component::Root::new(shell, window, cx))
            },
        )
        .unwrap();
    let (shell, _first) = made.unwrap();
    let up = |cx: &mut HeadlessAppContext| cx.update(|cx| shell.read(cx).project_draft(cx));
    let choose = |cx: &mut HeadlessAppContext, folder: &Path| {
        cx.update_window(handle.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                let generation = shell.project_generation().unwrap();
                shell.chosen_project_folder(generation, Some(folder.to_path_buf()), window, cx);
            });
        })
        .unwrap();
        render(cx, handle);
    };
    // What every open session was told of a save.
    let said = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            let shell = shell.read(cx);
            (0..shell.open_count())
                .filter_map(|at| shell.session(at))
                .flat_map(|ws| ws.read(cx).notices.clone())
                .filter(|notice| notice.starts_with("Saved project"))
                .count()
        })
    };

    // Create project: the primary first, then a source, and a name typed on.
    ask_on(&mut cx, handle, Act::CreateProject);
    choose(&mut cx, &lulu);
    choose(&mut cx, &guards);
    cx.update_window(handle.into(), |_, window, cx| window.input("-app", cx))
        .unwrap();
    let name = up(&mut cx).unwrap().name;
    assert_ne!(name, "lulu", "typed on");
    click(&mut cx, handle, "project-save");
    super::cards::wait_for(&mut cx, handle, "the save", |cx| up(cx).is_none());
    let saved = on_disk(&file, &lulu);
    assert!(saved.defined, "the file holds the record");
    assert_eq!(
        (saved.name.as_str(), saved.folders.len()),
        (name.as_str(), 2)
    );
    assert_eq!(
        cx.update(|cx| shell.read(cx).groups()[0].name.clone()),
        name,
        "the workspace is named by its project"
    );
    assert_eq!(said(&mut cx), 1, "the folders changed");
    assert_eq!(fleet.sources(&lulu), [lulu.clone(), guards.clone()]);
    let started = {
        let (fleet, lulu) = (fleet.clone(), lulu.clone());
        bridge
            .block_on_for(
                super::live::DEADLINE,
                async move { fleet.start(lulu).await },
            )
            .unwrap()
            .unwrap()
    };
    assert!(
        !started.notices.iter().any(|notice| notice == skipped),
        "the skipped entry is not said again"
    );

    // Add folder… on another record's primary edits that record; saved with
    // its folders as they were it says nothing of new sessions, and its
    // primary, not in the sidebar, is opened.
    ask_on(&mut cx, handle, Act::CreateProject);
    choose(&mut cx, &other);
    let found = up(&mut cx).unwrap();
    assert!(found.editing, "the record of that primary");
    assert_eq!(found.name, "other");
    click(&mut cx, handle, "project-save");
    // Its session in front, too: the next save's notice goes to the session
    // in front, and one that repeats the last notice a session holds is not
    // said twice, so the count below would miss it on the first session.
    super::cards::wait_for(&mut cx, handle, "the other workspace", |cx| {
        up(cx).is_none()
            && cx.update(|cx| {
                let shell = shell.read(cx);
                lulu_app::directory::position(shell.groups(), &other).is_some()
                    && shell
                        .front()
                        .is_some_and(|ws| ws.read(cx).folder() == other)
            })
    });
    assert_eq!(said(&mut cx), 1, "the same folders say nothing");
    assert!(on_disk(&file, &other).defined, "still the user's record");
    assert!(on_disk(&file, &lulu).defined, "and the first one too");

    // Edit project on the first header: its record; a folder off, saved.
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.edit_project(0, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let editing = up(&mut cx).unwrap();
    assert!(editing.editing);
    assert_eq!(editing.folders, [lulu.clone(), guards]);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.remove_project_folder(1, cx)));
    click(&mut cx, handle, "project-save");
    super::cards::wait_for(&mut cx, handle, "the edit", |cx| up(cx).is_none());
    assert_eq!(on_disk(&file, &lulu).folders, std::slice::from_ref(&lulu));
    assert_eq!(fleet.sources(&lulu), std::slice::from_ref(&lulu));
    assert_eq!(said(&mut cx), 2);

    let all = fleet;
    bridge
        .block_on_for(super::live::DEADLINE, async move { all.shutdown().await })
        .unwrap();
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
