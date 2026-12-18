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
//!
//! A command line that is sent runs here too: `dispatch_slash` gives a
//! builtin to the window and any other verb (a skill) to the agent, and the
//! builtins that read the words after them read them here.

use std::collections::HashMap;
use std::sync::Arc;

use agent::capabilities_core::SlashOutcome;
use agent::commands::Builtin;
use agent::AgentOp;

use gpui_kit::{
    div, AnyElement, Context, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use super::composer_list::{self, ListBox};
use crate::keymap::Act;
use crate::nav_sections::NavSection;
use crate::palette_entries::{matching, PaletteEntry, PaletteGroup, PaletteRow, PaletteScope};
use crate::theme::{tokens, TextRole, Tokens, Type as _};
use crate::views::palette::marked;
use crate::views::{settings, SessionView};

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
    /// Before the frame draws the `/` list: it is scrolled to its focused
    /// row ([`composer_list::Scroll::follow`]).
    pub(in crate::views) fn slash_scroll_to_focus(&mut self) {
        if let Some(menu) = self
            .composer
            .slash
            .as_ref()
            .filter(|menu| !menu.rows.is_empty())
        {
            menu.scroll.follow(self, menu.focus);
        }
    }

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

    /// The row the open `/` list was last scrolled to, for a pin.
    #[cfg(test)]
    pub(in crate::views) fn slash_scrolled_to(&self) -> Option<usize> {
        self.composer
            .slash
            .as_ref()
            .and_then(|menu| menu.scroll.scrolled_to())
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

impl SessionView {
    /// Run a command line through the one dispatcher: a builtin by the
    /// window, any other verb (a skill) by the agent.
    pub(in crate::views) fn dispatch_slash(
        &mut self,
        verb: &str,
        arg: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Builtin::for_verb(verb) {
            // The terminal's name for the review pane: typed, it opens it on
            // the last step; it is not listed (`⇧⌘O` is the window's way).
            Some(Builtin::Expand) => self.expand(window, cx),
            Some(builtin) if builtin.scope().in_app() => {
                self.command(builtin, arg, window, cx);
            }
            // No verb takes this arm today: `/expand` is the one
            // terminal-only verb and has its own arm above
            // (`commands/tests.rs` holds the list). It is what the next one
            // says.
            Some(_) => self.notice(format!("/{verb} is the terminal's"), cx),
            None => self.agent_slash(verb, arg, cx),
        }
    }

    /// A builtin command with what was typed after it. The ones that take
    /// words read them; the rest are carried out as the menu and the palette
    /// carry them out (the tray's popovers take the choice themselves).
    pub(in crate::views) fn command(
        &mut self,
        builtin: Builtin,
        arg: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match builtin {
            Builtin::Aside => self.aside_command(arg, cx),
            Builtin::Skills => self.open_skills(arg, cx),
            Builtin::Plugins => settings::open_plugins(arg, cx),
            Builtin::Sandbox => self.sandbox_command(arg, cx),
            Builtin::Security => self.security_command(arg, cx),
            Builtin::Websearch if !arg.trim().is_empty() => self.websearch_command(arg, cx),
            Builtin::Title => self.title_command(arg, cx),
            Builtin::Copy => self.copy_command(arg, cx),
            // The dialog does what the terminal's words do: say so, and open it.
            Builtin::Project if !arg.trim().is_empty() => {
                self.say(agent::present::PROJECT_IN_APP, cx);
                self.run(Act::Command(builtin), window, cx);
            }
            _ => self.run(Act::Command(builtin), window, cx),
        }
    }

    /// `/security` (`agent::commands::security`): Settings › Security, or
    /// `keys keyring|env`, which saves where provider keys are kept (it applies
    /// at the next start) without opening it.
    pub(in crate::views) fn security_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        use agent::commands::security::{self, SecurityAsk};
        match security::parse(arg) {
            SecurityAsk::Open => self.open_security(cx),
            SecurityAsk::SetKeyStore { store, said } => {
                self.save_default(move |cfg| security::apply_key_store(cfg, store), cx);
                self.notice(said, cx);
            }
            SecurityAsk::Error(words) => self.notice(words, cx),
        }
    }

    /// Settings › Security, at the sandbox's switch: what `/security` and the
    /// bare `/sandbox` open.
    fn open_security(&mut self, cx: &mut Context<Self>) {
        settings::open(
            settings::Show {
                section: NavSection::opened_by(Builtin::Security),
                place: settings::SettingsTarget::Row(settings::PageRow {
                    id: gpui::ElementId::from(agent::capability_rows::setting_id(
                        agent::capabilities_core::sandbox::CAPABILITY,
                        agent::capabilities_core::sandbox::SANDBOX,
                    )),
                    field: None,
                    needs: settings::Needs::Nothing,
                }),
            },
            cx,
        );
    }

    /// `/sandbox` (`agent::commands::sandbox`): Settings › Security, on the
    /// sandbox's switch, or a switch set at once and saved as the default
    /// every session's next command runs under.
    pub(in crate::views) fn sandbox_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        use agent::commands::sandbox::{self, SandboxAsk};
        match sandbox::parse(arg, self.facts.config()) {
            SandboxAsk::Open => self.open_security(cx),
            SandboxAsk::Set { key, on, said } => {
                self.save_default(move |cfg| sandbox::apply(cfg, key, on), cx);
                self.notice(said, cx);
            }
            SandboxAsk::Say(words) | SandboxAsk::Error(words) => self.notice(words, cx),
        }
    }

    /// `/websearch <name>` (`agent::capability_rows::web_search_ask`, the
    /// terminal's and the editor's flow): choose the plugin or provider web
    /// search uses, saved as the default every session's next turn uses. With
    /// no name the command opens Settings › Integrations › Web search.
    fn websearch_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        use agent::capability_rows::{apply_web_search_choice, web_search_ask, WebSearchAsk};
        let open = |cx: &mut Context<Self>| {
            settings::open(
                settings::Show {
                    section: NavSection::opened_by(Builtin::Websearch),
                    place: settings::SettingsTarget::Top,
                },
                cx,
            );
        };
        // Before the agent's registry is there, the page is all there is.
        let Some(registry) = cx
            .try_global::<settings::Integrations>()
            .map(|integrations| Arc::clone(&integrations.registry))
        else {
            open(cx);
            return;
        };
        let folders = self.skills_at().folders;
        match web_search_ask(self.facts.config(), &registry, &folders, arg) {
            WebSearchAsk::Open => open(cx),
            WebSearchAsk::Choose { id, said } => {
                self.save_default(
                    move |cfg| {
                        apply_web_search_choice(cfg, &registry, &folders, &id);
                    },
                    cx,
                );
                self.notice(said, cx);
            }
            WebSearchAsk::Say(words) | WebSearchAsk::Error(words) => self.notice(words, cx),
        }
    }

    /// `/aside <question>`: a side question on a card, answered once and
    /// never saved unless you keep it. What a pasted chip in it stands for is
    /// what the side agent is asked; the card shows the words as typed.
    pub(in crate::views) fn aside_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        match agent::aside::question_pair(arg, |shown| self.expand_pastes(shown)) {
            Some((shown, asked)) => self.ask_aside(&shown, asked, cx),
            None => self.notice(agent::present::ASIDE_NEEDS_QUESTION.to_string(), cx),
        }
    }

    /// `/title <words>`: name the session, as the TUI's and an editor's do
    /// (`agent::title`); the sidebar lists it under the name once it is
    /// saved.
    pub(in crate::views) fn title_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.unavailable("/title", cx);
            return;
        };
        let (id, words) = (self.current.clone(), arg.to_string());
        let memory = Arc::clone(&link.memory);
        let named = link
            .bridge
            .run(async move { agent::title::set(memory.as_ref(), id.as_deref(), &words).await });
        cx.spawn(async move |this, cx| {
            let Ok(said) = named.await else {
                return;
            };
            let _ = this.update(cx, |session_view, cx| {
                let named = said.is_ok();
                session_view.notice(said.unwrap_or_else(|why| why.to_string()), cx);
                if named {
                    // The sidebar lists the session again, under its name.
                    session_view.listed.saved_again();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// `/archive`: put the session away and start a new one, as the terminal's
    /// does (`agent::sessions::archive_current`: the words and the refusal
    /// while its turn runs or waits are the SDK's; with nothing saved yet it
    /// says to send a message first). The saved session is kept, marked, and
    /// the view is cleared as `/clear` clears it.
    pub(in crate::views) fn archive_command(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.unavailable("/archive", cx);
            return;
        };
        let (id, running) = (self.current.clone(), self.conversation.running());
        let memory = Arc::clone(&link.memory);
        let archived = link.bridge.run(async move {
            agent::sessions::archive_current(memory.as_ref(), id.as_deref(), running).await
        });
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = archived.await else {
                return;
            };
            let _ = this.update(cx, |session_view, cx| match outcome {
                agent::sessions::SessionChange::Archived(said) => {
                    session_view.clear_now(cx);
                    session_view.say(said, cx);
                }
                other => session_view.notice(other.words().to_string(), cx),
            });
        })
        .detach();
    }

    /// `/retry`: only between turns; the agent runs it after the turn that
    /// is running otherwise, and a window has no queue for commands.
    pub(in crate::views) fn retry_command(&mut self, cx: &mut Context<Self>) {
        if self.conversation.running() {
            self.notice("/retry waits for the turn to end".to_string(), cx);
        } else {
            self.retry(cx);
        }
    }

    /// Run a command a capability adds (a skill) through the agent. Its
    /// outcome is a message to show or a prompt that starts a turn.
    fn agent_slash(&mut self, verb: &str, arg: &str, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.unavailable(&format!("/{verb}"), cx);
            return;
        };
        let (session_id, verb, arg) = (
            self.current.clone().unwrap_or_default(),
            verb.to_string(),
            arg.to_string(),
        );
        let op_tx = link.op_tx.clone();
        let asked = verb.clone();
        let outcome = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::Slash {
                    session_id,
                    verb,
                    arg,
                    reply,
                })
                .await
                .map_err(|_| crate::bridge::AskError::Stopped)?;
            answer
                .await
                .map_err(|_| crate::bridge::AskError::ReplyDropped)?
                .map_err(crate::bridge::AskError::Op)
        });
        cx.spawn(async move |this, cx| {
            let outcome = outcome.await;
            let _ = this.update(cx, |session_view, cx| match outcome {
                Ok(Ok(SlashOutcome::Chat(prompt))) => session_view.start_turn(prompt, cx),
                Ok(Ok(SlashOutcome::SysMsg(message))) => session_view.notice(message, cx),
                Ok(Ok(SlashOutcome::Unhandled)) => {
                    session_view.notice(format!("unknown command /{asked}"), cx);
                }
                Ok(Err(why)) => session_view.notice(why.to_string(), cx),
                Err(failed) => session_view.notice(failed.to_string(), cx),
            });
        })
        .detach();
    }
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
