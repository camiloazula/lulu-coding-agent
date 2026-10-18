//! The small controls of the transcript: an icon-only button with its
//! accessible label (`app.md` §5), and a path that opens in the editor.

use std::path::{Path, PathBuf};

use agent::capabilities_core::workspace_fs;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    div, px, App, ClickEvent, ClipboardItem, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::Tokens;

/// A 22 px icon-only button: `raised` under the pointer, a tooltip and an
/// accessible label that say what it does.
pub(in crate::views) fn icon_button(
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

/// The regular file `path` names inside `workspace`, or `None`. A link is
/// the model's choice (a step's target comes from the call's arguments, a
/// code span from its answer), so it opens only what the agent's own file
/// tools could read: confined to the workspace without following a link
/// (`workspace_fs`), and a file, never a folder or a bundle.
pub(in crate::views) fn openable(workspace: &Path, path: &str) -> Option<PathBuf> {
    let resolved =
        workspace_fs::resolve_existing(&[workspace.to_path_buf()], Some(Path::new(path))).ok()?;
    let metadata = workspace_fs::metadata_nofollow(&resolved.path, "file").ok()?;
    metadata.is_file().then_some(resolved.path)
}

/// Open `path` as text, in the editor Settings names (`app.editor`, the
/// user's own choice: a project config cannot set it), else, as `open -t`
/// does on the Mac, in the default text editor, so a file is read and never
/// run (a bare `open` would start an application or a script).
pub(in crate::views) fn open_in_editor(workspace: &Path, path: &str, cx: &App) {
    let Some(file) = openable(workspace, path) else {
        tracing::warn!(path, "not opened: it is not a file of the workspace");
        return;
    };
    let mut open = std::process::Command::new("open");
    match crate::settings::Editor::current(cx) {
        Some(editor) => open.arg("-a").arg(editor),
        None => open.arg("-t"),
    };
    let spawned = open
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
pub(in crate::views) fn copy_path(cx: &mut App, path: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/bundle.app")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "").unwrap();
        std::fs::write(dir.path().join("run.command"), "").unwrap();
        dir
    }

    #[test]
    fn a_file_of_the_workspace_opens_by_a_relative_or_an_absolute_path() {
        let dir = workspace();
        let own = dir.path().canonicalize().unwrap();
        let lib = openable(&own, "src/lib.rs").expect("relative");
        assert!(lib.ends_with("src/lib.rs"));
        assert!(openable(&own, lib.to_str().unwrap()).is_some(), "absolute");
        // It is opened as text, so a script in the workspace is still a file.
        assert!(openable(&own, "run.command").is_some());
    }

    #[test]
    fn nothing_outside_the_workspace_a_folder_or_a_link_opens() {
        let dir = workspace();
        let own = dir.path().canonicalize().unwrap();
        for outside in [
            "/etc/hosts",
            "/Applications/Calculator.app",
            "../x",
            "src/../../x",
        ] {
            assert!(openable(&own, outside).is_none(), "{outside}");
        }
        assert!(openable(&own, "src").is_none(), "a folder");
        assert!(
            openable(&own, "src/bundle.app").is_none(),
            "a bundle is a folder"
        );
        assert!(
            openable(&own, "src/missing.rs").is_none(),
            "a file that is not there"
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", own.join("hosts")).unwrap();
            assert!(openable(&own, "hosts").is_none(), "a link is not followed");
        }
    }
}
