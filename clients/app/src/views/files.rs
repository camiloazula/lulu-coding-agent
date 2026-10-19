//! The `@` file dialog (`app.md` §9.14): an overlay on the shell of §9.12,
//! centred over the session, titled `Files` with the workspace it lists from.
//! It has a filter of its own, a checkbox column and a footer that counts what
//! is selected. Each row is a path, the folder it sits in muted and the part
//! the filter matched bold, a folder ending in `/` with `folder` on the right.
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
use crate::icons;
use crate::keymap::{Context as KeyContext, BINDINGS};
use crate::theme::{mono, tokens, Tokens};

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
        let entries = index.map_or_else(Vec::new, |index| {
            file_picker::query_files(&index, &dialog.filter, LIMIT)
        });
        dialog.picks = entries
            .iter()
            .map(|entry| file_picker::pick(entry, &dialog.filter))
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
        .child(title_row(&folder, &t))
        .child(filter_row(&dialog.filter, &t, cx))
        .child(
            v_flex()
                .id("files-list")
                .test_support()
                .px(px(14.))
                .pb(px(8.))
                .max_h(px(LIST_HEIGHT))
                .flex_shrink(1.)
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&dialog.scroll)
                .when(rows.is_empty(), |list| {
                    list.child(div().py(px(10.)).text_color(t.muted).child(empty))
                })
                .children(rows),
        )
        .child(foot(dialog.picked.len(), &t));
    Some(overlay(
        "files",
        Place::Centre,
        panel,
        &t,
        cx.listener(|ws, _, window, cx| ws.close_files(window, cx)),
    ))
}

fn title_row(folder: &str, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("files-title")
        .test_support()
        .flex_none()
        .px(px(14.))
        .py(px(10.))
        .gap(px(10.))
        .border_b_1()
        .border_color(t.line)
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Files"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(t.hint)
                .child(format!("in {folder}")),
        )
}

/// The filter: `filter`, the text so far and the caret, as a popover's.
fn filter_row(filter: &str, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    let caret = div().w(px(7.)).h(px(15.)).bg(t.accent);
    h_flex()
        .id("files-filter")
        .test_support()
        .flex_none()
        .px(px(14.))
        .pt(px(10.))
        .pb(px(4.))
        .gap(px(10.))
        .font_family(mono(cx))
        .text_size(px(12.5))
        .child(div().text_color(t.hint).child("filter"))
        .child(if filter.is_empty() {
            h_flex()
                .gap(px(6.))
                .child(caret)
                .child(
                    div()
                        .text_color(t.hint)
                        .child("a name, or a folder ending in /"),
                )
                .into_any_element()
        } else {
            h_flex()
                .child(div().text_color(t.text).child(filter.to_string()))
                .child(caret)
                .into_any_element()
        })
}

fn row(
    pick: &Pick,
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
        .mx(px(-12.))
        .px(px(12.))
        .py(px(5.))
        .gap(px(10.))
        .items_center()
        .rounded(px(4.))
        .font_family(mono(cx))
        .text_size(px(12.5))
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
                .size(px(14.))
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
        .when(pick.is_dir, |el| {
            el.child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(t.hint)
                    .child(file_picker::FOLDER),
            )
        })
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
                Some(t.text)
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

/// The footer: what is selected, then the keymap's Files rows.
fn foot(selected: usize, t: &Tokens) -> impl IntoElement {
    v_flex()
        .id("files-foot")
        .test_support()
        .flex_none()
        .px(px(14.))
        .py(px(8.))
        .gap(px(6.))
        .border_t_1()
        .border_color(t.line)
        .text_size(px(12.))
        .text_color(t.hint)
        .child(
            div()
                .id("files-count")
                .test_support()
                .h(px(16.))
                .child(if selected == 0 {
                    "none selected · enter inserts the focused file".to_string()
                } else {
                    format!("{selected} selected · enter inserts")
                }),
        )
        .child(
            h_flex().gap(px(14.)).children(
                BINDINGS
                    .iter()
                    .filter(|binding| binding.context == KeyContext::Files)
                    .map(|binding| {
                        h_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.text)
                                    .child(binding.label()),
                            )
                            .child(binding.word().to_lowercase())
                    }),
            ),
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
    fn the_caret_is_placed_by_line_and_utf16_column() {
        let at = position_of(&done("one\nsee @é.md ", 12));
        assert_eq!((at.line, at.character), (1, 8));
        let start = position_of(&done("@a", 0));
        assert_eq!((start.line, start.character), (0, 0));
    }
}
