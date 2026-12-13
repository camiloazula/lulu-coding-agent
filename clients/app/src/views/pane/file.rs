//! The files of the workspace open in the pane (`app.md` §14): what a click
//! on a path in the transcript opens, in the Files tab, a sub-tab each. A head with the path as a breadcrumb and Open in editor, and under
//! it the file, read-only, in syntax colours with line numbers:
//! gpui-component's code editor, set read-only, so it scrolls, wraps, selects
//! and copies as any code view does and nothing typed reaches the file. A link
//! that names a line (`src/lib.rs:42`) opens with that line a third of the way
//! down, the current line.
//!
//! A file that is gone, cannot be read, is binary or is too large to show
//! says so on one line instead; Open in editor stays for one that is there.

use std::io::Read as _;
use std::path::Path;

use gpui_kit::component::input::{Editor, EditorState, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use agent::capabilities_core::workspace_fs;

use super::Tab;
use crate::icons::Chrome;
use crate::theme::{self, space, Slot, Tokens, Type as _};
use crate::views::transcript::{icon_button, language_of, open_in_editor, openable};
use crate::views::SessionView;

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
            problem("it is not a file of the project", false)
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// A file open in the pane: one tab of its own.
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
        /// Where the linked line is in bringing it into view.
        reveal: Option<Reveal>,
    },
    Problem {
        why: String,
        there: bool,
    },
}

/// Bringing the linked line into view, a frame at a time: the editor
/// scrolls only once it has been laid out, and only it knows how its lines
/// wrap.
#[derive(Debug, Clone, Copy)]
enum Reveal {
    /// Put the caret at the start of the line (byte `0`): the editor scrolls
    /// it just into view, and its row is the current line's.
    Caret(usize),
    /// The editor scrolled: move the line up to a third of the way down.
    Raise,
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
        cx: &mut Context<SessionView>,
    ) -> Self {
        let shown = match read(workspace, path) {
            Read::Problem { why, there } => Shown::Problem { why, there },
            Read::Text { text, lines } => {
                let language = language_of(path);
                let start = line
                    .map(|line| line - 1)
                    .filter(|&row| row < lines)
                    .and_then(|row| line_range(&text, row))
                    .map(|range| range.start);
                let editor = cx.new(|cx| {
                    let mut state = EditorState::new(window, cx)
                        .language(language)
                        .folding(false)
                        .searchable(false);
                    state.set_value(text, window, cx);
                    state
                });
                Shown::Code {
                    editor,
                    reveal: start.map(Reveal::Caret),
                }
            }
        };
        Self {
            path: path.to_string(),
            line,
            shown,
        }
    }

    /// The file's name: what its tab says.
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// The files open in the pane, a tab each after Changes: which one the Files
/// tab shows, and the search field on its toolbar.
#[derive(Default)]
pub(super) struct OpenFiles {
    /// The files, in the order of their tabs.
    viewers: Vec<Viewer>,
    /// The open file the Files tab shows.
    front: Option<usize>,
    /// The search field on the Files tab's toolbar.
    find: Option<FileFind>,
}

impl OpenFiles {
    /// Whether no file is open.
    pub(super) fn is_empty(&self) -> bool {
        self.viewers.is_empty()
    }

    /// How many files are open.
    pub(super) fn len(&self) -> usize {
        self.viewers.len()
    }

    /// Where the open file the Files tab shows is.
    pub(super) const fn front(&self) -> Option<usize> {
        self.front
    }

    /// The search field on the Files tab's toolbar, once it was made.
    pub(super) const fn find(&self) -> Option<&FileFind> {
        self.find.as_ref()
    }

    /// No file is open (the search field stays).
    pub(super) fn clear(&mut self) {
        self.viewers.clear();
        self.front = None;
    }

    /// The open file the Files tab shows.
    fn front_file(&self) -> Option<&Viewer> {
        self.viewers.get(self.front?)
    }

    /// The open file the Files tab shows, to bring its line into view.
    fn front_file_mut(&mut self) -> Option<&mut Viewer> {
        self.front.and_then(|at| self.viewers.get_mut(at))
    }

    /// The files open, in the order of their tabs.
    fn viewers(&self) -> &[Viewer] {
        &self.viewers
    }

    /// Open `viewer`: in its file's tab when the file is open, else in a tab
    /// after the last. Where it is.
    fn open(&mut self, viewer: Viewer) -> usize {
        if let Some(at) = self
            .viewers
            .iter()
            .position(|open| open.path == viewer.path)
        {
            self.viewers[at] = viewer;
            at
        } else {
            self.viewers.push(viewer);
            self.viewers.len() - 1
        }
    }

    /// The Files tab shows the open file at `at`.
    const fn show(&mut self, at: usize) {
        self.front = Some(at);
    }

    /// Close the open file at `at`: the file before it is shown, else the
    /// one after it, else none. Whether there was one at `at`.
    fn close(&mut self, at: usize) -> bool {
        if at >= self.viewers.len() {
            return false;
        }
        self.viewers.remove(at);
        self.front = match self.front {
            Some(front) if front == at => at.checked_sub(1).or(if self.viewers.is_empty() {
                None
            } else {
                Some(0)
            }),
            Some(front) if front > at => Some(front - 1),
            other => other,
        };
        true
    }

    /// The file before the one shown, or after it (`next`), when there is
    /// one.
    fn beside(&self, next: bool) -> Option<usize> {
        let at = self.front?;
        let to = if next {
            (at + 1).min(self.viewers.len().saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        (to != at).then_some(to)
    }

    /// The search field is `find`.
    fn set_find(&mut self, find: FileFind) {
        self.find = Some(find);
    }

    /// The search's words are `query`.
    fn set_query(&mut self, query: String) {
        if let Some(find) = self.find.as_mut() {
            find.query = query;
        }
    }

    /// The search's words, once the field was made.
    fn query(&self) -> Option<&str> {
        self.find.as_ref().map(|find| find.query.as_str())
    }

    /// The search's words go; its field, to be emptied.
    fn clear_query(&mut self) -> Option<Entity<InputState>> {
        let find = self.find.as_mut()?;
        find.query.clear();
        Some(find.input.clone())
    }
}

impl SessionView {
    /// A click on a path in the transcript: the pane on that file's tab, at
    /// `line` (from 1) when the link named one. A file already open is read
    /// again in its own tab; another gets a tab after the last.
    pub fn open_file(
        &mut self,
        path: &str,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewer = Viewer::open(self.folder(), path, line, window, cx);
        let at = self.pane.files.open(viewer);
        self.show_file_tab(at, window, cx);
    }

    /// The Files tab on the open file at `at`, with the keyboard.
    pub(super) fn show_file_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover_keeping_focus(cx);
        self.pane.open = true;
        self.pane.picture = None;
        self.pane.tab = Tab::Files;
        self.pane.files.show(at);
        self.pane.notice = None;
        window.focus(&self.pane.focus, cx);
        // The search goes with the pane to the file shown.
        self.apply_file_query(false, cx);
        cx.notify();
    }

    /// Close the open file at `at`: the file before it is shown, else the
    /// one after it, else the tab says no file is open.
    pub(super) fn close_file_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        if !self.pane.files.close(at) {
            return;
        }
        self.apply_file_query(false, cx);
        cx.notify();
    }

    /// The file the pane shows, if it is on one.
    #[must_use]
    pub fn pane_file(&self, cx: &gpui_kit::App) -> Option<ShownFile> {
        let viewer = self
            .pane
            .files
            .front_file()
            .filter(|_| self.pane.open && self.pane.tab == Tab::Files)?;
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

    /// The files open in the pane, in the order of their tabs.
    #[must_use]
    pub fn pane_files(&self) -> Vec<String> {
        self.pane
            .files
            .viewers()
            .iter()
            .map(|open| open.path.clone())
            .collect()
    }

    /// The editor that shows the pane's file, for a test to look into.
    #[must_use]
    pub fn pane_file_editor(&self) -> Option<Entity<EditorState>> {
        match &self.pane.files.front_file()?.shown {
            Shown::Code { editor, .. } => Some(editor.clone()),
            Shown::Problem { .. } => None,
        }
    }

    /// Open the pane's file in the editor Settings names.
    pub(super) fn open_shown_file_in_editor(&self, cx: &gpui_kit::App) {
        if let Some(viewer) = self.pane.files.front_file() {
            open_in_editor(self.folder(), &viewer.path, cx);
        }
    }
}

/// The search field on the Files tab's toolbar: it searches the file shown,
/// through its editor's own search, which marks the matches in the code.
pub(super) struct FileFind {
    pub input: Entity<InputState>,
    /// The words typed, as typed.
    pub query: String,
    _events: Subscription,
}

impl SessionView {
    /// The Files tab's search field, made the first time the tab draws it.
    pub(super) fn ensure_file_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.files.find().is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this file"));
        let events =
            cx.subscribe_in(
                &input,
                window,
                |ws, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let query = input.read(cx).value().to_string();
                        ws.pane.files.set_query(query);
                        ws.apply_file_query(true, cx);
                    }
                    InputEvent::PressEnter { .. } => ws.next_file_match(cx),
                    _ => {}
                },
            );
        self.pane.files.set_find(FileFind {
            input,
            query: String::new(),
            _events: events,
        });
    }

    /// The search's words, laid on the file shown: its matches marked, and
    /// with `jump` the first one brought into view. No words, no marks.
    fn apply_file_query(&mut self, jump: bool, cx: &mut Context<Self>) {
        let query = self
            .pane
            .files
            .query()
            .map(str::to_string)
            .unwrap_or_default();
        let Some(editor) = self.pane_file_editor() else {
            return;
        };
        editor.update(cx, |state, cx| {
            if query.is_empty() {
                state.close_search(cx);
            } else {
                state.set_search_query(query, true, cx);
                if jump {
                    let _ = state.next_search_match(cx);
                }
            }
        });
        cx.notify();
    }

    /// `enter` in the search field: the next match, the last to the first.
    fn next_file_match(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.pane_file_editor() {
            editor.update(cx, |state, cx| {
                let _ = state.next_search_match(cx);
            });
            cx.notify();
        }
    }

    /// Where the search is in the file shown: `2 of 5`, `no matches`, or
    /// nothing while the field is empty.
    #[must_use]
    pub fn file_place(&self, cx: &gpui_kit::App) -> Option<String> {
        let query = self.pane.files.query()?;
        if query.is_empty() {
            return None;
        }
        let editor = self.pane_file_editor()?;
        let matcher = &editor.read(cx).search_session().matcher;
        Some(match matcher.current() {
            None => "no matches".to_string(),
            Some(at) => format!("{} of {}", at + 1, matcher.len()),
        })
    }

    /// `/` on the Files tab: the keyboard in the search field.
    pub(super) fn focus_file_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_file_find(window, cx);
        if let Some(find) = self.pane.files.find() {
            find.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// `esc` in the search field: clear it, take the marks away, and give the
    /// keys back to the pane.
    pub(super) fn close_file_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.pane.files.clear_query() {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.apply_file_query(false, cx);
        window.focus(&self.pane.focus, cx);
        cx.notify();
    }

    /// Whether the search field on the Files tab holds words.
    pub(super) fn file_find_holds_words(&self) -> bool {
        self.pane
            .files
            .query()
            .is_some_and(|query| !query.is_empty())
    }

    /// Whether the keyboard is in the file's code or in the Files search
    /// field: the pane's own keys are theirs then.
    pub(super) fn file_has_keys(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        self.file_editor_has_keys(window, cx)
            || self
                .pane
                .files
                .find()
                .is_some_and(|find| find.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Whether the keyboard is in the file's code.
    pub(super) fn file_editor_has_keys(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        self.pane_file_editor()
            .is_some_and(|editor| editor.read(cx).focus_handle(cx).is_focused(window))
    }

    /// `y` and the toolbar's copy: the file shown, whole, on the clipboard.
    pub(super) fn copy_file(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.pane_file_editor() {
            let text = editor.read(cx).value().to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// `←` `→` on the Files tab: the file before or after the one shown.
    pub(super) fn file_by(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.pane.files.beside(next) {
            self.show_file_tab(to, window, cx);
        }
    }
}

/// The Files tab's row of open files, a sub-tab each: the file's icon, its
/// name and a close button, its path in the tooltip; the one shown on
/// `surface` with a `line` border. A sub-tab keeps its width: a row longer
/// than the pane scrolls.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn strip(ws: &SessionView, t: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
    let t = *t;
    let files = ws
        .pane
        .files
        .viewers()
        .iter()
        .enumerate()
        .map(|(at, open)| {
            let active = ws.pane.files.front() == Some(at);
            let name: SharedString = open.name().to_string().into();
            let path: SharedString = open.path.clone().into();
            h_flex()
                .id(("tab-file", at))
                .test_support()
                .aria_label(name.clone())
                .aria_value(path.clone())
                .aria_expanded(active)
                .flex_none()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
                })
                .items_center()
                .gap(px(6.))
                .h(px(space::compact(t.size)))
                .pl(px(8.))
                .pr(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(if active { t.line } else { t.sunk })
                .when(active, |tab| tab.bg(t.surface))
                .cursor_pointer()
                .slot(Slot::Ui, &t)
                .text_color(if active { t.text } else { t.muted })
                .when(!active, |tab| {
                    tab.hover(move |tab| tab.bg(t.raised).text_color(t.text))
                })
                .on_click(cx.listener(move |ws, _, window, cx| ws.show_file_tab(at, window, cx)))
                .child(Chrome::File.painted(if active { t.muted } else { t.hint }))
                .child(name)
                .child(icon_button(
                    ("tab-file-close", at),
                    Chrome::Dismiss.icon(),
                    "Close the file",
                    &t,
                    cx.listener(move |ws, _, _, cx| {
                        cx.stop_propagation();
                        ws.close_file_tab(at, cx);
                    }),
                ))
        });
    h_flex()
        .id("pane-files")
        .test_support()
        .flex_none()
        .overflow_x_scroll()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(4.))
        .border_b_1()
        .border_color(t.line)
        .children(files)
        .into_any_element()
}

/// The Files tab: the row of open files, then the file shown: its path as a
/// breadcrumb with Open in editor, and the code under it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn tab(
    ws: &mut SessionView,
    window: &mut Window,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let t = *t;
    let mono = theme::mono(cx);
    if ws.pane.files.is_empty() {
        return super::empty(
            "No file open yet. A path in the conversation opens here.",
            &t,
        );
    }
    let strip = strip(ws, &t, cx);
    let Some(viewer) = ws.pane.files.front_file_mut() else {
        return strip;
    };
    let there = match &viewer.shown {
        Shown::Code { .. } => true,
        Shown::Problem { there, .. } => *there,
    };
    // `clients / app / src / bridge.rs`: the folders `muted`, the name `text`.
    let parts: Vec<&str> = viewer
        .path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let mut crumbs = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        let last = at + 1 == parts.len();
        if at > 0 {
            crumbs.push(
                div()
                    .flex_none()
                    .text_color(t.hint)
                    .child("/")
                    .into_any_element(),
            );
        }
        crumbs.push(
            div()
                .when(!last, |crumb| crumb.flex_shrink(1.).min_w_0().truncate())
                .when(last, gpui_kit::Styled::flex_none)
                .text_color(if last { t.text } else { t.muted })
                .child(SharedString::from((*part).to_string()))
                .into_any_element(),
        );
    }
    let head = h_flex()
        .id("pane-file-head")
        .test_support()
        .aria_label("File")
        .aria_value(viewer.path.clone())
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(16.))
        .py(px(6.))
        .border_b_1()
        .border_color(t.line)
        .slot(Slot::Ui, &t)
        .child(h_flex().flex_1().min_w_0().gap(px(6.)).children(crumbs))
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
        Shown::Code { editor, reveal } => {
            if let Some(step) = *reveal {
                *reveal = reveal_step(editor, step, t.size, cx);
                if reveal.is_some() {
                    // A notify during a draw asks for no frame: ask for the
                    // next one, in which the editor has caught up.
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
        .child(strip)
        .child(head)
        .child(body)
        .into_any_element()
}

/// One step of bringing the linked line into view; the step still to come.
fn reveal_step(
    editor: &Entity<EditorState>,
    step: Reveal,
    size: theme::TextSize,
    cx: &mut Context<SessionView>,
) -> Option<Reveal> {
    editor
        .update(cx, |state, cx| {
            let rows = state.visible_row_range()?.len().max(1);
            Some(match step {
                Reveal::Caret(start) => {
                    // The caret moves without the keyboard: the pane keeps it.
                    state.set_selected_range(start..start, cx);
                    Some(Reveal::Raise)
                }
                Reveal::Raise => {
                    // Scrolled just into view, the line is the last row shown;
                    // not scrolled, it was in view already and stays put.
                    let mut offset = state.scroll_offset();
                    if offset.y < px(0.) {
                        let row = px(Slot::Ui.line_at(size));
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "a pane shows a few dozen rows"
                        )]
                        let up = row * ((rows - 1 - rows / 3) as f32);
                        offset.y -= up;
                        state.set_scroll_offset(offset, cx);
                    }
                    None
                }
            })
        })
        // Not laid out yet: the same step at the next frame.
        .unwrap_or(Some(step))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file open in the pane that could not be shown: no editor needed.
    fn unshown(path: &str) -> Viewer {
        Viewer {
            path: path.to_string(),
            line: None,
            shown: Shown::Problem {
                why: "it is a test".to_string(),
                there: false,
            },
        }
    }

    /// A file opened again keeps its tab; closing the one shown shows the
    /// one before it, else the first; the arrows stop at the ends.
    #[test]
    fn open_files_keep_their_tabs_and_a_close_shows_a_neighbour() {
        let mut files = OpenFiles::default();
        assert_eq!(files.open(unshown("a.rs")), 0);
        assert_eq!(files.open(unshown("b.rs")), 1);
        assert_eq!(files.open(unshown("a.rs")), 0, "its own tab again");
        files.show(1);
        assert_eq!(files.beside(true), None, "the last");
        assert_eq!(files.beside(false), Some(0));
        assert!(files.close(1));
        assert_eq!(files.front(), Some(0));
        assert!(files.close(0));
        assert_eq!((files.front(), files.len()), (None, 0));
        assert!(!files.close(0), "nothing there");
    }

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
            ("it is not a file of the project".to_string(), false)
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
