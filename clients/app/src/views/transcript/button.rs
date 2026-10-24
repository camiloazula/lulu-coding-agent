//! The small controls of the transcript: an icon-only button with its
//! accessible label (`app.md` §5), and a path that opens in the editor.

use std::path::{Path, PathBuf};

use agent::capabilities_core::workspace_fs;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, ClipboardItem, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled,
    TestSupportExt as _, WeakEntity, Window,
};

use crate::icons::Chrome;
use crate::theme::Tokens;
use crate::views::Workspace;

/// A 22 px icon-only button: `raised` under the pointer, a tooltip and an
/// accessible label that say what it does.
pub(in crate::views) fn icon_button(
    id: impl Into<ElementId>,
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

/// How long a copy control shows its tick.
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1500);

/// What draws a part's copy control (`app.md` §15): every part of a turn you
/// can see (your message, an answer, its fenced code, a step's target, a
/// thought) copies on its own, from a control at its end that shows under
/// the pointer. It holds what the control needs and nothing that cannot
/// cross threads, so a code block's corner (the Markdown library's) can draw
/// one too.
#[derive(Clone)]
pub(super) struct Copier {
    pub t: Tokens,
    pub view: WeakEntity<Workspace>,
    /// The part that was just copied, by its key.
    pub copied: Option<SharedString>,
}

impl Copier {
    /// The control for the part `key`: a 20 px copy icon, hidden until the
    /// pointer is over `group` (the part), then `ok`'s tick for
    /// [`COPIED_FOR`] once it copied `text`. It fits a 20 px line, so showing
    /// it never moves a row; its room is kept while it is hidden.
    pub(super) fn control(
        &self,
        group: SharedString,
        key: SharedString,
        label: &'static str,
        text: String,
    ) -> AnyElement {
        let t = self.t;
        let copied = self.copied.as_ref() == Some(&key);
        let (raised, rest, under) = if copied {
            (t.raised, t.ok, t.ok)
        } else {
            (t.raised, t.muted, t.text)
        };
        div()
            .id(ElementId::Name(key.clone()))
            .test_support()
            .aria_label(if copied { "Copied" } else { label })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(rest)
            .hover(move |button| button.bg(raised).text_color(under))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
            })
            .when(!copied, |button| {
                button.invisible().group_hover(group, Styled::visible)
            })
            .child(
                if copied {
                    Chrome::Checked
                } else {
                    Chrome::Copy
                }
                .icon()
                .small(),
            )
            .on_click(self.copy(key, text))
            .into_any_element()
    }

    /// Put `text` on the clipboard, with what a terminal would not draw
    /// taken out, and mark the part `key` copied for [`COPIED_FOR`]. The
    /// click goes no further: a part's own click (fold, open in the pane) is
    /// not its copy's.
    fn copy(
        &self,
        key: SharedString,
        text: String,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |_, _, cx| {
            cx.stop_propagation();
            let clean = agent::capabilities_core::sanitize_text(&text).into_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(clean));
            let key = key.clone();
            let _ = view.update(cx, |ws, cx| {
                ws.transcript.copied = Some(key.clone());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    let _ = this.update(cx, |ws, cx| {
                        if ws.transcript.copied.as_ref() == Some(&key) {
                            ws.transcript.copied = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            });
        }
    }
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
