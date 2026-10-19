//! The `@` file picker (`app.md` §9.14): a sheet on the popover shell, hung
//! from the composer's box, titled `Files` with the workspace it lists from.
//! Each row is a path, the folder it sits in muted and the part the typed
//! query matched bold, a folder ending in `/` with `folder` on the right.
//!
//! It never takes the keyboard: the text keeps it, so typing narrows the list
//! and `↑↓`, `tab`, `enter` and `esc` are the composer's keys, read ahead of
//! the editor while the picker shows ([`Workspace::files_open`]). What it
//! lists and what a choice writes is [`crate::files::Files`], the SDK's rules.

use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::input::Position;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, TestSupportExt as _, Window,
};

use super::popover::{shell, Side};
use super::Workspace;
use crate::keymap::{Context as KeyContext, BINDINGS};
use crate::theme::{mono, tokens, Tokens};
use agent::file_picker::{self, Completion, Follow, Pick};

/// The sheet's width: a popover's.
const WIDTH: f32 = 540.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 340.;
/// What the picker with a full list would like: the list, its title and keys.
pub(super) const WANTED: f32 = LIST_HEIGHT + 100.;

impl Workspace {
    /// Whether the picker shows now: it has rows, and nothing else has the
    /// keyboard or the room above the composer.
    pub fn files_open(&self) -> bool {
        self.composer.files.is_open()
            && self.composer.open.is_none()
            && self.palette.is_none()
            && !self.inspector_open()
            && self.conversation.waiting.is_none()
    }

    /// The paths the picker lists now, in order.
    pub fn file_rows(&self) -> Vec<String> {
        self.composer
            .files
            .rows()
            .iter()
            .map(|row| row.label.clone())
            .collect()
    }

    /// Hand the picker the workspace's files (a scan that finished): in a
    /// window with no agent, the files a test chose.
    pub fn set_file_index(&mut self, files: Vec<file_picker::FileEntry>, cx: &mut Context<Self>) {
        self.composer.files.set_index(files);
        self.follow_files(cx);
    }

    /// Let the picker follow the text and the caret: it opens on an `@`, narrows
    /// as the mention grows and closes when the caret leaves it.
    pub(super) fn follow_files(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.editor.read(cx);
        let text = editor.value().to_string();
        let cursor = text
            .get(..editor.cursor())
            .map_or(text.chars().count(), |before| before.chars().count());
        let was = self.files_open();
        let opened = self.composer.files.follow(&text, cursor) == Follow::Opened;
        // A window over an agent reads the files again at every mention (a file
        // made a moment ago is found); one without keeps what it was given.
        if opened && (self.link.is_some() || !self.composer.files.has_index()) {
            self.scan_files(cx);
        }
        if was != self.files_open() {
            cx.notify();
        }
    }

    /// Read the workspace's files off the window's thread (the SDK's walk, the
    /// one place files are listed) and hand them to the picker.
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

    /// `↑` or `↓` while the picker shows; whether it took the key.
    pub(super) fn files_move(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        if !self.files_open() {
            return false;
        }
        self.composer.files.move_focus(by);
        cx.notify();
        true
    }

    /// `tab` (`keep_typing` false) or `enter` while the picker shows: write the
    /// focused row into the text as an `@path` mention; whether it took the key.
    pub(super) fn choose_mention(
        &mut self,
        keep_typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.files_open() {
            return false;
        }
        let editor = self.composer.editor.read(cx);
        let text = editor.value().to_string();
        let cursor = text
            .get(..editor.cursor())
            .map_or(text.chars().count(), |before| before.chars().count());
        let Some(done) = self.composer.files.choose(&text, cursor, keep_typing) else {
            return false;
        };
        self.composer.editor.update(cx, |state, cx| {
            state.set_value(done.text.clone(), window, cx);
            state.set_cursor_position(position_of(&done), window, cx);
        });
        self.edited(cx);
        true
    }

    /// `esc` while the picker shows: close it, the text stays.
    pub(super) fn close_files(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.text(cx);
        self.composer.files.close(&text);
        cx.notify();
    }

    /// A press on a row: insert it and keep typing.
    fn click_file(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.files.focus_row(at);
        self.choose_mention(true, window, cx);
        self.composer_takes_keyboard(window, cx);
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

/// The sheet over the composer, if the picker shows.
pub(super) fn render(
    ws: &Workspace,
    fit: super::popover::Fit,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    if !ws.files_open() {
        return None;
    }
    let t = *tokens(cx);
    let files = &ws.composer.files;
    let folder = agent::present::folder(&ws.workspace, ws.clock.home().as_deref());
    let focus = files.focus();
    let rows: Vec<AnyElement> = files
        .rows()
        .iter()
        .enumerate()
        .map(|(at, pick)| {
            if at == focus {
                ws.composer.files_scroll.scroll_to_item(at);
            }
            row(pick, at, at == focus, &t, cx)
        })
        .collect();
    Some(
        shell("files", WIDTH, Side::Left, fit, &t)
            .test_support()
            .child(title_row(&folder, &t))
            .child(
                v_flex()
                    .id("files-list")
                    .test_support()
                    .px(px(14.))
                    .py(px(8.))
                    .max_h(px(LIST_HEIGHT))
                    .flex_shrink(1.)
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&ws.composer.files_scroll)
                    .children(rows),
            )
            .child(foot(&t))
            .into_any_element(),
    )
}

fn title_row(folder: &str, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("files-title")
        .flex_none()
        .test_support()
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

fn row(
    pick: &Pick,
    at: usize,
    focused: bool,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    h_flex()
        .id(SharedString::from(format!("files-row-{}", pick.path)))
        .test_support()
        .mx(px(-12.))
        .px(px(12.))
        .py(px(5.))
        .gap(px(10.))
        .rounded(px(4.))
        .font_family(mono(cx))
        .text_size(px(12.5))
        .cursor_pointer()
        .hover(|style| style.bg(t.raised))
        .when(focused, |el| el.bg(t.raised))
        .on_click(cx.listener(move |ws, _, window, cx| ws.click_file(at, window, cx)))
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

/// The keys row: the keymap's File picker rows.
fn foot(t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("files-foot")
        .flex_none()
        .test_support()
        .px(px(14.))
        .py(px(8.))
        .gap(px(14.))
        .border_t_1()
        .border_color(t.line)
        .text_size(px(12.))
        .text_color(t.hint)
        .children(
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
