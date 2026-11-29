//! The `@` file dialog (`app.md` §9.14): an overlay on the shell of §9.12,
//! centred in the window and shaped like the palette (§9.13): the filter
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

use agent::file_picker::{self, Completion, Entered, FileEntry, Pick, Picker};
use gpui_kit::component::input::Position;
use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, FocusHandle, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _,
    Window,
};
use std::cell::Cell;

use super::popover::{overlay, shell, Place};
use super::Workspace;
use crate::icons::{self, Chrome};
use crate::keymap::{Context as KeyContext, BINDINGS};
use crate::theme::{mono, tokens, Slot, Tokens, Type as _, STRONG};

/// The dialog's width.
const WIDTH: f32 = 640.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 340.;

/// What the window keeps of the dialog: where the keyboard and the list's
/// scroll are. The state (the filter, the rows, what is selected) is
/// [`Picker`]'s.
pub(super) struct DialogView {
    keyboard: FocusHandle,
    scroll: ScrollHandle,
    /// The row the list was last scrolled to, so a wheel scroll is not pulled
    /// back to the focus on the next frame.
    scrolled_to: Cell<Option<usize>>,
}

/// The filter as the folder it names and what is typed in it: `clients/ap` is
/// `clients/` and `ap`. The folder is drawn as a muted prefix, as a shell's
/// prompt is, so `←` and `→` visibly move it.
fn split_filter(filter: &str) -> (&str, &str) {
    filter.split_at(filter.rfind('/').map_or(0, |at| at + 1))
}

/// What a row says on its right: `folder · N files` (every file below it),
/// or a file's size.
fn value_of(pick: &Pick) -> String {
    if !pick.is_dir {
        return size_of(pick.len);
    }
    format!(
        "{} · {} {}",
        file_picker::FOLDER,
        pick.below,
        if pick.below == 1 { "file" } else { "files" }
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
        self.composer.files.is_dialog()
    }

    /// The paths the dialog lists now, in order.
    pub fn file_rows(&self) -> Vec<String> {
        self.composer
            .files
            .rows()
            .iter()
            .map(|pick| pick.label.clone())
            .collect()
    }

    /// The paths selected in the dialog, in the order they were.
    pub fn files_picked(&self) -> Vec<String> {
        self.composer
            .files
            .picked()
            .iter()
            .map(|picked| picked.path.clone())
            .collect()
    }

    /// What the dialog's filter says now.
    pub fn files_filter(&self) -> String {
        self.composer.files.query().to_string()
    }

    /// Hand the dialog the workspace's files (a scan that finished): in a
    /// window with no agent, the files a test chose.
    pub fn set_file_index(&mut self, files: Vec<FileEntry>, cx: &mut Context<Self>) {
        self.composer.files.set_index(files);
        cx.notify();
    }

    /// After an edit of the text (`before` is the text it replaced): open the
    /// dialog if the edit typed or pasted an `@` that starts a word, and give
    /// it the keyboard on the same frame, so no key reaches the composer
    /// first. A caret that moved into a mention, a recalled message and typing
    /// on in a mention `esc` closed start nothing.
    pub(super) fn files_after_edit(
        &mut self,
        before: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files_open() {
            return;
        }
        let editor = self.composer.editor.read(cx);
        let text = editor.value().to_string();
        let cursor = text
            .get(..editor.cursor())
            .map_or(text.chars().count(), |before| before.chars().count());
        if Picker::started_by_edit(before, &text, cursor).is_none() {
            return;
        }
        let free = self.composer.open.is_none()
            && self.palette.is_none()
            && !self.meter_card_open()
            && !self.lightbox_open()
            && self.conversation.waiting.is_none();
        if !free || !self.composer.files.open_dialog(&text, cursor) {
            return;
        }
        // A window over an agent reads the files again at every mention (a file
        // made a moment ago is found); one without keeps what it was given.
        if self.link.is_some() || self.composer.files.index().is_none() {
            self.scan_files(cx);
        }
        let view = DialogView {
            keyboard: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            scrolled_to: Cell::new(None),
        };
        window.focus(&view.keyboard, cx);
        self.composer.files_view = Some(view);
        cx.notify();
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
        let text = self.composer.text(cx);
        match event.keystroke.key.as_str() {
            "escape" => self.leave_files(true, window, cx),
            "up" => self.composer.files.move_focus(-1),
            "down" => self.composer.files.move_focus(1),
            "space" | " " => {
                let at = self.composer.files.focus();
                self.composer.files.toggle(at);
            }
            "right" => {
                self.composer.files.into_folder();
            }
            "left" => self.composer.files.up(),
            "enter" => {
                let entered = self.composer.files.enter(&text);
                self.files_entered(entered, window, cx);
            }
            // On an empty filter there is nothing to remove: back out, the
            // `@` kept, so the next one takes it away.
            "backspace" => {
                if !self.composer.files.backspace() {
                    self.leave_files(true, window, cx);
                }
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
                self.composer.files.type_str(&typed);
            }
        }
        cx.notify();
    }

    /// `tab`: write the focused file alone, the caret against it (a folder is
    /// gone into). The window binds `tab` to move the focus: the dialog takes
    /// it before that does.
    fn files_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.text(cx);
        let entered = self.composer.files.tab(&text);
        self.files_entered(entered, window, cx);
        cx.notify();
    }

    /// A press on a row: select it or let it go; a double press writes that
    /// row alone (the first press selected it, so the second lets it go).
    fn click_file(
        &mut self,
        at: usize,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if clicks < 2 {
            self.composer.files.toggle(at);
        } else {
            self.composer.files.toggle(at);
            let text = self.composer.text(cx);
            let entered = self.composer.files.write_row(&text, at);
            self.files_entered(entered, window, cx);
        }
        cx.notify();
    }

    /// Carry out what `enter`, `tab` or a double press wrote.
    fn files_entered(&mut self, entered: Entered, window: &mut Window, cx: &mut Context<Self>) {
        if let Entered::Wrote(done) = entered {
            self.composer.files_view = None;
            self.write_completion(&done, window, cx);
        }
    }

    /// Put what the SDK wrote into the text, the caret after it, and give the
    /// keyboard back to the composer.
    fn write_completion(&mut self, done: &Completion, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.before.clone_from(&done.text);
        self.composer.editor.update(cx, |state, cx| {
            state.set_value(done.text.clone(), window, cx);
            state.set_cursor_position(position_of(done), window, cx);
            state.focus(window, cx);
        });
        self.edited(cx);
    }

    /// `esc`, `backspace` on an empty filter, or a press on the scrim: close
    /// the dialog and write back what was typed after the `@`, the `@`
    /// kept (`keep_at`).
    pub(super) fn leave_files(
        &mut self,
        keep_at: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.composer.text(cx);
        let Some(done) = self.composer.files.leave(&text, keep_at) else {
            return;
        };
        self.composer.files_view = None;
        self.write_completion(&done, window, cx);
        cx.notify();
    }

    /// A press on the scrim, `⌘W` or `esc` from the ladder.
    pub(super) fn close_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_files(true, window, cx);
    }

    /// Take the dialog away when something else opens over it and has the
    /// keyboard: the text is as it was.
    pub(super) fn drop_files(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.composer.files.is_dialog() {
            return false;
        }
        let text = self.composer.text(cx);
        self.composer.files.close(&text);
        self.composer.files_view = None;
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
pub(super) fn render(
    ws: &Workspace,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let view = ws.composer.files_view.as_ref()?;
    let picker = &ws.composer.files;
    let t = *tokens(cx);
    let folder = agent::present::folder(&ws.workspace, ws.clock.home().as_deref());
    let focus = picker.focus();
    // Scroll to the focus when it moved, not on every frame: a wheel scroll
    // stays where it was put.
    if view.scrolled_to.get() != Some(focus) {
        view.scrolled_to.set(Some(focus));
        view.scroll.scroll_to_item(focus);
    }
    let rows: Vec<AnyElement> = picker
        .rows()
        .iter()
        .enumerate()
        .map(|(at, pick)| {
            row(
                pick,
                &value_of(pick),
                at,
                at == focus,
                picker.is_picked(&pick.path),
                &t,
                cx,
            )
        })
        .collect();
    let empty = if picker.index().is_none() {
        "reading the workspace's files…"
    } else {
        "No file matches."
    };
    let panel = shell("files", WIDTH, &t)
        .test_support()
        .key_context(crate::keymap::FILES)
        .track_focus(&view.keyboard)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.files_key(event, window, cx);
        }))
        .on_action(cx.listener(|ws, _: &IndentInline, window, cx| ws.files_tab(window, cx)))
        .on_action(cx.listener(|_, _: &OutdentInline, _, _| {}))
        .child(filter_row(picker.query(), &t, cx))
        .child(
            v_flex()
                .id("files-list")
                .test_support()
                .pb(px(6.))
                .max_h(px(LIST_HEIGHT))
                .flex_shrink(1.)
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&view.scroll)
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
        .child(foot(&folder, picker.picked().len(), &t));
    Some(overlay(
        "files",
        Place::Centre,
        panel,
        &t,
        window,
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
        .code(Slot::Filter, t, mono(cx))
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
                .child(
                    div()
                        .mx(px(1.))
                        .w(px(2.))
                        .h(px(Slot::Filter.size_at(t.size) + 2.))
                        .bg(t.accent),
                )
                .when(typed.is_empty(), |line| {
                    line.child(
                        div()
                            .ml(px(8.))
                            .slot(Slot::Ui, t)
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
        .test_support()
        .aria_expanded(picked)
        .px(px(14.))
        .py(px(7.))
        .gap(px(10.))
        .items_center()
        .code(Slot::Body, t, mono(cx))
        .cursor_pointer()
        .hover(|style| style.bg(t.raised))
        .when(focused, |el| el.bg(t.raised))
        .on_click(cx.listener(move |ws, event: &ClickEvent, window, cx| {
            ws.click_file(at, event.click_count(), window, cx);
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
                .slot(Slot::Meta, t)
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
        .slot(Slot::Meta, t)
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
                                .strong()
                                .slot(Slot::Meta, t)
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
    fn a_row_says_the_files_in_a_folder_or_a_files_size() {
        let row = |is_dir, len, below| Pick {
            path: String::new(),
            label: String::new(),
            lead: 0,
            hits: Vec::new(),
            is_dir,
            len,
            below,
        };
        assert_eq!(value_of(&row(true, 0, 2)), "folder · 2 files");
        assert_eq!(value_of(&row(true, 0, 1)), "folder · 1 file");
        assert_eq!(value_of(&row(false, 1, 0)), "1 B");
    }

    #[test]
    fn the_caret_is_placed_by_line_and_utf16_column() {
        let at = position_of(&done("one\nsee @é.md ", 12));
        assert_eq!((at.line, at.character), (1, 8));
        let start = position_of(&done("@a", 0));
        assert_eq!((start.line, start.character), (0, 0));
    }
}
