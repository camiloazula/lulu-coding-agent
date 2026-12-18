//! The `/` list (`app.md` §9.13), the one way to pick a command into the
//! text: typing a slash at the start of the composer, or the Add menu's
//! Slash commands, shows the commands and skills that the word after the
//! slash matches, in a list over the composer's top edge, while the text
//! keeps the keyboard and is the filter (no field of its own). It follows
//! the caret: it is up while the caret is in that first word, so a command
//! can be put before words already written. `↑↓` move, `enter`, `⇥` or a
//! press puts the focused one in place of the word, `/mode ` with a space
//! and the caret after it, and runs nothing: `enter` again sends the line,
//! and a command line is a command (`crate::slash`). `esc` hides the list
//! until the next edit.
//!
//! What it lists and how it ranks them is the palette's
//! ([`crate::palette_entries::matching`] in [`PaletteScope::Commands`]); the word it
//! matches is the SDK's ([`agent::commands::verb_at`]).

use std::collections::HashMap;

use gpui_kit::{
    div, AnyElement, Context, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use super::composer_list::{self, ListBox};
use crate::palette_entries::{matching, PaletteEntry, PaletteGroup, PaletteRow, PaletteScope};
use crate::theme::{tokens, TextRole, Tokens, Type as _};
use crate::views::palette::marked;
use crate::views::SessionView;

/// The list while the caret is in a command word.
pub(in crate::views) struct SlashMenu {
    /// The commands and skills, read when the list came up.
    entries: Vec<PaletteEntry>,
    /// The word the rows were matched for.
    verb: String,
    /// What the word matches, best first.
    rows: Vec<PaletteRow>,
    focus: usize,
    scroll: composer_list::Scroll,
}

impl SlashMenu {
    fn new(entries: Vec<PaletteEntry>) -> Self {
        Self {
            entries,
            verb: String::new(),
            rows: Vec::new(),
            focus: 0,
            scroll: composer_list::Scroll::default(),
        }
    }

    /// Match `verb`, when it changed; the focus goes to the row it names
    /// whole, else the first.
    fn narrow(&mut self, verb: &str) {
        if self.verb == verb && !self.rows.is_empty() {
            return;
        }
        let (rows, focus) = matching(
            &self.entries,
            verb,
            PaletteScope::Commands,
            |_| String::new(),
            &HashMap::new(),
        );
        verb.clone_into(&mut self.verb);
        self.rows = rows;
        self.focus = focus;
    }
}

/// `text` with `command` (`/mode `, with its space) at its start: in place of
/// the word a leading slash starts, else before what is written, which
/// becomes its argument.
fn with_command(text: &str, command: &str) -> String {
    let rest = if text.starts_with('/') {
        text.find(char::is_whitespace).map_or("", |at| &text[at..])
    } else {
        text
    };
    format!("{command}{}", rest.trim_start())
}

impl SessionView {
    /// The list is up: the caret is in a command word that something matches.
    #[must_use]
    pub fn slash_open(&self) -> bool {
        self.composer
            .slash
            .as_ref()
            .is_some_and(|menu| !menu.rows.is_empty())
    }

    /// The labels the list shows, best first, and the focused one's index.
    #[must_use]
    pub fn slash_rows(&self) -> Option<(Vec<String>, usize)> {
        let menu = self
            .composer
            .slash
            .as_ref()
            .filter(|menu| !menu.rows.is_empty())?;
        Some((
            menu.rows.iter().map(|row| row.label.clone()).collect(),
            menu.focus,
        ))
    }

    /// The word the caret is in, if it is a command word.
    fn verb_at_caret(&self, cx: &gpui_kit::App) -> Option<String> {
        let editor = self.composer.editor.read(cx);
        let text = editor.value().to_string();
        agent::commands::verb_at(&text, editor.cursor()).map(str::to_string)
    }

    /// Whether the list may come up now: nothing else is over the composer
    /// and no question waits.
    fn slash_free(&self) -> bool {
        !self.palette.is_open() && !self.files_open() && self.conversation.waiting.is_none()
    }

    /// Bring the list up for the word the caret is in.
    fn show_slash(&mut self, verb: &str, cx: &mut Context<Self>) {
        if self.composer.slash.is_none() {
            let (entries, _) = self.palette_entries(cx);
            self.composer.slash = Some(SlashMenu::new(entries));
        }
        if let Some(menu) = self.composer.slash.as_mut() {
            menu.narrow(verb);
        }
        cx.notify();
    }

    /// The text changed (`before` is what it was): show, narrow or hide the
    /// list. Only an edit shows it, so a line put in by code (a recalled
    /// message) does not; once up, every change narrows it.
    pub(in crate::views) fn slash_after_edit(&mut self, before: &str, cx: &mut Context<Self>) {
        let Some(verb) = self.verb_at_caret(cx) else {
            self.close_slash(cx);
            return;
        };
        let typed = self.composer.text(cx) != before;
        if self.composer.slash.is_some() || (typed && self.slash_free()) {
            self.show_slash(&verb, cx);
        }
    }

    /// Each frame: the caret may have moved without the text changing (an
    /// arrow, a press in the text), so the list follows it, and goes when it
    /// leaves the word.
    pub(in crate::views) fn slash_follow_caret(&mut self, cx: &mut Context<Self>) {
        if self.composer.slash.is_none() {
            return;
        }
        match self.verb_at_caret(cx) {
            Some(verb) => {
                if let Some(menu) = self.composer.slash.as_mut() {
                    menu.narrow(&verb);
                }
            }
            None => self.composer.slash = None,
        }
    }

    /// The Add menu's Slash commands: a slash at the start of the text (before
    /// what is written, with a space), the caret after it and the list up.
    pub(in crate::views) fn open_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.text(cx);
        let line = if text.starts_with('/') {
            text
        } else if text.trim().is_empty() {
            "/".to_string()
        } else {
            format!("/ {}", text.trim_start())
        };
        self.set_text_caret_at(&line, 1, window, cx);
        self.composer_takes_keyboard(window, cx);
        if let Some(verb) = self.verb_at_caret(cx) {
            self.show_slash(&verb, cx);
        }
    }

    /// Hide the list until the next edit (`esc`).
    pub(in crate::views) fn close_slash(&mut self, cx: &mut Context<Self>) {
        if self.composer.slash.take().is_some() {
            cx.notify();
        }
    }

    /// `↑` or `↓` while the list is up: move its focus, round the ends.
    pub(in crate::views) fn slash_move(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(menu) = self.composer.slash.as_mut() else {
            return;
        };
        let count = menu.rows.len();
        if count == 0 {
            return;
        }
        menu.focus = if up {
            (menu.focus + count - 1) % count
        } else {
            (menu.focus + 1) % count
        };
        cx.notify();
    }

    /// `enter`, `⇥` or a press on row `at` (the focused one when `None`): put
    /// that command or skill in place of the word; nothing runs.
    pub(in crate::views) fn slash_pick(
        &mut self,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.composer.slash.take() else {
            return;
        };
        let at = at.unwrap_or(menu.focus);
        if let Some(command) = menu.rows.get(at).and_then(|row| row.completes.clone()) {
            self.put_command(&command, window, cx);
        }
        cx.notify();
    }

    /// Put `command` (`/mode `, with its space) at the start of the text, the
    /// caret after it and the keyboard in the text: in place of the word a
    /// leading slash starts, else before what is written (`⌘K`'s `⇥`).
    /// Nothing runs.
    pub(in crate::views) fn put_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = with_command(&self.composer.text(cx), command);
        self.set_text_caret_at(&line, command.len(), window, cx);
        // A press on a row leaves the keyboard in the text.
        self.composer_takes_keyboard(window, cx);
    }
}

/// The list over the composer, while it is up.
pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let menu = session_view
        .composer
        .slash
        .as_ref()
        .filter(|menu| !menu.rows.is_empty())?;
    let tokens = *tokens(cx);
    let rows: Vec<AnyElement> = menu
        .rows
        .iter()
        .enumerate()
        .map(|(at, row)| row_of(row, at, at == menu.focus, &tokens, cx))
        .collect();
    let list = ListBox {
        id: "slash-menu",
        scroll: &menu.scroll,
        focus: menu.focus,
    };
    composer_list::over_composer(session_view, list, rows, window, &tokens)
}

/// One row: the name with the typed letters marked, what it does in `muted`
/// cut to one line, and on the right `Skill` for a skill or a command's key.
fn row_of(
    row: &PaletteRow,
    at: usize,
    focused: bool,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let right = match row.group {
        PaletteGroup::Skills => Some("Skill".to_string()),
        _ => row.key.clone(),
    };
    composer_list::row(
        SharedString::from(format!("slash-row-{}", row.label)),
        focused,
        tokens,
    )
    .on_click(cx.listener(move |session_view, _, window, cx| {
        session_view.slash_pick(Some(at), window, cx);
    }))
    .child(
        div()
            .flex_none()
            .strong()
            .text_color(tokens.text)
            .child(marked(&row.label, &row.hits, tokens)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(tokens.muted)
            .child(row.description.clone()),
    )
    .children(right.map(|right| {
        div()
            .flex_none()
            .slot(TextRole::Meta, tokens)
            .text_color(tokens.hint)
            .child(right)
    }))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::with_command;

    #[test]
    fn a_command_takes_the_slash_word_and_keeps_what_follows() {
        assert_eq!(with_command("", "/mode "), "/mode ");
        assert_eq!(with_command("/", "/mode "), "/mode ");
        assert_eq!(with_command("/as why slow", "/aside "), "/aside why slow");
        assert_eq!(with_command("/ why slow", "/aside "), "/aside why slow");
        assert_eq!(with_command("why slow", "/aside "), "/aside why slow");
    }
}
