//! What the window does when asked: the one dispatcher every route into a
//! command goes through (the menu bar, the keys, the palette and a
//! `/command` typed in the composer), and the keys the window takes before
//! the composer does (`/` and `?` in an empty one). The palette over it is
//! `palette_host.rs`'s. `/skills`, `/clear` and `/copy` do what the terminal
//! does with them, through the SDK (`agent::present` says what they did);
//! the conversation is cleared by the reducer, on the agent's
//! `SessionCleared`.

use agent::commands::Builtin;
use agent::AgentOp;
use gpui_kit::{App, ClipboardItem, Context, Focusable as _, KeyDownEvent, Window};
use tokio::sync::mpsc::error::TrySendError;

use crate::help_sections::HelpSection;
use crate::keymap::{typed_text, Act, Do};
use crate::nav_sections::{opens_settings, NavSection};
use crate::views::{help, settings, SessionView, TrayFact};

/// What the agent did with a `/clear`.
enum Asked {
    /// It took the reset and will answer with `SessionCleared`.
    Taken,
    /// It is not there to take it.
    Gone,
}

impl SessionView {
    /// What the composer holds.
    #[must_use]
    pub fn composer_text(&self, cx: &App) -> String {
        self.composer.text(cx)
    }

    /// Put `text` in the composer, as typing it would, without the keys.
    pub fn set_composer_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text(text, window, cx);
    }

    /// The tray popover that is open, for a test.
    #[must_use]
    pub fn open_popover_kind(&self) -> Option<TrayFact> {
        self.composer.open_kind()
    }

    /// The id of the row the open popover has the focus on, for a test.
    #[must_use]
    pub fn open_popover_focus(&self) -> Option<String> {
        let open = self.composer.open.as_ref()?;
        open.sheet.focused().map(|row| row.id.clone())
    }

    /// Close what is open over the conversation, as `esc` would, each in turn:
    /// the palette, the composer's `/` list, the `@` dialog (what its filter
    /// holds goes back to the text), a tray popover, the meter's card, the
    /// lightbox, and the pane's commit dialog or question. The window's sheet
    /// opens over all of them and takes the keyboard, so one left up would be
    /// stranded behind it.
    pub(in crate::views) fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_open() {
            self.close_palette(window, cx);
        }
        self.close_slash(cx);
        self.close_files(cx);
        self.close_popover_keeping_focus(cx);
        self.close_pane_dialog_keeping_focus(cx);
    }

    /// Do what a key, a menu item, the palette or a button asked for.
    pub(in crate::views) fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Palette => self.open_palette(window, cx),
            Act::About => help::open(HelpSection::About, cx),
            Act::Command(builtin) => self.run_builtin(builtin, window, cx),
            // `⇧⇥`: the composer's own path, whoever asked.
            Act::CycleMode => self.cycle_mode(cx),
            // `⌘U`: the Add menu's first row, whoever asked.
            Act::AttachFiles => {
                self.choose_attachments(crate::platform::Choose::Files, window, cx);
            }
            // The window's own: the sessions, the workspaces, the sidebar.
            Act::NewSession
            | Act::NewWorktreeSession
            | Act::OpenWorkspace
            | Act::CreateProject
            | Act::EditProject
            | Act::SearchSessions
            | Act::Switch(_)
            | Act::ArchiveSession
            | Act::PinSession
            | Act::UnpinSession
            | Act::View(_)
            | Act::RecentNext
            | Act::RecentPrevious
            | Act::Go(_)
            | Act::ToggleSidebar
            | Act::TextSize(_) => self.ask_shell(act, window, cx),
            // A close the window is asking about is answered by the key that
            // asked: the second press closes.
            Act::CloseTop | Act::CloseSession if self.shell_asks(cx) => {
                self.ask_shell(Act::CloseSession, window, cx);
            }
            // The palette, the `/` list, then the popover, then the pane, then the session
            // and last the window (§6, §13).
            Act::CloseTop if self.palette.is_open() => self.close_palette(window, cx),
            Act::CloseTop if self.slash_open() => self.close_slash(cx),
            Act::CloseTop if self.meter_card_open() => self.close_meter_card(cx),
            Act::CloseTop if self.files_open() => self.close_files(cx),
            Act::CloseTop if self.lightbox_open() => self.close_lightbox(window, cx),
            Act::CloseTop if self.composer.open.is_some() => self.close_popover(window, cx),
            Act::CloseTop if self.pane_has_layer() => self.close_pane_top(window, cx),
            Act::CloseTop if self.shell().is_some() => {
                self.ask_shell(Act::CloseSession, window, cx);
            }
            Act::CloseTop => window.remove_window(),
            Act::CloseSession | Act::CloseWorkspace => self.ask_shell(act, window, cx),
            Act::ReviewPane => {
                tracing::debug!(
                    target: crate::views::shell::POINTER_LOG,
                    open = !self.pane_open(),
                    "the side panel's toggle was heard"
                );
                self.toggle_pane(window, cx);
            }
            Act::Terminal => self.toggle_terminal(window, cx),
            Act::TraceView => self.toggle_view(cx),
            Act::Commit => self.commit_key(window, cx),
        }
    }

    /// A builtin command, with nothing typed after it. Every command has its
    /// arm: a new one does not compile until the window does it.
    fn run_builtin(&mut self, builtin: Builtin, window: &mut Window, cx: &mut Context<Self>) {
        match builtin {
            Builtin::Keys => help::open(HelpSection::Keys, cx),
            Builtin::Exit => self.quit(cx),
            Builtin::Sandbox => self.sandbox_command("", cx),
            Builtin::Security => self.security_command("", cx),
            Builtin::Settings
            | Builtin::Provider
            | Builtin::Capabilities
            | Builtin::Mcp
            | Builtin::Websearch
            | Builtin::Logger
            | Builtin::Telemetry => settings::open(
                settings::Show {
                    section: NavSection::opened_by(builtin),
                    place: settings::SettingsTarget::Top,
                },
                cx,
            ),
            // The tray's popovers: the same one a fact's press opens, from
            // the menu, the palette and the composer alike.
            Builtin::Mode => self.open_popover(TrayFact::Mode, window, cx),
            Builtin::Model => self.open_popover(TrayFact::Model, window, cx),
            Builtin::Effort | Builtin::Thinking => self.open_popover(TrayFact::Effort, window, cx),
            Builtin::Profile => self.open_popover(TrayFact::Profile, window, cx),
            // The meter's card, and the compaction.
            Builtin::Context => self.open_meter_card(window, cx),
            Builtin::Compact => self.compact_now(cx),
            // The sheets and acts the terminal has.
            Builtin::Status => self.open_status(window, cx),
            Builtin::Skills => self.open_skills("", cx),
            Builtin::Plugins => settings::open_plugins("", cx),
            Builtin::Clear => self.clear_command(window, cx),
            Builtin::Copy => self.copy_command("", cx),
            // A side question and a retry take no words from a menu: the
            // first says it needs a question, the second runs.
            Builtin::Aside => self.aside_command("", cx),
            Builtin::Retry => self.retry_command(cx),
            // Puts the session away and starts a new one, as the terminal does.
            Builtin::Archive => self.archive_command(cx),
            // A name takes words: with none the notice says so.
            Builtin::Title => self.title_command("", cx),
            // The sidebar's search is how the app finds a session to resume.
            Builtin::Resume => self.ask_shell(Act::SearchSessions, window, cx),
            // The project of the session in front: Edit project, or Create
            // project for a folder no project has (`app.md` §9.20).
            Builtin::Project => self.ask_shell(Act::EditProject, window, cx),
            // The terminal's name for the review pane: typed, it opens it on
            // the last step; it is not listed (`⇧⌘O` is the window's way).
            Builtin::Expand => self.expand(window, cx),
        }
    }

    /// Whether the window is asking whether to close a session or a workspace.
    fn shell_asks(&self, cx: &Context<Self>) -> bool {
        self.shell()
            .is_some_and(|shell| shell.read(cx).closing().is_up())
    }

    /// Ask the window this session is one of to do `act`, once this update is
    /// over (it updates the sessions, this one among them).
    pub(in crate::views) fn ask_shell(
        &mut self,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell() else {
            self.unavailable(&act.name(), cx);
            return;
        };
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| shell.run(act, window, cx));
        });
    }

    /// Open the saved session `id` in the window, in front.
    pub(in crate::views) fn open_in_shell(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell() else {
            self.unavailable("Sessions", cx);
            return;
        };
        let id = id.to_string();
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| shell.open_session(&id, None, window, cx));
        });
    }

    /// Say, once, that `what` needs the window's sessions or agent, which
    /// this session has none of (a scripted window).
    pub(in crate::views) fn unavailable(&mut self, what: &str, cx: &mut Context<Self>) {
        self.notice(format!("{what} is not available here"), cx);
    }

    /// Show one line of notice above the conversation, once.
    pub(in crate::views) fn notice(&mut self, text: String, cx: &mut Context<Self>) {
        if self.notices.last() != Some(&text) {
            self.notices.push(text);
        }
        // The transcript's list plans its rows from the notices.
        self.transcript.touch();
        self.trace.touch();
        cx.notify();
    }

    pub(in crate::views) fn on_do(
        &mut self,
        action: &Do,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(action.0, window, cx);
    }

    /// `?` at the start of an empty composer opens Help; anywhere else it is
    /// typed. (`/` there is typed and shows the `/` list, `slash_menu`.)
    pub(in crate::views) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if self.palette.is_open() || modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        if typed_text(keystroke) != Some("?") {
            return;
        }
        let editor = self.composer.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window) || !self.composer.text(cx).is_empty() {
            return;
        }
        help::open(HelpSection::Keys, cx);
        cx.stop_propagation();
    }

    // -- /skills ----------------------------------------------------------

    /// `/skills [text | form]`: Settings › Skills, where skills are managed
    /// (`settings::open_skills`): `text` is its search, so `/skills reload`
    /// lands on Reload, and a form (`new`, `remove`, `trust`, `untrust`, `on`,
    /// `off`) is carried out there.
    pub(in crate::views) fn open_skills(&mut self, arg: &str, cx: &mut Context<Self>) {
        settings::open_skills(arg, cx);
    }

    // -- /clear -----------------------------------------------------------

    /// `/clear`: a new conversation. Between turns it just does it; while a
    /// turn runs it asks first, since the new conversation stops the turn.
    pub(in crate::views) fn clear_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.running() {
            self.open_popover(TrayFact::Clear, window, cx);
        } else {
            self.clear_now(cx);
        }
    }

    /// Start the new conversation, as the terminal does: the agent is asked
    /// to reset (`AgentOp::NewSession`, which stops a running turn and
    /// answers with `SessionCleared`), and the view is cleared at once, the
    /// queue and the session id with it. Until the agent answers, the old
    /// turn's events are dropped and nothing is sent: a message queued
    /// behind the turn must never run under the id it had. The saved session
    /// stays as it was; the next message reserves a new one, and with it a
    /// new record of the files its tools change.
    ///
    /// When the agent has stopped there is nothing to wait for: the view is
    /// cleared all the same, and the tray says so.
    pub(in crate::views) fn clear_now(&mut self, cx: &mut Context<Self>) {
        if self.composer.outbox.is_clearing() {
            return;
        }
        // A revert or a commit held for the turn is dropped with it: it must
        // not start in the gap between the turn's end and the session's reset.
        self.drop_queued_run();
        let asked = match self.link.clone() {
            None => Asked::Gone,
            Some(link) => match link.op_tx.try_send(AgentOp::NewSession) {
                Ok(()) => Asked::Taken,
                Err(TrySendError::Closed(_)) => Asked::Gone,
                Err(TrySendError::Full(op)) => {
                    // Wait for room; if the agent stops meanwhile, say so.
                    let op_tx = link.op_tx.clone();
                    let sent = link.bridge.run(async move { op_tx.send(op).await.is_ok() });
                    cx.spawn(async move |this, cx| {
                        if !matches!(sent.await, Ok(true)) {
                            let _ = this.update(cx, |session_view, cx| {
                                session_view.composer.outbox.cleared();
                                session_view.say(agent::present::CLEARED_AGENT_GONE, cx);
                                session_view.send_next_queued(cx);
                            });
                        }
                    })
                    .detach();
                    Asked::Taken
                }
            },
        };
        // A turn that runs ends where the view is cleared.
        let mut events = vec![agent::AgentEvent::SessionCleared];
        if self.conversation.running() {
            events.insert(0, agent::AgentEvent::TurnIdle);
        }
        self.apply_events(events, cx);
        match asked {
            Asked::Taken => {
                self.composer.outbox.hold_for_clear();
                self.say(agent::present::CONVERSATION_CLEARED, cx);
            }
            Asked::Gone => self.say(agent::present::CLEARED_AGENT_GONE, cx),
        }
    }

    /// While a `/clear` waits for the agent: what the old turn still sends
    /// is dropped, up to the `SessionCleared` that answers the clear, which
    /// ends the wait (the view was cleared when it was asked) and lets the
    /// queue go.
    pub(in crate::views) fn without_cleared_turn(
        &mut self,
        events: Vec<agent::AgentEvent>,
    ) -> Vec<agent::AgentEvent> {
        if !self.composer.outbox.is_clearing() {
            return events;
        }
        match events
            .iter()
            .position(|event| matches!(event, agent::AgentEvent::SessionCleared))
        {
            Some(at) => {
                self.composer.outbox.cleared();
                events.into_iter().skip(at + 1).collect()
            }
            None => Vec::new(),
        }
    }

    /// The conversation is gone: the next message is a new session's, and
    /// nothing said about the old one stays above it.
    pub(in crate::views) fn conversation_cleared(&mut self, cx: &mut Context<Self>) {
        self.current = None;
        self.notices.clear();
        self.close_meter_card(cx);
    }

    // -- /copy ------------------------------------------------------------

    /// `/copy` and `/copy N`: an answer on the clipboard, as the SDK picks it
    /// (`/copy` the last, what the model wrote since its last tool call;
    /// `/copy 2` the one before), with what a terminal would not draw taken
    /// out.
    pub(in crate::views) fn copy_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        match agent::commands::plan::copy(arg, self.conversation.transcript()) {
            agent::commands::plan::CopyAsk::Text { text, copied } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.say(copied, cx);
            }
            agent::commands::plan::CopyAsk::Notice(words)
            | agent::commands::plan::CopyAsk::Usage(words) => self.say(words, cx),
        }
    }
}

/// What an app action does when the keyboard is not in the conversation (the
/// Settings or Help sheet has it, or nothing does): quit, open Help or
/// Settings over the main window, close the window in front. The conversation
/// handles the rest itself, and under a sheet nothing of it is heard.
pub fn on_app_action(cx: &mut App) {
    cx.on_action(|action: &Do, cx| match action.0 {
        Act::Command(Builtin::Exit) => cx.quit(),
        Act::Command(Builtin::Keys) => help::open(HelpSection::Keys, cx),
        Act::About => help::open(HelpSection::About, cx),
        Act::Command(builtin) if opens_settings(builtin) => {
            let section = NavSection::opened_by(builtin);
            settings::open(
                settings::Show {
                    section,
                    place: settings::SettingsTarget::Top,
                },
                cx,
            );
        }
        Act::CloseTop => {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        }
        _ => {}
    });
}
