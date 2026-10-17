//! The small controls of the transcript: an icon-only button with its
//! accessible label (`app.md` §5), and a path that opens in the editor.

use std::path::{Path, PathBuf};

use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    div, px, App, ClickEvent, ClipboardItem, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::Tokens;

/// A 22 px icon-only button: `raised` under the pointer, a tooltip and an
/// accessible label that say what it does.
pub(super) fn icon_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: impl Into<Icon>,
    label: &'static str,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(muted)
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label(label)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
        })
        .child(icon.into().small())
        .on_click(on_click)
}

/// The file `path` names, where the agent works: a relative path is the
/// workspace's.
pub(super) fn resolve(workspace: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace.join(path)
    }
}

/// Open `path` in the editor. Until Settings names one (#461), that is what
/// `open` does on the Mac: the file's own application.
pub(super) fn open_in_editor(workspace: &Path, path: &str) {
    let file = resolve(workspace, path);
    let spawned = std::process::Command::new("open")
        .arg(&file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match spawned {
        // Reaped off the UI thread; `open` returns at once.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(failed) => tracing::warn!(%failed, file = %file.display(), "could not open the file"),
    }
}

/// Put `path` on the clipboard, as the agent wrote it.
pub(super) fn copy_path(cx: &mut App, path: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_is_the_workspaces_and_an_absolute_one_is_its_own() {
        let workspace = Path::new("/work/lulu");
        assert_eq!(
            resolve(workspace, "src/lib.rs"),
            Path::new("/work/lulu/src/lib.rs")
        );
        assert_eq!(resolve(workspace, "/etc/hosts"), Path::new("/etc/hosts"));
    }
}
