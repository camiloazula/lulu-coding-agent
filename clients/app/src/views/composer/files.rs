//! The `@` list (`app.md` §9.14): an `@` that starts a word shows the
//! workspace's files and folders that what follows it matches, in a list
//! over the composer's top edge ([`super::composer_list`], the `/` list's),
//! while the text keeps the keyboard and is the filter. It follows the caret:
//! it is up while the caret is in the mention. `↑↓` move, `enter` or a press
//! writes the focused one in place of the mention as `@path ` with a space,
//! `⇥` without one; a folder is written `@dir/` and the list goes on inside
//! it. `esc` hides it until the text changes.
//!
//! What it lists and what a choice writes are the SDK's
//! ([`agent::file_picker::Picker`], driven inline, as the terminal drives it);
//! the app draws the rows and reads the files.

use std::ops::Range;
use std::path::PathBuf;

use agent::file_picker::{self, Completion, FileEntry, Follow, Pick};
use gpui_kit::component::input::Position;
use gpui_kit::{
    div, AnyElement, Context, HighlightStyle, Hsla, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window,
};

use super::composer_list::{self, ListBox};
use crate::icons::Chrome;
use crate::theme::{mono, tokens, TextRole, Tokens, Type as _, STRONG};
use crate::views::SessionView;

/// The `@` list's state: the SDK's [`agent::file_picker::Picker`], with the
/// workspace's files it lists from, and what the window keeps of the list
/// while it is open.
#[derive(Default)]
pub(in crate::views) struct FileMenu {
    picker: file_picker::Picker,
    scroll: composer_list::Scroll,
}

impl SessionView {
    /// Before the frame draws the `@` list: it is scrolled to its focused
    /// row ([`composer_list::Scroll::follow`]).
    pub(in crate::views) fn files_scroll_to_focus(&mut self) {
        if !self.files_open() {
            return;
        }
        let focus = self.composer.files.picker.focus();
        self.composer.files.scroll.follow(self, focus);
    }

    /// Whether the list shows now.
    pub fn files_open(&self) -> bool {
        self.composer.files.picker.is_open()
    }

    /// The paths the list shows now, in order.
    pub fn file_rows(&self) -> Vec<String> {
        self.composer
            .files
            .picker
            .rows()
            .iter()
            .map(|pick| pick.label.clone())
            .collect()
    }

    /// The focused row's place in [`Self::file_rows`].
    pub fn file_focus(&self) -> usize {
        self.composer.files.picker.focus()
    }

    /// Hand the list the workspace's files (a scan that finished): in a
    /// window with no agent, the files a test chose.
    pub fn set_file_index(&mut self, files: Vec<FileEntry>, cx: &mut Context<Self>) {
        self.composer.files.picker.set_index(files);
        self.files_follow(cx);
        cx.notify();
    }

    /// [`Self::set_file_index`] with the files of the project's other folders.
    pub fn set_file_scan(&mut self, scan: file_picker::Scan, cx: &mut Context<Self>) {
        self.composer.files.picker.set_scan(scan);
        self.files_follow(cx);
        cx.notify();
    }

    /// The text and the caret, in chars, as the picker counts it.
    fn text_and_caret(&self, cx: &gpui_kit::App) -> (String, usize) {
        let editor = self.composer.editor.read(cx);
        let text = editor.value().to_string();
        let caret = text
            .get(..editor.cursor())
            .map_or(text.chars().count(), |before| before.chars().count());
        (text, caret)
    }

    /// After an edit and on each frame (the caret may move without an edit):
    /// follow the text and the caret, showing the list on a mention and
    /// narrowing it, while nothing else is over the composer. A mention just
    /// started reads the workspace again, so a file made a moment ago is
    /// found.
    pub(in crate::views) fn files_follow(&mut self, cx: &mut Context<Self>) {
        let free = self.composer.open.is_none()
            && !self.palette.is_open()
            && !self.meter_card_open()
            && !self.lightbox_open()
            && !self.slash_open()
            && self.conversation.waiting.is_none();
        if !free {
            self.drop_files(cx);
            return;
        }
        let (text, caret) = self.text_and_caret(cx);
        let opened = self.composer.files.picker.follow(&text, caret) == Follow::Opened;
        // A window over an agent reads the files at every mention; one
        // without keeps what it was given.
        if opened && (self.link.is_some() || !self.composer.files.picker.has_index()) {
            self.scan_files(cx);
        }
    }

    /// Read the files of the workspace and of the other folders of its
    /// project off the window's thread (the SDK's walk, the one place files
    /// are listed) and hand them to the list.
    fn scan_files(&mut self, cx: &mut Context<Self>) {
        let root: PathBuf = self.folder().to_path_buf();
        let folders = self.project_folders();
        cx.spawn(async move |this, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move { file_picker::scan_project(&root, &folders) })
                .await;
            let _ = this.update(cx, |session_view, cx| session_view.set_file_scan(scan, cx));
        })
        .detach();
    }

    /// The folders the session works in, the ones its agent started with: a
    /// project saved since (the dialog, `config.yaml`) applies to the next
    /// session, and the agent could not read a file of a folder it does not
    /// have. The workspace alone for a window with no agent behind it, and
    /// for one whose folders were not handed over.
    fn project_folders(&self) -> Vec<PathBuf> {
        if self.link.is_none() || self.folders.run_folders().is_empty() {
            return vec![self.folder().to_path_buf()];
        }
        self.folders.run_folders().to_vec()
    }

    /// The folders the session's agent started with, the workspace first.
    pub fn set_run_folders(&mut self, folders: Vec<PathBuf>) {
        self.folders.set_run_folders(folders);
    }

    /// `↑` (negative) or `↓` while the list is up.
    pub(in crate::views) fn files_move(&mut self, by: isize, cx: &mut Context<Self>) {
        self.composer.files.picker.move_focus(by);
        cx.notify();
    }

    /// `enter` (`keep_typing`: a space after a file) or `⇥`: write the focused
    /// row in place of the mention; a folder keeps the list up inside it.
    pub(in crate::views) fn files_pick(
        &mut self,
        keep_typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, caret) = self.text_and_caret(cx);
        if let Some(done) = self.composer.files.picker.choose(&text, caret, keep_typing) {
            self.write_completion(&done, window, cx);
            self.files_follow(cx);
        }
        cx.notify();
    }

    /// A press on a row: write it as `enter` does.
    fn click_file(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.files.picker.focus_row(at);
        self.files_pick(true, window, cx);
    }

    /// Put what the SDK wrote into the text, the caret after it and the
    /// keyboard in it.
    fn write_completion(&mut self, done: &Completion, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.before.clone_from(&done.text);
        self.composer.editor.update(cx, |state, cx| {
            state.set_value(done.text.clone(), window, cx);
            state.set_cursor_position(position_of(done), window, cx);
            state.focus(window, cx);
        });
        self.edited(cx);
    }

    /// `esc` or `⌘W`: hide the list, the text as it is, until it changes.
    pub(in crate::views) fn close_files(&mut self, cx: &mut Context<Self>) {
        if self.drop_files(cx) {
            cx.notify();
        }
    }

    /// Hide the list when something else opens over the composer; whether it
    /// was up.
    pub(in crate::views) fn drop_files(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.composer.files.picker.is_open() {
            return false;
        }
        let text = self.composer.text(cx);
        self.composer.files.picker.close(&text);
        true
    }
}

/// Where the caret goes after `done`: its line and column (characters, as the
/// editor counts them).
fn position_of(done: &Completion) -> Position {
    let before: String = done.text.chars().take(done.cursor).collect();
    let line = before.matches('\n').count();
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count());
    Position::new(line as u32, column as u32)
}

/// The list over the composer, while it is up.
pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    if !session_view.files_open() {
        return None;
    }
    let picker = &session_view.composer.files.picker;
    let tokens = *tokens(cx);
    let focus = picker.focus();
    let rows: Vec<AnyElement> = picker
        .rows()
        .iter()
        .enumerate()
        .map(|(at, pick)| row(pick, at, at == focus, &tokens, cx))
        .collect();
    let list = ListBox {
        id: "files",
        scroll: &session_view.composer.files.scroll,
    };
    composer_list::over_composer(session_view, list, rows, window, &tokens)
}

/// One row: a folder's or a file's icon, then the path in mono, the folder it
/// sits in `muted` and the part the mention matched in `accent` bold.
fn row(
    pick: &Pick,
    at: usize,
    focused: bool,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let icon = if pick.is_dir {
        Chrome::Folder
    } else {
        Chrome::File
    };
    composer_list::row(
        SharedString::from(format!("files-row-{}", pick.path)),
        focused,
        tokens,
    )
    .on_click(
        cx.listener(move |session_view, _, window, cx| session_view.click_file(at, window, cx)),
    )
    .child(div().flex_none().child(icon.painted(tokens.hint)))
    .child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .code(TextRole::Body, tokens, mono(cx))
            .text_color(tokens.text)
            .child(marked(pick, tokens)),
    )
    .into_any_element()
}

/// A row's path: the folder it sits in in `muted`, the matched part bold.
fn marked(pick: &Pick, tokens: &Tokens) -> StyledText {
    let starts: Vec<usize> = pick
        .label
        .char_indices()
        .map(|(at, _)| at)
        .chain([pick.label.len()])
        .collect();
    let styles: Vec<Option<Hsla>> = (0..starts.len() - 1)
        .map(|at| {
            if pick.hits.contains(&at) {
                Some(tokens.accent)
            } else if at < pick.lead {
                Some(tokens.muted)
            } else {
                None
            }
        })
        .collect();
    let mut runs: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (at, colour) in styles.iter().enumerate() {
        let bold = pick.hits.contains(&at);
        if colour.is_none() && !bold {
            continue;
        }
        let range = starts[at]..starts[at + 1];
        let style = HighlightStyle {
            color: *colour,
            font_weight: bold.then_some(STRONG),
            ..HighlightStyle::default()
        };
        match runs.last_mut() {
            Some((last, kept)) if last.end == range.start && *kept == style => {
                last.end = range.end;
            }
            _ => runs.push((range, style)),
        }
    }
    StyledText::new(pick.label.clone()).with_highlights(runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(text: &str, cursor: usize) -> Completion {
        Completion {
            text: text.to_string(),
            cursor,
            reopens: false,
        }
    }

    #[test]
    fn the_caret_is_placed_by_line_and_column_in_characters() {
        let at = position_of(&done("one\nsee @é.md ", 12));
        assert_eq!((at.line, at.character), (1, 8));
        // A character of two UTF-16 units is one column.
        let after = position_of(&done("😀 @a.md b", 7));
        assert_eq!((after.line, after.character), (0, 7));
        let start = position_of(&done("@a", 0));
        assert_eq!((start.line, start.character), (0, 0));
    }
}
