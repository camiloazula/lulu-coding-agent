//! The helpers the review chapters share: git, the waits, a step's row, the menus.

use super::*;

pub(super) fn git(workspace: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Lulu Test",
            "-c",
            "user.email=test@lulu.invalid",
        ])
        .args(args)
        .current_dir(workspace)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

pub(super) fn wait(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    what: &str,
    session_view: &Entity<SessionView>,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        assert!(
            started.elapsed() < DEADLINE,
            "timed out waiting for {what}: {}",
            describe(cx, session_view)
        );
    }
}

/// The last step the transcript holds named `name`, with its status.
pub(super) fn step_named(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    name: &str,
) -> Option<ToolStatus> {
    cx.update(|cx| {
        session_view
            .read(cx)
            .conversation
            .turns()
            .iter()
            .flat_map(|turn| turn.blocks.iter())
            .filter_map(|block| match block {
                Block::ToolCall {
                    name: step, status, ..
                } if step == name => Some(*status),
                _ => None,
            })
            .next_back()
    })
}

/// Let a setting just chosen reach the agent: the window sends it from a task
/// of its own (it may first reserve the session's id), and the next op must not
/// overtake it.
pub(super) fn settle(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

/// Choose `path` and open its `…` menu, where Revert file… is.
pub(super) fn menu_of(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
    path: &str,
) {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.choose_file(path, cx);
            session_view.open_file_menu(path, None, cx);
        });
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

pub(super) fn click(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}
