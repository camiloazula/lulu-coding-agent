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
        error: None,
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

    ask(&mut cx, &rig, Act::CreateProject);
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
