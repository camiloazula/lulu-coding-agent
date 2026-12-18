//! What a session keeps for its palette (`app.md` §9.13): the palette while
//! it is open and what it hears from it, the saved sessions it lists, whether
//! this session is pinned, and the search of transcripts that waits out the
//! typing; and, as the session's, opening, filling and answering the
//! palette. `run` is here too: the one dispatcher every route into a command
//! goes through (the menu bar, the keys, the palette and a `/command` typed
//! in the composer).

use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::{SessionMeta, SEARCH_SCOPE};
use agent::commands::Builtin;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Task, Window};

use crate::catalog::Catalog;
use crate::help_sections::HelpSection;
use crate::keymap::Act;
use crate::nav_sections::NavSection;
use crate::palette_entries::{self as listing, PaletteTarget, SettingValues};
use crate::views::palette::{Palette, PaletteEvent};
use crate::views::{help, settings, SessionView, TrayFact};

/// How long the filter waits after a keystroke before it searches transcripts.
const SEARCH_PAUSE: Duration = Duration::from_millis(150);

/// The palette over a session, and what it lists.
#[derive(Default)]
pub struct PaletteHost {
    /// The palette over the window, while it is open.
    open: Option<Entity<Palette>>,
    /// What the session hears from the open palette.
    events: Option<Subscription>,
    /// The saved sessions of every workspace, for the palette's Sessions
    /// group: read when the palette opens and again when a session is saved.
    all_sessions: Vec<SessionMeta>,
    /// Whether this session is pinned, as the window's lists say (the shell
    /// hands it over, `Shell::share_pins`): `None` until it is saved, when
    /// the palette offers no Pin.
    pinned: Option<bool>,
    /// The search of transcripts for the palette's filter, waiting out the
    /// typing; a newer one replaces it.
    search: Option<Task<()>>,
}

impl PaletteHost {
    /// The palette, while it is open.
    #[must_use]
    pub const fn shown(&self) -> Option<&Entity<Palette>> {
        self.open.as_ref()
    }

    /// Whether the palette is open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The palette `open` is up, and the session hears it through `events`.
    pub(in crate::views) fn opened(&mut self, open: Entity<Palette>, events: Subscription) {
        self.events = Some(events);
        self.open = Some(open);
    }

    /// The palette goes, and what it heard and searched with it.
    pub(in crate::views) fn close(&mut self) {
        self.open = None;
        self.events = None;
        self.search = None;
    }

    /// The saved sessions of every workspace, as last read.
    #[must_use]
    pub fn sessions(&self) -> &[SessionMeta] {
        &self.all_sessions
    }

    /// Take `sessions` as the saved sessions of every workspace.
    pub(in crate::views) fn set_sessions(&mut self, sessions: Vec<SessionMeta>) {
        self.all_sessions = sessions;
    }

    /// Whether this session is pinned, as the window's lists say.
    #[must_use]
    pub const fn pinned(&self) -> Option<bool> {
        self.pinned
    }

    /// Take `pinned` as whether this session is pinned; whether it changed.
    pub(in crate::views) fn set_pinned(&mut self, pinned: Option<bool>) -> bool {
        if self.pinned == pinned {
            return false;
        }
        self.pinned = pinned;
        true
    }

    /// `search` is the search of transcripts that waits now; the one before
    /// it, if any, is dropped.
    pub(in crate::views) fn search(&mut self, search: Option<Task<()>>) {
        self.search = search;
    }
}

impl SessionView {
    /// The palette, while it is open.
    #[must_use]
    pub fn palette(&self) -> Option<&Entity<Palette>> {
        self.palette.shown()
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

    /// `/skills [text | form]`: Settings › Skills, where skills are managed
    /// (`settings::open_skills`): `text` is its search, so `/skills reload`
    /// lands on Reload, and a form (`new`, `remove`, `trust`, `untrust`, `on`,
    /// `off`) is carried out there.
    pub(in crate::views) fn open_skills(&mut self, arg: &str, cx: &mut Context<Self>) {
        settings::open_skills(arg, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::PaletteHost;

    #[test]
    fn a_pin_changes_once_and_the_sessions_are_kept_as_read() {
        let mut host = PaletteHost::default();
        assert!(!host.is_open() && host.shown().is_none());
        assert_eq!(host.pinned(), None);
        assert!(host.set_pinned(Some(true)));
        assert!(!host.set_pinned(Some(true)), "no change");
        assert_eq!(host.pinned(), Some(true));
        host.set_sessions(Vec::new());
        assert!(host.sessions().is_empty());
        host.close();
        assert!(!host.is_open());
    }
}
