//! The sheet is for the session in front: another brought to the front
//! under it, the sheet follows.

use super::*;

#[gpui::test]
fn the_sheet_follows_the_session_brought_to_the_front(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let opened = window_of(
        cx,
        &[&[("s1", "first"), ("s2", "second")]],
        &[(0, Some("s1")), (0, Some("s2"))],
    );
    let mut backend = backend_of(&rich_config(), home.path());
    backend.workspace = Some(opened.sessions[1].downgrade());
    let sheet = cx
        .update(|cx| open_with(backend, Show::section(NavSection::Editor), cx))
        .expect("Settings opens on the window");
    settle(cx);
    cx.update_window(opened.window.into(), |_, window, cx| {
        opened
            .shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    settle(cx);
    let front = cx.update(|cx| {
        let backend = &sheet.read(cx).backend;
        backend
            .workspace
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
    });
    assert_eq!(
        front.map(|session| session.entity_id()),
        Some(opened.sessions[0].entity_id())
    );
}
