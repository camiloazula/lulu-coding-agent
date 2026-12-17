//! What the window does when asked: the palette over it, the one dispatcher
//! every route into a command goes through (the menu bar, the keys, the
//! palette and a `/command` typed in the composer), and the keys the window
//! takes before the composer does (`/` and `?` in an empty one).

use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::{SessionMeta, SlashOutcome, SEARCH_SCOPE};
use agent::commands::Builtin;
use agent::AgentOp;
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, Window};

use crate::catalog::Catalog;
use crate::help_sections::HelpSection;
use crate::keymap::{typed_text, Act, Do};
use crate::nav_sections::{opens_settings, NavSection};
use crate::palette_entries::{self as listing, PaletteTarget, SettingValues};
use crate::views::palette::{Palette, PaletteEvent};
use crate::views::{help, settings, SessionView, TrayFact};

/// How long the filter waits after a keystroke before it searches transcripts.
const SEARCH_PAUSE: Duration = Duration::from_millis(150);

impl SessionView {
    /// The palette, while it is open.
    #[must_use]
    pub fn palette(&self) -> Option<&Entity<Palette>> {
        self.palette.shown()
    }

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

    /// Give the palette the saved sessions of every workspace; for a
    /// scripted window.
    pub fn set_all_sessions(&mut self, sessions: Vec<SessionMeta>, cx: &mut Context<Self>) {
        self.palette.set_sessions(sessions);
        self.refresh_palette(cx);
    }

    /// Read every workspace's sessions again, off the window's thread.
    pub(in crate::views) fn refresh_all_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &self.link else {
            return;
        };
        let memory = Arc::clone(&link.memory);
        let listed = link
            .bridge
            .run(async move { memory.list_sessions(SEARCH_SCOPE).await });
        cx.spawn(async move |this, cx| match listed.await {
            Ok(sessions) => {
                let _ = this.update(cx, |session_view, cx| {
                    session_view.set_all_sessions(sessions, cx);
                });
            }
            Err(failed) => tracing::warn!(%failed, "the sessions were not listed"),
        })
        .detach();
    }

    /// Whether this session is pinned, as the window's lists say: `None` until
    /// it is saved, when there is nothing to pin. The shell hands it over: it
    /// cannot be read here, since the palette opens inside the shell's own
    /// update.
    pub(in crate::views) fn set_pinned(&mut self, pinned: Option<bool>, cx: &mut Context<Self>) {
        if self.palette.set_pinned(pinned) {
            self.refresh_palette(cx);
        }
    }

    /// What the palette lists now.
    pub(in crate::views) fn palette_entries(
        &self,
        cx: &App,
    ) -> (
        Vec<listing::PaletteEntry>,
        std::collections::HashMap<String, String>,
    ) {
        let catalog = cx.try_global::<Catalog>().cloned().unwrap_or_default();
        let values = SettingValues {
            model: self.facts.model(),
            mode: self.facts.mode().title().to_string(),
            reasoning: self.facts.reasoning(),
            profile: self.facts.profile().title().to_string(),
        };
        // The Settings sheet's own index: the sheet lists its servers from the
        // user's config and the capabilities from the registry.
        let config = &self.session_config();
        let global = cx
            .try_global::<settings::Hub>()
            .map_or_else(|| config.clone(), |hub| hub.link.saver.global());
        let registry = cx
            .try_global::<settings::Integrations>()
            .map(|i| i.registry.clone());
        let settings = settings::index::settings(
            settings::index::IndexSources {
                cfg: config,
                global_cfg: &global,
                registry: registry.as_deref(),
                skills: &settings::skills::FoundSkills::read(config, self.skills_at()),
                plugins: &settings::plugins::FoundPlugins::read(config, self.skills_at()),
                home: &crate::settings::home_label(),
            },
            self.settings_front(),
        );
        let now = self.ticker.clock().now_utc();
        let whens = self
            .palette
            .sessions()
            .iter()
            .map(|meta| {
                (
                    meta.id.clone(),
                    agent::present::since(&meta.timestamp, now).unwrap_or_default(),
                )
            })
            .collect();
        (
            listing::entries(
                &catalog,
                &values,
                &settings,
                self.palette.sessions(),
                self.palette.pinned(),
            ),
            whens,
        )
    }

    /// Open the palette over the window (`⌘K`); the sessions it lists are
    /// read again each time.
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_open() {
            return;
        }
        // One overlay at a time: the palette takes the place of a popover or
        // the meter's card, it does not stack on it.
        self.close_popover_keeping_focus(cx);
        let (entries, whens) = self.palette_entries(cx);
        let palette = cx.new(|cx| Palette::new(entries, whens, window, cx));
        let events = cx.subscribe_in(&palette, window, Self::on_palette_event);
        self.palette.opened(palette, events);
        self.refresh_all_sessions(cx);
        cx.notify();
    }

    /// Hand the open palette what it lists now.
    fn refresh_palette(&mut self, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.shown().cloned() else {
            return;
        };
        let (entries, whens) = self.palette_entries(cx);
        palette.update(cx, |palette, cx| palette.set_entries(entries, whens, cx));
    }

    /// Look in the transcripts of every workspace for `query`, once the
    /// typing has paused, through the memory capability's search; the
    /// palette shows what it finds under Sessions.
    fn search_transcripts(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.search(None);
        let Some(link) = self.link.clone() else {
            return;
        };
        if query.trim().is_empty() {
            return;
        }
        self.palette
            .search(Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(SEARCH_PAUSE).await;
                let memory = Arc::clone(&link.memory);
                let wanted = query.clone();
                let found = link
                    .bridge
                    .run(async move {
                        memory
                            .search_transcripts(&wanted, listing::FOUND_SESSIONS)
                            .await
                    })
                    .await;
                let Ok(hits) = found else {
                    return;
                };
                let _ = this.update(cx, |session_view, cx| {
                    if let Some(palette) = session_view.palette.shown().cloned() {
                        let quotes = hits
                            .into_iter()
                            .map(|hit| (hit.meta.id, hit.quote))
                            .collect();
                        palette.update(cx, |palette, cx| palette.set_quotes(&query, quotes, cx));
                    }
                });
            })));
    }

    /// Take the palette away and give the composer the keyboard back.
    pub(in crate::views) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.close();
        self.composer
            .editor
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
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

    fn on_palette_event(
        &mut self,
        _: &Entity<Palette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PaletteEvent::Close => self.close_palette(window, cx),
            PaletteEvent::Complete(text) => {
                self.close_palette(window, cx);
                self.put_command(text, window, cx);
            }
            PaletteEvent::Query(query) => self.search_transcripts(query.clone(), window, cx),
            PaletteEvent::Run(row) => {
                self.close_palette(window, cx);
                match &row.target {
                    PaletteTarget::Command(builtin) => self.command(*builtin, "", window, cx),
                    // A skill takes what you say next: it goes into the
                    // composer, as `tab` puts it.
                    PaletteTarget::Skill(name) => {
                        self.put_command(&format!("/{name} "), window, cx);
                    }
                    PaletteTarget::Setting(show) => settings::open((**show).clone(), cx),
                    PaletteTarget::Session(id) => self.open_in_shell(id, window, cx),
                    PaletteTarget::View(view) => self.ask_shell(Act::View(*view), window, cx),
                    PaletteTarget::Act(act) => self.ask_shell(*act, window, cx),
                }
            }
        }
    }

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
            Some(_) => self.notice(format!("/{verb} is the terminal's"), cx),
            None => self.agent_slash(verb, arg, cx),
        }
    }

    /// A builtin command with what was typed after it. The ones that take
    /// words read them; the rest are carried out as the menu and the palette
    /// carry them out (the tray's popovers take the choice themselves).
    fn command(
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
    fn security_command(&mut self, arg: &str, cx: &mut Context<Self>) {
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
    fn sandbox_command(&mut self, arg: &str, cx: &mut Context<Self>) {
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
    fn aside_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        match agent::aside::question_pair(arg, |shown| self.expand_pastes(shown)) {
            Some((shown, asked)) => self.ask_aside(&shown, asked, cx),
            None => self.notice(agent::present::ASIDE_NEEDS_QUESTION.to_string(), cx),
        }
    }

    /// `/title <words>`: name the session, as the TUI's and an editor's do
    /// (`agent::title`); the sidebar lists it under the name once it is
    /// saved.
    fn title_command(&mut self, arg: &str, cx: &mut Context<Self>) {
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
    fn archive_command(&mut self, cx: &mut Context<Self>) {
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
    fn retry_command(&mut self, cx: &mut Context<Self>) {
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
            // The sheets and acts the terminal has (`sheets.rs`).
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
    fn unavailable(&mut self, what: &str, cx: &mut Context<Self>) {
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
