//! The `@` file dialog (`app.md` §9.14): an overlay on the shell of §9.12,
//! centred over the session and shaped like the palette (§9.13): the filter
//! first and largest, a search icon and the folder it is in as a muted prefix,
//! then a checkbox column, and a footer with the workspace and what is
//! selected on the left and the keys on the right. Each row is a path, the
//! folder it sits in muted and the part the filter matched in `accent` bold,
//! with `folder · N files` or a file's size on the right.
//!
//! `@` at the start of a word opens it and the keyboard is its own: what
//! follows the `@` is the filter to begin with, `space` selects, `→` goes into
//! a folder, `←` up, `enter` writes every file selected (the focused one when
//! none is) into the text as `@path` mentions and `esc` closes it with the
//! text as it was. What it lists is the SDK's ([`agent::file_picker`]); the
//! selection is the app's.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use agent::file_picker::{self, Completion, FileEntry, Pick};
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::input::Position;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, FocusHandle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _,
    Window,
};

use super::popover::{overlay, shell, Place};
use super::Workspace;
use crate::icons::{self, Chrome};
use crate::keymap::{Context as KeyContext, BINDINGS};
use crate::theme::{mono, tokens, Tokens, FILTER_SIZE};

/// The dialog's width.
const WIDTH: f32 = 640.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 340.;
/// The most rows a filter lists: the list scrolls, so well past the TUI's 20.
const LIMIT: usize = 200;

/// What the dialog holds while it is open.
pub(super) struct Dialog {
    /// Where the `@` is in the composer's text, and where the caret was when
    /// it opened, in chars: what a choice replaces.
    at: usize,
    end: usize,
    filter: String,
    picks: Vec<Pick>,
    /// What each of `picks` says on its right: `folder · 12 files` or a size.
    values: Vec<String>,
    focus: usize,
    /// What is selected, in the order it was, with whether it is a folder.
    picked: Vec<(String, bool)>,
    keyboard: FocusHandle,
    scroll: ScrollHandle,
    /// The keyboard is yet to be handed to it (a render does that).
    unfocused: bool,
}

impl Dialog {
    fn toggle(&mut self, at: usize) {
        let Some(pick) = self.picks.get(at) else {
            return;
        };
        match self.picked.iter().position(|(path, _)| *path == pick.path) {
            Some(place) => {
                self.picked.remove(place);
            }
            None => self.picked.push((pick.path.clone(), pick.is_dir)),
        }
    }

    fn is_picked(&self, path: &str) -> bool {
        self.picked.iter().any(|(picked, _)| picked == path)
    }
}

/// The folder above what `filter` names: `clients/cli/` is `clients/`, and
/// anything with no folder in it is the top.
fn up_from(filter: &str) -> String {
    let trimmed = filter.trim_end_matches('/');
    trimmed
        .rfind('/')
        .map_or_else(String::new, |at| trimmed[..=at].to_string())
}

/// The filter as the folder it names and what is typed in it: `clients/ap` is
/// `clients/` and `ap`. The folder is drawn as a muted prefix, as a shell's
/// prompt is, so `←` and `→` visibly move it.
fn split_filter(filter: &str) -> (&str, &str) {
    filter.split_at(filter.rfind('/').map_or(0, |at| at + 1))
}

/// What a row says on its right: `folder · N files` (every file below it in
/// the index), or a file's size.
fn value_of(entry: &FileEntry, index: &[FileEntry]) -> String {
    if !entry.is_dir {
        return size_of(entry.len);
    }
    let below = format!("{}/", entry.rel_path);
    let files = index
        .iter()
        .filter(|other| !other.is_dir && other.rel_path.starts_with(&below))
        .count();
    format!(
        "{} · {files} {}",
        file_picker::FOLDER,
        if files == 1 { "file" } else { "files" }
    )
}

/// A size as a person reads it: `812 B`, `4.1 KB`, `2.3 MB`.
fn size_of(len: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if len < 1024 {
        return format!("{len} B");
    }
    let mut value = len as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

impl Workspace {
    /// Whether the dialog shows now.
    pub fn files_open(&self) -> bool {
        self.composer.dialog.is_some()
    }

    /// The paths the dialog lists now, in order.
    pub fn file_rows(&self) -> Vec<String> {
        self.composer
            .dialog
            .as_ref()
            .map(|dialog| dialog.picks.iter().map(|pick| pick.label.clone()).collect())
            .unwrap_or_default()
    }

    /// The paths selected in the dialog, in the order they were.
    pub fn files_picked(&self) -> Vec<String> {
        self.composer
            .dialog
            .as_ref()
            .map(|dialog| dialog.picked.iter().map(|(path, _)| path.clone()).collect())
            .unwrap_or_default()
    }

    /// What the dialog's filter says now.
    pub fn files_filter(&self) -> String {
        self.composer
            .dialog
            .as_ref()
            .map(|dialog| dialog.filter.clone())
            .unwrap_or_default()
    }

    /// Hand the dialog the workspace's files (a scan that finished): in a
    /// window with no agent, the files a test chose.
    pub fn set_file_index(&mut self, files: Vec<FileEntry>, cx: &mut Context<Self>) {
        self.composer.file_index = Some(Arc::new(files));
        self.list_files();
        self.follow_files(cx);
        cx.notify();
    }

    /// Let the dialog follow the text and the caret: it opens when an `@` that
    /// starts a word is typed, unless `esc` closed it for that very mention.
    pub(super) fn follow_files(&mut self, cx: &mut Context<Self>) {
        if self.composer.dialog.is_some() {
            return;
        }
        let editor = self.composer.editor.read(cx);
        let text = editor.value().to_string();
        let cursor = text
            .get(..editor.cursor())
            .map_or(text.chars().count(), |before| before.chars().count());
        let Some((at, query)) = file_picker::detect_at_mention(&text, cursor) else {
            self.composer.dismissed = None;
            return;
        };
        let starts_word = at == 0 || text.chars().nth(at - 1).is_some_and(char::is_whitespace);
        let free = self.composer.open.is_none()
            && self.palette.is_none()
            && !self.inspector_open()
            && self.conversation.waiting.is_none();
        if !starts_word || !free || self.composer.dismissed == Some(at) {
            return;
        }
        // A window over an agent reads the files again at every mention (a file
        // made a moment ago is found); one without keeps what it was given.
        if self.link.is_some() || self.composer.file_index.is_none() {
            self.scan_files(cx);
        }
        self.composer.dialog = Some(Dialog {
            at,
            end: cursor,
            filter: query,
            picks: Vec::new(),
            values: Vec::new(),
            focus: 0,
            picked: Vec::new(),
            keyboard: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            unfocused: true,
        });
        self.list_files();
        cx.notify();
    }

    /// The keyboard goes to the dialog the render after it opened.
    pub(super) fn focus_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self
            .composer
            .dialog
            .as_mut()
            .filter(|dialog| dialog.unfocused)
        {
            dialog.unfocused = false;
            window.focus(&dialog.keyboard, cx);
        }
    }

    /// Make the dialog's rows again, for its filter.
    fn list_files(&mut self) {
        let index = self.composer.file_index.clone();
        let Some(dialog) = self.composer.dialog.as_mut() else {
            return;
        };
        let entries = index.as_ref().map_or_else(Vec::new, |index| {
            file_picker::query_files(index, &dialog.filter, LIMIT)
        });
        dialog.picks = entries
            .iter()
            .map(|entry| file_picker::pick(entry, &dialog.filter))
            .collect();
        dialog.values = entries
            .iter()
            .map(|entry| value_of(entry, index.as_deref().map_or(&[][..], Vec::as_slice)))
            .collect();
        dialog.focus = dialog.focus.min(dialog.picks.len().saturating_sub(1));
    }

    /// Read the workspace's files off the window's thread (the SDK's walk, the
    /// one place files are listed) and hand them to the dialog.
    fn scan_files(&mut self, cx: &mut Context<Self>) {
        let root: PathBuf = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { file_picker::scan_files(&root) })
                .await;
            let _ = this.update(cx, |ws, cx| ws.set_file_index(files, cx));
        })
        .detach();
    }

    /// A key while the dialog has the keyboard.
    pub(super) fn files_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let modifiers = &event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "escape" => self.close_files(window, cx),
            "up" => self.files_move(-1),
            "down" => self.files_move(1),
            "space" | " " => self.files_toggle(None),
            "right" => self.files_into(),
            "left" => self.files_up(),
            "enter" => self.files_insert(window, cx),
            "backspace" => {
                if let Some(dialog) = self.composer.dialog.as_mut() {
                    dialog.filter.pop();
                    dialog.focus = 0;
                }
                self.list_files();
            }
            _ if modifiers.platform || modifiers.control => {}
            _ => {
                let typed: String = event
                    .keystroke
                    .key_char
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .collect();
                if let Some(dialog) = self.composer.dialog.as_mut().filter(|_| !typed.is_empty()) {
                    dialog.filter.push_str(&typed);
                    dialog.focus = 0;
                }
                self.list_files();
            }
        }
        cx.notify();
    }

    fn files_move(&mut self, by: isize) {
        if let Some(dialog) = self.composer.dialog.as_mut() {
            let last = dialog.picks.len().saturating_sub(1);
            dialog.focus = dialog.focus.saturating_add_signed(by).min(last);
        }
    }

    /// `space`, or a press on a row `at`: select it or let it go.
    fn files_toggle(&mut self, at: Option<usize>) {
        if let Some(dialog) = self.composer.dialog.as_mut() {
            let at = at.unwrap_or(dialog.focus);
            dialog.focus = at.min(dialog.picks.len().saturating_sub(1));
            dialog.toggle(at);
        }
    }

    /// A double press on a row: it is the focused one, as `enter` takes it.
    fn files_toggle_focus(&mut self, at: usize) {
        if let Some(dialog) = self.composer.dialog.as_mut() {
            dialog.focus = at.min(dialog.picks.len().saturating_sub(1));
        }
    }

    /// `→`: go into the focused folder.
    fn files_into(&mut self) {
        let Some(dialog) = self.composer.dialog.as_mut() else {
            return;
        };
        let Some(folder) = dialog.picks.get(dialog.focus).filter(|pick| pick.is_dir) else {
            return;
        };
        dialog.filter = format!("{}/", folder.path);
        dialog.focus = 0;
        self.list_files();
    }

    /// `←`: up to the folder above.
    fn files_up(&mut self) {
        if let Some(dialog) = self.composer.dialog.as_mut() {
            dialog.filter = up_from(&dialog.filter);
            dialog.focus = 0;
        }
        self.list_files();
    }

    /// `enter`: write what is selected into the text as `@path` mentions, in
    /// the order it was selected, with a space after. With nothing selected,
    /// the focused row: a file is written, a folder is gone into.
    fn files_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.composer.dialog.as_ref() else {
            return;
        };
        let chosen: Vec<(String, bool)> = if dialog.picked.is_empty() {
            match dialog.picks.get(dialog.focus) {
                Some(pick) if pick.is_dir => {
                    self.files_into();
                    return;
                }
                Some(pick) => vec![(pick.path.clone(), false)],
                None => return,
            }
        } else {
            dialog.picked.clone()
        };
        let (at, end) = (dialog.at, dialog.end);
        self.composer.dialog = None;
        self.composer.dismissed = None;
        let mentions: Vec<String> = chosen
            .iter()
            .map(|(path, is_dir)| {
                format!(
                    "{}{}",
                    file_picker::mention(path),
                    if *is_dir { "/" } else { "" }
                )
            })
            .collect();
        let insert = format!("{} ", mentions.join(" "));
        let text = self.composer.text(cx);
        let chars: Vec<char> = text.chars().collect();
        let head: String = chars[..at.min(chars.len())].iter().collect();
        let tail: String = chars[end.min(chars.len()).max(at.min(chars.len()))..]
            .iter()
            .collect();
        let done = Completion {
            cursor: head.chars().count() + insert.chars().count(),
            text: format!("{head}{insert}{tail}"),
            reopens: false,
        };
        self.composer.editor.update(cx, |state, cx| {
            state.set_value(done.text.clone(), window, cx);
            state.set_cursor_position(position_of(&done), window, cx);
            state.focus(window, cx);
        });
        self.edited(cx);
    }

    /// `esc`, or a press on the scrim: close the dialog, the text as it was,
    /// and not again for this mention until the caret leaves it.
    pub(super) fn close_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drop_files() {
            self.composer
                .editor
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }
    }

    /// Take the dialog away when the text already has the keyboard.
    pub(super) fn drop_files(&mut self) -> bool {
        let Some(dialog) = self.composer.dialog.take() else {
            return false;
        };
        self.composer.dismissed = Some(dialog.at);
        true
    }
}

/// Where the caret goes after `done`: its line and column (UTF-16 units, as
/// the editor counts them).
fn position_of(done: &Completion) -> Position {
    let before: String = done.text.chars().take(done.cursor).collect();
    let line = before.matches('\n').count();
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.encode_utf16().count());
    Position::new(line as u32, column as u32)
}

/// The dialog over the session, if it is open.
pub(super) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let dialog = ws.composer.dialog.as_ref()?;
    let t = *tokens(cx);
    let folder = agent::present::folder(&ws.workspace, ws.clock.home().as_deref());
    let rows: Vec<AnyElement> = dialog
        .picks
        .iter()
        .enumerate()
        .map(|(at, pick)| {
            if at == dialog.focus {
                dialog.scroll.scroll_to_item(at);
            }
            row(
                pick,
                dialog.values.get(at).map_or("", String::as_str),
                at,
                at == dialog.focus,
                dialog.is_picked(&pick.path),
                &t,
                cx,
            )
        })
        .collect();
    let empty = if ws.composer.file_index.is_none() {
        "reading the workspace's files…"
    } else {
        "No file matches."
    };
    let panel = shell("files", WIDTH, &t)
        .test_support()
        .key_context("Files")
        .track_focus(&dialog.keyboard)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.files_key(event, window, cx);
        }))
        .child(filter_row(&dialog.filter, &t, cx))
        .child(
            v_flex()
                .id("files-list")
                .test_support()
                .pb(px(6.))
                .max_h(px(LIST_HEIGHT))
                .flex_shrink(1.)
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&dialog.scroll)
                .when(rows.is_empty(), |list| {
                    list.child(
                        div()
                            .px(px(14.))
                            .py(px(10.))
                            .text_color(t.muted)
                            .child(empty),
                    )
                })
                .children(rows),
        )
        .child(foot(&folder, dialog.picked.len(), &t));
    Some(overlay(
        "files",
        Place::Centre,
        panel,
        &t,
        cx.listener(|ws, _, window, cx| ws.close_files(window, cx)),
    ))
}

/// The filter, the first and largest thing in the dialog: a search icon in
/// `hint`, the folder it is in as a `hint` prefix, the text typed so far, the
/// caret, and the placeholder in `hint` while nothing is typed.
fn filter_row(filter: &str, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    let (folder, typed) = split_filter(filter);
    h_flex()
        .id("files-filter")
        .test_support()
        .flex_none()
        .px(px(14.))
        .py(px(12.))
        .gap(px(10.))
        .items_center()
        .border_b_1()
        .border_color(t.line)
        .font_family(mono(cx))
        .text_size(px(FILTER_SIZE))
        .child(Chrome::Search.painted(t.hint))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .when(!folder.is_empty(), |line| {
                    line.child(
                        div()
                            .id("files-folder")
                            .test_support()
                            .text_color(t.hint)
                            .child(folder.to_string()),
                    )
                })
                .when(!typed.is_empty(), |line| {
                    line.child(div().text_color(t.text).child(typed.to_string()))
                })
                .child(div().mx(px(1.)).w(px(2.)).h(px(17.)).bg(t.accent))
                .when(typed.is_empty(), |line| {
                    line.child(
                        div()
                            .ml(px(8.))
                            .text_size(px(13.))
                            .text_color(t.hint)
                            .child("a name, or a folder ending in /"),
                    )
                }),
        )
}

fn row(
    pick: &Pick,
    value: &str,
    at: usize,
    focused: bool,
    picked: bool,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    h_flex()
        .id(SharedString::from(format!("files-row-{}", pick.path)))
        .on_double_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
            ws.files_toggle_focus(at);
            ws.files_insert(window, cx);
            cx.notify();
        }))
        .test_support()
        .aria_expanded(picked)
        .px(px(14.))
        .py(px(7.))
        .gap(px(10.))
        .items_center()
        .font_family(mono(cx))
        .text_size(px(13.))
        .cursor_pointer()
        .hover(|style| style.bg(t.raised))
        .when(focused, |el| el.bg(t.raised))
        .on_click(cx.listener(move |ws, event: &ClickEvent, _, cx| {
            // The first press of a double click selects, the second inserts.
            if event.click_count() < 2 {
                ws.files_toggle(Some(at));
                cx.notify();
            }
        }))
        .child(
            div()
                .size(px(15.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .border_1()
                .border_color(if picked { t.accent } else { t.hint })
                .when(picked, |boxed| boxed.bg(t.accent))
                .when(picked, |boxed| boxed.child(icons::tick(t.bg))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.text)
                .child(marked(pick, t)),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(t.hint)
                .child(value.to_string()),
        )
        .into_any_element()
}

/// A row's path: the folder it sits in in `muted`, the matched part bold.
fn marked(pick: &Pick, t: &Tokens) -> StyledText {
    let starts: Vec<usize> = pick
        .label
        .char_indices()
        .map(|(at, _)| at)
        .chain([pick.label.len()])
        .collect();
    let styles: Vec<Option<Hsla>> = (0..starts.len() - 1)
        .map(|at| {
            if pick.hits.contains(&at) {
                Some(t.accent)
            } else if at < pick.lead {
                Some(t.muted)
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
            font_weight: bold.then_some(FontWeight::BOLD),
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

/// The footer: the workspace the dialog lists from and what is selected on
/// the left (cut from the left when long), the keymap's Files rows on the
/// right.
fn foot(folder: &str, selected: usize, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("files-foot")
        .test_support()
        .flex_none()
        .px(px(14.))
        .py(px(10.))
        .gap(px(18.))
        .items_center()
        .border_t_1()
        .border_color(t.line)
        .text_size(px(12.))
        .text_color(t.hint)
        .child(
            // The folder gives way from its left; the count is always read.
            h_flex()
                .id("files-where")
                .test_support()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .child(format!("in {folder}")),
                )
                .when(selected > 0, |line| {
                    line.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .child(format!(" · {selected} selected")),
                    )
                }),
        )
        .children(
            BINDINGS
                .iter()
                .filter(|binding| binding.context == KeyContext::Files)
                .map(|binding| {
                    h_flex()
                        .flex_none()
                        .gap(px(4.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(11.))
                                .text_color(t.text)
                                .child(binding.label()),
                        )
                        .child(binding.word().to_lowercase())
                }),
        )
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
    fn the_filter_splits_into_its_folder_and_what_is_typed() {
        assert_eq!(split_filter("clients/ap"), ("clients/", "ap"));
        assert_eq!(split_filter("clients/"), ("clients/", ""));
        assert_eq!(split_filter("a/b/c"), ("a/b/", "c"));
        assert_eq!(split_filter("tui"), ("", "tui"));
        assert_eq!(split_filter(""), ("", ""));
    }

    #[test]
    fn a_size_reads_as_a_person_would_say_it() {
        assert_eq!(size_of(0), "0 B");
        assert_eq!(size_of(812), "812 B");
        assert_eq!(size_of(4198), "4.1 KB");
        assert_eq!(size_of(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn a_folder_counts_the_files_below_it() {
        let file = |path: &str, len| FileEntry {
            rel_path: path.to_string(),
            name: path.to_string(),
            is_dir: false,
            len,
        };
        let folder = |path: &str| FileEntry {
            rel_path: path.to_string(),
            name: path.to_string(),
            is_dir: true,
            len: 0,
        };
        let index = [
            folder("app"),
            folder("app/src"),
            file("app/a.rs", 1),
            file("app/src/b.rs", 1),
            file("apple.rs", 1),
        ];
        assert_eq!(value_of(&index[0], &index), "folder · 2 files");
        assert_eq!(value_of(&index[1], &index), "folder · 1 file");
        assert_eq!(value_of(&index[4], &index), "1 B");
    }

    #[test]
    fn the_caret_is_placed_by_line_and_utf16_column() {
        let at = position_of(&done("one\nsee @é.md ", 12));
        assert_eq!((at.line, at.character), (1, 8));
        let start = position_of(&done("@a", 0));
        assert_eq!((start.line, start.character), (0, 0));
    }
}
