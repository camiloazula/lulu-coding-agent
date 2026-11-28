//! A file of the workspace, opened in the pane (`app.md` §14): what a click
//! on a path in the transcript shows. A head with the file's name, its
//! folder, its length and Open in editor, and under it the file, read-only,
//! in syntax colours with line numbers: gpui-component's code editor, set
//! read-only, so it scrolls, selects and copies as any code view does and
//! nothing typed reaches the file. A link that names a line (`src/lib.rs:42`)
//! opens with that line in view and marked.
//!
//! A file that is gone, cannot be read, is binary or is too large to show
//! says so on one line instead; Open in editor stays for one that is there.

use std::io::Read as _;
use std::path::Path;

use gpui_kit::component::input::{
    Editor, EditorState, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use agent::capabilities_core::workspace_fs;

use super::{Pane, Tab};
use crate::icons::Chrome;
use crate::theme::{self, Slot, Tokens, Type as _};
use crate::views::transcript::{icon_button, language_of, open_in_editor, openable};
use crate::views::Workspace;

/// The most a file may hold to be shown: past it the editor's layout and
/// the parse are more than a look at a file is worth.
pub const MOST_BYTES: u64 = 1024 * 1024;
/// The most lines a file may have to be shown (the editor's own comfort).
pub const MOST_LINES: usize = 50_000;
/// How many bytes are looked at for a NUL, the mark of a binary file.
const SNIFF: usize = 8 * 1024;

/// What a file read for the pane came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// Its text, and how many lines it has.
    Text { text: String, lines: usize },
    /// Why it is not shown: the words after `This file can't be shown: `.
    Problem { why: String, there: bool },
}

/// Read `path` (as the link spelled it) inside `workspace` for the pane: only
/// a file the agent's own file tools could read (`openable`: confined to the
/// workspace, a link not followed), of text, and of a size the pane shows.
#[must_use]
pub fn read(workspace: &Path, path: &str) -> Read {
    let problem = |why: &str, there: bool| Read::Problem {
        why: why.to_string(),
        there,
    };
    let Some(file) = openable(workspace, path) else {
        let spelled = workspace.join(path);
        return if std::fs::symlink_metadata(&spelled).is_err() {
            problem("it is not there", false)
        } else {
            problem("it is not a file of the workspace", false)
        };
    };
    // Opened without following a link, and only a regular file: what was
    // checked is what is read, and its size is the open file's.
    let opened = workspace_fs::open_nofollow(&file, true, false, false, false)
        .and_then(|opened| opened.metadata().map(|metadata| (opened, metadata.len())));
    let (opened, size) = match opened {
        Ok(opened) => opened,
        Err(error) => return problem(&reason(&error), true),
    };
    if size > MOST_BYTES {
        let words = crate::composer::size_words(usize::try_from(size).unwrap_or(usize::MAX));
        return problem(&format!("it is {words}, over 1 MB"), true);
    }
    let mut bytes = Vec::new();
    if let Err(error) = opened.take(MOST_BYTES).read_to_end(&mut bytes) {
        return problem(&reason(&error), true);
    }
    if bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return problem("it is binary", true);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return problem("it is binary", true);
    };
    let lines = text.lines().count().max(1);
    if lines > MOST_LINES {
        return problem(&format!("it has {lines} lines, over {MOST_LINES}"), true);
    }
    Read::Text { text, lines }
}

/// An error of the file system as a few words: `permission denied`.
fn reason(error: &std::io::Error) -> String {
    error.kind().to_string()
}

/// `path:42`: the path a link names and the line after it, if any (counted
/// from 1). A colon followed by anything but digits is the path's own.
#[must_use]
pub fn split_line(spelled: &str) -> (&str, Option<usize>) {
    match spelled.rsplit_once(':') {
        Some((path, digits))
            if !path.is_empty()
                && !digits.is_empty()
                && digits.chars().all(|c| c.is_ascii_digit()) =>
        {
            match digits.parse::<usize>() {
                Ok(line) if line > 0 => (path, Some(line)),
                _ => (spelled, None),
            }
        }
        _ => (spelled, None),
    }
}

/// The byte range of line `line` (from 0) in `text`, its line break left out.
fn line_range(text: &str, line: usize) -> Option<std::ops::Range<usize>> {
    let mut at = 0;
    for (index, row) in text.split_inclusive('\n').enumerate() {
        if index == line {
            let end = at + row.trim_end_matches(['\n', '\r']).len();
            return Some(at..end);
        }
        at += row.len();
    }
    None
}

/// The file the pane shows.
pub(super) struct Viewer {
    /// As the link spelled it, without its line.
    path: String,
    /// The line the link named, from 1.
    line: Option<usize>,
    shown: Shown,
}

enum Shown {
    Code {
        editor: Entity<EditorState>,
        lines: usize,
        /// The fill under the linked line, drawn in the theme in force.
        mark: Option<RangeDecorationCollection>,
        /// The linked line (from 0) and where it starts, still to be brought
        /// into view: the editor scrolls only once it has been laid out.
        reveal: Option<(usize, usize)>,
    },
    Problem {
        why: String,
        there: bool,
    },
}

/// What the pane shows of a file, for a test to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownFile {
    pub path: String,
    pub line: Option<usize>,
    /// The editor's lines, when the file is shown.
    pub lines: Option<usize>,
    /// Why it is not shown, when it is not.
    pub problem: Option<String>,
}

impl Viewer {
    fn open(
        workspace: &Path,
        path: &str,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let shown = match read(workspace, path) {
            Read::Problem { why, there } => Shown::Problem { why, there },
            Read::Text { text, lines } => {
                let language = language_of(path);
                let row = line.map(|line| line - 1).filter(|&row| row < lines);
                let range = row.and_then(|row| line_range(&text, row));
                let editor = cx.new(|cx| {
                    let mut state = EditorState::new(window, cx)
                        .language(language)
                        .folding(false)
                        .searchable(false)
                        .soft_wrap(false);
                    state.set_value(text, window, cx);
                    state
                });
                let mark = range.clone().map(|range| {
                    editor.update(cx, |state, cx| {
                        state.create_range_decorations_collection(
                            vec![RangeDecoration::new(range)
                                .with_style(RangeDecorationStyle::Fill)],
                            cx,
                        )
                    })
                });
                Shown::Code {
                    editor,
                    lines,
                    mark,
                    reveal: row.zip(range.as_ref().map(|range| range.start)),
                }
            }
        };
        Self {
            path: path.to_string(),
            line,
            shown,
        }
    }
}

impl Workspace {
    /// A click on a path in the transcript: the pane on that file, at `line`
    /// (from 1) when the link named one.
    pub fn open_file(
        &mut self,
        path: &str,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewer = Viewer::open(&self.workspace, path, line, window, cx);
        self.open_pane(Tab::Steps, window, cx);
        self.pane.picture = None;
        self.pane.file = Some(viewer);
        self.pane.find = None;
        cx.notify();
    }

    /// The file the pane shows, if it is on one.
    #[must_use]
    pub fn pane_file(&self, cx: &gpui_kit::App) -> Option<ShownFile> {
        let viewer = self.pane.file.as_ref().filter(|_| self.pane.open)?;
        let (lines, problem) = match &viewer.shown {
            Shown::Code { editor, .. } => {
                (Some(editor.read(cx).value().lines().count().max(1)), None)
            }
            Shown::Problem { why, .. } => (None, Some(why.clone())),
        };
        Some(ShownFile {
            path: viewer.path.clone(),
            line: viewer.line,
            lines,
            problem,
        })
    }

    /// The editor that shows the pane's file, for a test to look into.
    #[must_use]
    pub fn pane_file_editor(&self) -> Option<Entity<EditorState>> {
        match &self.pane.file.as_ref()?.shown {
            Shown::Code { editor, .. } => Some(editor.clone()),
            Shown::Problem { .. } => None,
        }
    }

    /// Open the pane's file in the editor Settings names.
    pub(super) fn open_shown_file_in_editor(&self, cx: &gpui_kit::App) {
        if let Some(viewer) = &self.pane.file {
            open_in_editor(&self.workspace, &viewer.path, cx);
        }
    }
}

impl Pane {
    /// Leave the image or the file for the steps.
    pub(super) fn back_to_steps(&mut self) {
        self.picture = None;
        self.file = None;
    }

    /// The pane shows an image or a file in place of a step.
    pub(super) fn opened(&self) -> bool {
        self.picture.is_some() || self.file.is_some()
    }
}

/// The tab's body while a file is open.
pub(super) fn tab(
    ws: &mut Workspace,
    window: &mut Window,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let mono = theme::mono(cx);
    let Some(viewer) = ws.pane.file.as_mut() else {
        return div().into_any_element();
    };
    let (name, folder) = match viewer.path.rsplit_once('/') {
        Some((folder, name)) => (name.to_string(), Some(folder.to_string())),
        None => (viewer.path.clone(), None),
    };
    let (meta, there) = match &viewer.shown {
        Shown::Code { lines, .. } => (
            Some(format!(
                "{lines} {}",
                if *lines == 1 { "line" } else { "lines" }
            )),
            true,
        ),
        Shown::Problem { there, .. } => (None, *there),
    };
    let head = h_flex()
        .id("pane-file-head")
        .test_support()
        .aria_label("File")
        .aria_value(viewer.path.clone())
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(6.))
        .border_b_1()
        .border_color(t.line)
        .slot(Slot::Ui, &t)
        .child(div().flex_none().strong().text_color(t.text).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.hint)
                .children(folder),
        )
        .children(meta.map(|meta| div().flex_none().text_color(t.hint).child(meta)))
        .when(there, |head| {
            head.child(icon_button(
                "pane-file-open",
                Chrome::OpenInEditor.icon(),
                "Open in editor",
                &t,
                cx.listener(|ws, _, _, cx| {
                    cx.stop_propagation();
                    ws.open_shown_file_in_editor(cx);
                }),
            ))
        });
    let body: AnyElement = match &mut viewer.shown {
        Shown::Problem { why, .. } => div()
            .id("pane-file-state")
            .test_support()
            .aria_value(why.clone())
            .px(px(16.))
            .py(px(16.))
            .text_color(t.muted)
            .child(SharedString::from(format!(
                "This file can't be shown: {why}"
            )))
            .into_any_element(),
        Shown::Code {
            editor,
            mark,
            reveal,
            ..
        } => {
            if let Some(mark) = mark {
                if let Some(range) = mark.get_ranges(cx).first().cloned() {
                    mark.set(
                        vec![RangeDecoration::new(range)
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(t.accent_soft)],
                        cx,
                    );
                }
            }
            if let Some((row, start)) = *reveal {
                // Laid out once: the line a third of the way down, the
                // caret at its start for the keys. Its rows are a `Ui` line, as
                // it is styled below.
                let height = px(Slot::Ui.line_at(t.size));
                let laid_out = editor.update(cx, |state, cx| {
                    let Some(rows) = state.visible_row_range() else {
                        return false;
                    };
                    let shown = rows.len().max(1);
                    let top = row.saturating_sub(shown / 3);
                    // The caret moves without the keyboard: the pane keeps it.
                    state.set_selected_range(start..start, cx);
                    #[allow(
                        clippy::cast_precision_loss,
                        reason = "a file of the pane has at most 50,000 lines"
                    )]
                    let y = height * (top as f32);
                    state.set_scroll_offset(point(px(0.), -y), cx);
                    true
                });
                if laid_out {
                    *reveal = None;
                } else {
                    // A notify during a draw asks for no frame: ask for the
                    // next one, in which the editor has been laid out.
                    window.request_animation_frame();
                }
            }
            div()
                .id("pane-file-code")
                .test_support()
                .flex_1()
                .min_h_0()
                .bg(t.surface)
                // A press in the code is the editor's (a selection), so the
                // pane does not take the keyboard back from it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Editor::new(editor)
                        .readonly(true)
                        .appearance(false)
                        .bordered(false)
                        .aria_label("File")
                        .h_full()
                        .code(Slot::Ui, &t, mono),
                )
                .into_any_element()
        }
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .child(head)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_a_line_after_a_colon_of_digits() {
        assert_eq!(split_line("src/lib.rs:42"), ("src/lib.rs", Some(42)));
        assert_eq!(split_line("src/lib.rs"), ("src/lib.rs", None));
        assert_eq!(split_line("src/lib.rs:"), ("src/lib.rs:", None));
        assert_eq!(split_line("src/lib.rs:0"), ("src/lib.rs:0", None));
        assert_eq!(split_line("src/lib.rs:+4"), ("src/lib.rs:+4", None));
        assert_eq!(split_line("c:x.rs"), ("c:x.rs", None));
    }

    #[test]
    fn a_line_is_its_text_without_its_break() {
        let text = "one\r\ntwo\nthree";
        assert_eq!(line_range(text, 0), Some(0..3));
        assert_eq!(line_range(text, 1), Some(5..8));
        assert_eq!(line_range(text, 2), Some(9..14));
        assert_eq!(line_range(text, 3), None);
    }

    #[test]
    fn what_the_pane_does_not_show_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().canonicalize().unwrap();
        std::fs::write(own.join("lib.rs"), "fn main() {}\n").unwrap();
        std::fs::write(own.join("logo.png"), b"\x89PNG\r\n\x1a\n\0\0\0").unwrap();
        std::fs::write(own.join("latin1.txt"), b"caf\xe9").unwrap();
        let big = vec![b'a'; usize::try_from(MOST_BYTES).unwrap() + 1];
        std::fs::write(own.join("big.txt"), big).unwrap();
        std::fs::write(own.join("long.txt"), "\n".repeat(MOST_LINES + 1)).unwrap();
        std::fs::create_dir(own.join("src")).unwrap();

        assert_eq!(
            read(&own, "lib.rs"),
            Read::Text {
                text: "fn main() {}\n".to_string(),
                lines: 1
            }
        );
        let why = |path: &str| match read(&own, path) {
            Read::Problem { why, there } => (why, there),
            Read::Text { .. } => panic!("{path} was shown"),
        };
        assert_eq!(why("gone.rs"), ("it is not there".to_string(), false));
        assert_eq!(why("logo.png"), ("it is binary".to_string(), true));
        assert_eq!(why("latin1.txt"), ("it is binary".to_string(), true));
        assert_eq!(
            why("big.txt"),
            ("it is 1.0 MB, over 1 MB".to_string(), true)
        );
        assert_eq!(
            why("long.txt"),
            (
                format!("it has {} lines, over {MOST_LINES}", MOST_LINES + 1),
                true
            )
        );
        assert_eq!(
            why("src"),
            ("it is not a file of the workspace".to_string(), false)
        );
        assert_eq!(why("../outside.rs"), ("it is not there".to_string(), false));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let locked = own.join("locked.rs");
            std::fs::write(&locked, "x").unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            // Root reads it anyway; everyone else is refused.
            if std::fs::read(&locked).is_err() {
                assert_eq!(why("locked.rs"), ("permission denied".to_string(), true));
            }
        }
    }
}
