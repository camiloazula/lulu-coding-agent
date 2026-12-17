//! The Settings sheet (`app.md` §10): fifteen sections on the left in four
//! groups and the section's content on the right, drawn inside the sheet the
//! window hosts (`views::shell`'s `sheet`), with a search field over the
//! section list (`search`). Every field saves as you leave it,
//! through the SDK's operations (`agent::provider_ops`,
//! `agent::provider_form`, `agent::capability_rows`, `agent::mcp_config`, the
//! config writer), the way the terminal UI's sheets do, with the same rules
//! and the same words. The sheet is the saved config; the tray's popovers are
//! the session's.

mod app_prefs;
mod appearance;
mod context;
pub mod index;
mod integrations;
pub mod jobs;
mod keys;
pub mod kit;
mod model_pages;
mod picker;
pub mod plugins;
mod providers;
mod security;
mod settings_search;
pub mod skills;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent::capabilities_core::Registry;
use agent::{AgentOp, ProviderName};
use gpui_kit::component::input::{InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::select::SelectState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};

pub(in crate::views) use self::appearance::{put_in_force, stepped};
pub use self::index::{Needs, PageRow, SettingsTarget};
use self::kit::{Reach, Tone};
use super::shell::{self, Close, SECTIONS_WIDTH};
use super::{Link, SessionView};
use crate::bridge::Bridge;
use crate::icons::PageIcon;
use crate::nav_sections::{NavGroup, NavSection};
use crate::settings::SaveError;
use crate::settings::Saver;
use crate::theme::{space, tokens, TextRole, Tokens, Type as _};

/// What the integrations pages act on: the registry the capabilities are read
/// from, and the two capabilities the app holds itself.
#[derive(Clone)]
pub struct Integrations {
    pub registry: Arc<Registry>,
    pub mcp: Arc<capability_mcp::McpCapability>,
}

impl Global for Integrations {}

/// What the Settings sheet reaches the running app through: set when a
/// conversation's session is brought to the front, read when Settings opens
/// from anywhere.
#[derive(Clone)]
pub struct Hub {
    pub link: Link,
    pub workspace: Option<WeakEntity<SessionView>>,
}

impl Global for Hub {}

/// A session came to the front: Settings may reach the app through it.
pub(super) fn register(link: &Link, workspace: WeakEntity<SessionView>, cx: &mut App) {
    cx.set_global(Hub {
        link: link.clone(),
        workspace: Some(workspace),
    });
}

/// Everything the sheet saves and reloads through.
#[derive(Clone)]
pub struct SettingsBackend {
    pub saver: Arc<Saver>,
    pub bridge: Bridge,
    /// The agent, to rebuild from the saved config. Absent in a sheet with no
    /// agent behind it (a test's).
    pub op_tx: Option<tokio::sync::mpsc::Sender<AgentOp>>,
    pub integrations: Option<Integrations>,
    /// The session in front, whose tray follows a saved change.
    pub workspace: Option<WeakEntity<SessionView>>,
    /// The Lulu home as the UI names it (`~/.lulu`).
    pub home: String,
}

impl SettingsBackend {
    fn of(hub: &Hub, integrations: Option<Integrations>) -> Self {
        Self {
            saver: hub.link.saver.clone(),
            bridge: hub.link.bridge.clone(),
            op_tx: Some(hub.link.op_tx.clone()),
            integrations,
            workspace: hub.workspace.clone(),
            home: crate::settings::home_label(),
        }
    }

    /// The conversation the agent reloads for.
    fn session_id(&self, cx: &App) -> String {
        self.workspace
            .as_ref()
            .and_then(|workspace| {
                workspace
                    .read_with(cx, |session_view, _| session_view.current.clone())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    }

    /// Hand the session in front the config that was just saved.
    fn config_saved(&self, cfg: &agent::Config, cx: &mut App) {
        crate::settings::Editor::remember(cfg, cx);
        if let Some(workspace) = &self.workspace {
            let cfg = cfg.clone();
            let _ = workspace.update(cx, |session_view, cx| {
                session_view.facts.set_config(cfg);
                cx.notify();
            });
        }
    }

    /// The agent answered a reload: when it took the config, the tray follows
    /// it, as the TUI's status line does (the model it runs on, the efforts
    /// moved with a rename or forgotten with a deletion); a reload that failed
    /// moves nothing.
    fn land(&self, reloaded: &jobs::Reloaded, cx: &mut App) {
        let (Some(workspace), Some(Ok(model))) = (&self.workspace, &reloaded.agent) else {
            return;
        };
        let (config, renames, model) = (
            reloaded.config.clone(),
            reloaded.renames.clone(),
            model.clone(),
        );
        let _ = workspace.update(cx, |session_view, cx| {
            session_view.facts.reloaded(config, &renames, model);
            session_view.check_provider(cx);
            cx.notify();
        });
    }
}

/// What a finished save says: why it did not work, else `message`.
fn outcome_words(reloaded: &jobs::Reloaded, message: Option<String>) -> Option<(Tone, String)> {
    if let Err(why) = &reloaded.flushed {
        return Some((
            Tone::Err,
            agent::present::config_not_saved(&why.to_string()),
        ));
    }
    if let Some(Err(why)) = &reloaded.agent {
        return Some((Tone::Err, format!("The agent could not use it: {why}")));
    }
    message.map(|words| (Tone::Muted, words))
}

/// A key job ended (or its task was lost): tell the tray and, if the sheet
/// that started it is still up, the sheet.
fn land_key(
    outcome: Result<jobs::KeyRun, crate::bridge::Failed>,
    backend: &SettingsBackend,
    window: &WeakEntity<SettingsSheet>,
    cx: &mut App,
) {
    let run = match outcome {
        Ok(run) => run,
        Err(failed) => {
            let _ = window.update(cx, |settings, cx| {
                settings.say(Tone::Err, failed.to_string(), cx);
            });
            return;
        }
    };
    for settled in &run.settled {
        let _ = window.update(cx, |settings, cx| settings.key_settled(settled, cx));
    }
    let said = match run.end {
        jobs::KeyEnd::Reloaded { reloaded, message } => {
            backend.land(&reloaded, cx);
            outcome_words(&reloaded, message)
        }
        jobs::KeyEnd::Refused(words) => Some((Tone::Err, words)),
    };
    if let Some((tone, words)) = said {
        let _ = window.update(cx, |settings, cx| settings.say(tone, words, cx));
    }
}

/// An input box, the text it last showed from the config and the placeholder
/// it shows now; a secret's box is masked, and where it was last drawn, its
/// eye included, is its reach.
struct SettingInput {
    state: Entity<InputState>,
    shown: String,
    placeholder: String,
    secret: bool,
    reach: Reach,
    _subscription: Subscription,
}

/// The sheet's text boxes, kept by key (`p.key`, `a.editor`) from one draw
/// to the next, and what the frames say of them.
#[derive(Default)]
struct Fields {
    inputs: HashMap<String, SettingInput>,
    /// The fields the last draw put on the page: one that has the keyboard
    /// and is not among them is gone, and the keyboard goes back to the sheet.
    drawn: HashSet<String>,
    /// Fields to show the config's value in at the next draw, whatever they
    /// hold (a refusal puts the saved value back; a key typed is cleared).
    force: HashSet<String>,
}

impl Fields {
    /// A frame begins: no field is drawn yet.
    fn begin_frame(&mut self) {
        self.drawn.clear();
    }

    /// The box kept under `id`, marked drawn by this frame, and whether the
    /// config's value was to be forced on it (which is taken): `None` when no
    /// box is kept under `id` yet.
    fn bring(&mut self, id: &str) -> Option<(&mut SettingInput, bool)> {
        let forced = self.force.remove(id);
        self.drawn.insert(id.to_string());
        self.inputs.get_mut(id).map(|field| (field, forced))
    }

    /// What the box `id` holds, trimmed: nothing when there is no box.
    fn typed(&self, id: &str, cx: &App) -> String {
        self.inputs
            .get(id)
            .map(|field| field.state.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    /// Empty the box `id`, if there is one, at the next draw.
    fn clear(&mut self, id: &str) {
        if let Some(field) = self.inputs.get_mut(id) {
            field.shown = String::new();
            self.force.insert(id.to_string());
        }
    }
}

/// A text box a page draws: its key in the field book, the config's value
/// it shows, the words it shows when empty, and whether it is a secret's,
/// masked.
pub(super) struct TextBox<'a> {
    pub(super) id: &'a str,
    pub(super) value: &'a str,
    pub(super) placeholder: &'a str,
    pub(super) masked: bool,
}

/// The section the sheet showed last: the one it opens on when it is asked
/// for with none (`/settings`, `⌘,`). Kept for the run, not between launches.
#[derive(Clone, Copy)]
struct Remembered {
    section: NavSection,
}

impl Global for Remembered {}

fn remembered(cx: &App) -> Remembered {
    cx.try_global::<Remembered>()
        .copied()
        .unwrap_or(Remembered {
            section: NavSection::Providers,
        })
}

/// What opens the sheet on a section: `None` is the one last shown
/// (`/settings`, `⌘,`), and `place` is where in it: a provider's form (the
/// model popover's link), a server's, or a row a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Show {
    pub section: Option<NavSection>,
    pub place: SettingsTarget,
}

impl Show {
    #[must_use]
    pub fn section(section: NavSection) -> Self {
        Self {
            section: Some(section),
            place: SettingsTarget::Top,
        }
    }

    #[must_use]
    pub fn provider(provider: ProviderName) -> Self {
        Self {
            section: Some(NavSection::Providers),
            place: SettingsTarget::Provider(provider),
        }
    }
}

/// Open the Settings sheet on `show` over the main window, or show `show` in
/// the one that is up (replacing Help if it is the sheet up). Needs the
/// running app (`Hub`), set when a session came to the front. Done once the
/// update that asked is over: the asking may be the window's own.
pub fn open(show: Show, cx: &mut App) {
    cx.defer(move |cx| {
        let Some(hub) = cx.try_global::<Hub>() else {
            tracing::warn!("Settings was asked for before the app started");
            return;
        };
        let integrations = cx.try_global::<Integrations>().cloned();
        let backend = SettingsBackend::of(hub, integrations);
        let _ = open_with(backend, show, cx);
    });
}

/// `/skills [text | form]`: Settings on Skills, its search holding `text`
/// (`/skills reload` lands on Reload), or a form of `capability_skills::ops`
/// carried out on the page (a removal asks on the skill's row).
pub fn open_skills(arg: &str, cx: &mut App) {
    let command = capability_skills::ops::parse(arg);
    cx.defer(move |cx| {
        let Some(hub) = cx.try_global::<Hub>() else {
            tracing::warn!("Settings was asked for before the app started");
            return;
        };
        let integrations = cx.try_global::<Integrations>().cloned();
        let backend = SettingsBackend::of(hub, integrations);
        let Some(sheet) = open_with(backend, Show::section(NavSection::Skills), cx) else {
            return;
        };
        shell::in_main_window(cx, move |window, cx| {
            sheet.update(cx, |sheet, cx| match command {
                capability_skills::ops::Command::Open(text) if text.is_empty() => {}
                capability_skills::ops::Command::Open(text) => sheet.set_search(&text, window, cx),
                command => sheet.skills_command(command, cx),
            });
        });
    });
}

/// `/plugins [text | form]`: Settings on Plugins, its search holding `text`,
/// or a form of `capability_plugins::ops` carried out on the page (a removal
/// asks on the plugin's row).
pub fn open_plugins(arg: &str, cx: &mut App) {
    let command = lulu_sdk::capabilities::plugins::ops::parse(arg);
    cx.defer(move |cx| {
        let Some(hub) = cx.try_global::<Hub>() else {
            tracing::warn!("Settings was asked for before the app started");
            return;
        };
        let integrations = cx.try_global::<Integrations>().cloned();
        let backend = SettingsBackend::of(hub, integrations);
        let Some(sheet) = open_with(backend, Show::section(NavSection::Plugins), cx) else {
            return;
        };
        shell::in_main_window(cx, move |window, cx| {
            sheet.update(cx, |sheet, cx| match command {
                lulu_sdk::capabilities::plugins::ops::Command::Open(text) if text.is_empty() => {}
                lulu_sdk::capabilities::plugins::ops::Command::Open(text) => {
                    sheet.set_search(&text, window, cx);
                }
                command => sheet.plugins_command(command, cx),
            });
        });
    });
}

/// [`open`] over `backend`, at once: a test's sheet has none of the app's.
pub fn open_with(
    backend: SettingsBackend,
    show: Show,
    cx: &mut App,
) -> Option<Entity<SettingsSheet>> {
    shell::open_settings(backend, show, cx)
}

/// The Settings sheet, if it is the sheet up.
#[must_use]
pub fn current(cx: &App) -> Option<Entity<SettingsSheet>> {
    shell::settings_up(cx)
}

/// The Settings page, drawn inside the sheet.
pub struct SettingsSheet {
    section: NavSection,
    backend: SettingsBackend,
    fields: Fields,
    /// The search field at the head of the section list.
    search: settings_search::SettingsSearch,
    /// The page's scroll: a search moves it to bring a setting into view.
    scroll: ScrollHandle,
    /// The row a search took the sheet to, marked until something else is
    /// pressed or another section shows.
    aim: Option<kit::SearchAim>,
    /// The sheet has just been taken to a row: the next draw gives its text
    /// box the keyboard and has the page bring the row into view.
    arrival: Option<PageRow>,
    providers: providers::ProvidersPageState,
    /// The Logs page's Level select, once it has been drawn.
    log_level: Option<(Entity<SelectState<app_prefs::Levels>>, Subscription)>,
    /// The Appearance page's selects and fonts, once it has been drawn.
    appearance: appearance::AppearancePageState,
    models: model_pages::ModelPagesState,
    /// The Context page's report from the agent.
    context: context::ContextPageState,
    integrations: integrations::IntegrationsPageState,
    skills: skills::SkillsPageState,
    plugins: plugins::PluginsPageState,
    /// The Security page, as last built.
    security: security::SecurityPageState,
    /// The last words the sheet said, and how.
    status: Option<(Tone, String)>,
    /// Takes the keyboard when a field is left with `esc`, so the next `esc`
    /// is the sheet's.
    focus: FocusHandle,
}

impl SettingsSheet {
    /// The sheet on `show`: the section it names, else the one last shown.
    pub fn new(
        backend: SettingsBackend,
        show: &Show,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            section: remembered(cx).section,
            backend,
            fields: Fields::default(),
            search: settings_search::SettingsSearch::new(window, cx),
            scroll: ScrollHandle::new(),
            aim: None,
            arrival: None,
            providers: providers::ProvidersPageState::default(),
            log_level: None,
            appearance: appearance::AppearancePageState::default(),
            models: model_pages::ModelPagesState::default(),
            context: context::ContextPageState::default(),
            integrations: integrations::IntegrationsPageState::default(),
            skills: skills::SkillsPageState::default(),
            plugins: plugins::PluginsPageState::default(),
            security: security::SecurityPageState::default(),
            status: None,
            focus: cx.focus_handle(),
        };
        this.watch_keys(cx);
        this.show(show, window, cx);
        // The search field has the keyboard from the start, as Help's has: a
        // letter typed finds a setting, and `esc` is the sheet's.
        this.focus_search(window, cx);
        this
    }

    /// Show `show.section`, or the one last shown, at `show.place`.
    pub fn show(&mut self, show: &Show, window: &mut Window, cx: &mut Context<Self>) {
        let section = show.section.unwrap_or(self.section);
        self.open_section(section, window, cx);
        match &show.place {
            SettingsTarget::Top => {}
            SettingsTarget::Provider(provider) => self.select_provider(provider.clone(), cx),
            SettingsTarget::Server(id) => self.open_mcp(id.clone(), cx),
            SettingsTarget::Row(spot) => self.aim_at(spot.clone(), cx),
        }
    }

    /// Take the sheet to the row `spot` of the page on show: what the page must
    /// show to draw it is brought about (a form of the kind the row belongs to,
    /// a capability's settings), it is marked, and the next draw brings it into
    /// view and gives its text box the keyboard.
    fn aim_at(&mut self, spot: PageRow, cx: &mut Context<Self>) {
        match &spot.needs {
            Needs::Nothing | Needs::Reasoning | Needs::Model | Needs::Session => {}
            Needs::Provider { openai } => self.open_provider_of_kind(*openai, cx),
            Needs::Server(transport) => self.open_server_of_kind(*transport, cx),
            Needs::Expanded(id) => self.expand_capability(id.clone()),
        }
        self.aim = Some(kit::SearchAim::new(spot.id.clone()));
        self.arrival = Some(spot);
        cx.notify();
    }

    /// The section on show, for a test.
    #[must_use]
    pub fn section(&self) -> NavSection {
        self.section
    }

    /// Whether a search marked a row of the page: the page drew the element
    /// the search aimed at, in the last frame, for a test.
    #[must_use]
    pub fn marked(&self) -> bool {
        self.aim.as_ref().is_some_and(|aim| aim.bounds().is_some())
    }

    /// Where the page laid out the element a search aimed at, in the last
    /// frame, for a test.
    #[must_use]
    pub fn marked_bounds(&self) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.aim.as_ref().and_then(kit::SearchAim::bounds)
    }

    /// How far the page is scrolled down (zero at its top), for a test.
    #[must_use]
    pub fn scrolled(&self) -> gpui_kit::Pixels {
        -self.scroll.offset().y
    }

    /// The last words said, for a test.
    #[must_use]
    pub fn status(&self) -> Option<&(Tone, String)> {
        self.status.as_ref()
    }

    /// Whether a key is being written, for a test.
    #[must_use]
    pub fn saving_key(&self) -> bool {
        self.backend.saver.key_busy().is_some()
    }

    fn open_section(&mut self, section: NavSection, window: &mut Window, cx: &mut Context<Self>) {
        // A field of the page being left may have the keyboard; it is not drawn
        // on the next page, and `esc` must still be the sheet's. The keyboard
        // goes to the search field, as Help's stays in its own: a section
        // chosen, by a click or by a row found, leaves letters searching.
        // A picker is for the page it was opened on, and a colour it has put in
        // force is saved as it goes; it gives the keyboard back first.
        self.close_picker(window, cx);
        self.focus_search(window, cx);
        self.aim = None;
        self.arrival = None;
        if self.section != section {
            self.status = None;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.section = section;
        let mut now = remembered(cx);
        now.section = section;
        cx.set_global(now);
        match section {
            NavSection::Skills => self.skills.forget(),
            NavSection::Security => self.security.forget(),
            NavSection::Plugins => self.plugins_enter(cx),
            NavSection::Providers => self.enter_providers(cx),
            NavSection::Defaults => self.enter_defaults(cx),
            NavSection::Mcp => self.enter_mcp(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Say something under the content.
    fn say(&mut self, tone: Tone, words: impl Into<String>, cx: &mut Context<Self>) {
        self.status = Some((tone, words.into()));
        cx.notify();
    }

    /// Refuse to start an edit while a key is being written: nothing else
    /// changes until the keyring answers (§9.12).
    fn refuse_while_busy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.backend.saver.key_busy().is_none() {
            return false;
        }
        self.say(
            Tone::Err,
            "Still waiting for API key save; nothing was changed.",
            cx,
        );
        true
    }

    // -- fields ---------------------------------------------------------

    /// The input box `id`, made the first time it is asked for, showing
    /// `value`. A box whose text is the config's last value follows the
    /// config; one being edited is left alone.
    fn field(
        &mut self,
        text_box: TextBox<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let TextBox {
            id,
            value,
            placeholder,
            masked,
        } = text_box;
        if let Some((field, forced)) = self.fields.bring(id) {
            let typed = field.state.read(cx).value().to_string();
            if forced || (field.shown != value && typed == field.shown) {
                field.state.update(cx, |state, cx| {
                    state.set_value(value.to_string(), window, cx);
                });
                field.shown = value.to_string();
            }
            // The words a field shows when empty follow the config as it is now:
            // `saving…` while a key is written, `•••••••• set` after, and this
            // provider's state, not the first one drawn.
            if field.placeholder != placeholder {
                field.placeholder = placeholder.to_string();
                field.state.update(cx, |state, cx| {
                    state.set_placeholder(placeholder.to_string(), window, cx);
                });
            }
            return field.state.clone();
        }
        let shown_placeholder = placeholder.to_string();
        let state = cx.new(|cx| {
            let state = InputState::new(window, cx).masked(masked);
            state.placeholder(shown_placeholder)
        });
        state.update(cx, |state, cx| {
            state.set_value(value.to_string(), window, cx);
        });
        let key = id.to_string();
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, window, cx| {
                // `enter` in the Skills page's Name field creates the skill.
                if key == skills::NAME_KEY && matches!(event, InputEvent::PressEnter { .. }) {
                    this.create_named(cx);
                    return;
                }
                // `enter` in the Plugins page's Add box installs, in its New
                // box makes the plugin.
                if matches!(event, InputEvent::PressEnter { .. }) {
                    if key == plugins::ADD_KEY {
                        this.plugins_install_typed(cx);
                        return;
                    }
                    if key == plugins::NEW_KEY {
                        this.plugins_create(cx);
                        return;
                    }
                }
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let text = state.read(cx).value().to_string();
                    this.leave_field(&key, text, window, cx);
                }
            },
        );
        self.fields.inputs.insert(
            id.to_string(),
            SettingInput {
                state: state.clone(),
                shown: value.to_string(),
                placeholder: placeholder.to_string(),
                secret: masked,
                reach: Reach::default(),
                _subscription: subscription,
            },
        );
        state
    }

    /// Show the config's value in every field at the next draw (another
    /// provider was chosen, a form was reset).
    fn resync_fields(&mut self, prefix: &str) {
        for id in self.fields.inputs.keys() {
            if id.starts_with(prefix) {
                self.fields.force.insert(id.clone());
            }
        }
    }

    /// A field was left (`enter` or focus away) holding `text`: save it if
    /// it is not what it showed.
    fn leave_field(&mut self, id: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.fields.inputs.get_mut(id) else {
            return;
        };
        // What a secret's eye showed is part of the edit: leaving the box,
        // saved or not, masks it again (tui.md §6, `ctrl+r show`).
        if field.secret {
            field
                .state
                .update(cx, |state, cx| state.set_masked(true, window, cx));
        }
        if field.shown == text {
            // `Custom` was chosen and the box left as it was: the select goes
            // back to the accent in force.
            if id == "a.accent" && self.appearance.custom_left_unchanged() {
                cx.notify();
            }
            return;
        }
        // The Skills page's name is read by its Create button, and kept as
        // typed until then.
        if id.starts_with("s.") {
            return;
        }
        field.shown.clone_from(&text);
        // Whatever the save does, the field shows the config's value next.
        self.fields.force.insert(id.to_string());
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some((page, rest)) = id.split_once('.') else {
            return;
        };
        match page {
            "p" => self.save_provider_field(rest, &text, cx),
            "m" => self.save_models_field(rest, &text, cx),
            "i" => self.save_integrations_field(rest, &text, window, cx),
            "a" => self.save_app_field(rest, &text, window, cx),
            _ => {}
        }
        cx.notify();
    }

    // -- saving ---------------------------------------------------------

    /// A config change was handed to the writer: tell the tray, write the file
    /// off this thread, and rebuild the agent from it, saying `message` when it
    /// has. The work holds no sheet: it ends whether or not this one is up.
    fn saved(
        &mut self,
        message: Option<String>,
        renames: Vec<(ProviderName, ProviderName)>,
        cx: &mut Context<Self>,
    ) {
        let config = self.backend.saver.config();
        self.security.forget();
        self.backend.config_saved(&config, cx);
        let work = self.backend.bridge.run(jobs::reload_agent(
            self.backend.saver.clone(),
            self.backend.op_tx.clone(),
            self.backend.session_id(cx),
            renames,
        ));
        let (backend, window, app) = (self.backend.clone(), cx.entity().downgrade(), cx.to_async());
        cx.foreground_executor()
            .spawn(async move {
                let outcome = work.await;
                app.update(|cx| match outcome {
                    Ok(reloaded) => {
                        backend.land(&reloaded, cx);
                        // What the agent reports follows what it was rebuilt on.
                        let _ = window.update(cx, |settings, cx| {
                            settings.context.expire();
                            settings.security.forget();
                            cx.notify();
                        });
                        if let Some((tone, words)) = outcome_words(&reloaded, message) {
                            let _ = window.update(cx, |settings, cx| settings.say(tone, words, cx));
                        }
                    }
                    Err(failed) => {
                        let _ = window.update(cx, |settings, cx| {
                            settings.say(Tone::Err, failed.to_string(), cx);
                        });
                    }
                });
            })
            .detach();
        cx.notify();
    }

    /// What a provider operation answered: say its words, rebuild the agent,
    /// or write a key off this thread.
    fn effect(&mut self, effect: agent::provider_ops::Effect, cx: &mut Context<Self>) {
        use agent::provider_ops::Effect;
        match effect {
            Effect::Nothing => {}
            Effect::Reload => self.saved(None, Vec::new(), cx),
            Effect::ReloadWith(words) => self.saved(Some(words), Vec::new(), cx),
            Effect::Renamed { from, to, message } => {
                self.saved(Some(message), vec![(from, to)], cx);
            }
            Effect::WriteKey(job) => self.write_key(*job, cx),
            Effect::Say(words) => self.say(Tone::Err, words, cx),
        }
        cx.notify();
    }

    /// Run a key job to its end, whole: the keyring's step on a thread of its
    /// own (it can wait as long as the person does), the config's half, the
    /// steps the keyring still owes, the file and the agent's rebuild, all on
    /// the runtime holding no sheet (`jobs`). Nothing else changes meanwhile,
    /// in this sheet or one opened later (`Saver::begin_key`); the sheet, if
    /// it is up when the job ends, is told the outcome.
    fn write_key(&mut self, job: agent::provider_ops::KeyJob, cx: &mut Context<Self>) {
        if !self.backend.saver.begin_key(job.provider()) {
            self.say(
                Tone::Err,
                format!("Still waiting for API key save; {}", job.not_started()),
                cx,
            );
            if let Some(form) = self.providers.form.as_mut() {
                form.saving = false;
            }
            return;
        }
        let work = self.backend.bridge.run(jobs::run_key_job(
            self.backend.saver.clone(),
            self.backend.op_tx.clone(),
            self.backend.session_id(cx),
            job,
        ));
        let (backend, window, app) = (self.backend.clone(), cx.entity().downgrade(), cx.to_async());
        cx.foreground_executor()
            .spawn(async move {
                let outcome = work.await;
                app.update(|cx| land_key(outcome, &backend, &window, cx));
            })
            .detach();
        cx.notify();
    }

    /// A switch's handler that changes this sheet.
    pub(super) fn on_switch(
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |on, _, cx| {
            let on = *on;
            let _ = this.update(cx, |settings, cx| change(settings, on, cx));
        }
    }

    // -- drawing --------------------------------------------------------

    /// The left column: the search field over the section list, which gives
    /// way to the rows the search found while the field holds text.
    fn nav(&self, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let list = if self.searching() {
            self.found_list(tokens, cx)
        } else {
            self.section_list(tokens, cx)
        };
        v_flex()
            .id("settings-sections")
            .test_support()
            .w(px(SECTIONS_WIDTH))
            .flex_none()
            .h_full()
            .bg(tokens.sunk)
            .border_r_1()
            .border_color(tokens.line)
            // `↑ ↓` walk the rows found; a single-line field has no use for
            // them.
            .capture_action(cx.listener(|settings, _: &MoveUp, _, cx| {
                if settings.move_found(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|settings, _: &MoveDown, _, cx| {
                if settings.move_found(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(shell::search_field(
                "settings-search",
                &self.search.input,
                tokens,
            ))
            .child(
                v_flex()
                    .id("settings-section-list")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .py(px(10.))
                    .overflow_y_scroll()
                    .track_scroll(&self.search.scroll)
                    .children(list),
            )
            .into_any_element()
    }

    /// The sections in their four groups.
    fn section_list(&self, tokens: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.section;
        NavGroup::ALL
            .into_iter()
            .map(|group| {
                v_flex()
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(space::LARGE))
                            .pb(px(space::SMALL))
                            .slot(TextRole::Meta, tokens)
                            .strong()
                            .text_color(tokens.hint)
                            .child(group.name()),
                    )
                    .children(group.sections().map(|section| {
                        let here = section == current;
                        let paint = if here { tokens.text } else { tokens.muted };
                        h_flex()
                            .id(("settings-section", section as usize))
                            .test_support()
                            .gap(px(10.))
                            .items_center()
                            .px(px(space::LARGE + space::XS))
                            .h(px(space::row(tokens.size)))
                            .cursor_pointer()
                            .text_color(paint)
                            .border_l_2()
                            .border_color(if here { tokens.accent } else { tokens.clear() })
                            .when(here, |item| item.bg(tokens.raised))
                            .aria_label(section.name())
                            .child(PageIcon::Settings(section).painted(paint).flex_none())
                            .child(
                                div()
                                    .id(("settings-section-name", section as usize))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .child(section.name()),
                            )
                            .on_click(cx.listener(move |settings, _, window, cx| {
                                settings.open_section(section, window, cx);
                            }))
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The words under the content: the last thing said.
    fn status_line(&self, tokens: &Tokens) -> Option<AnyElement> {
        let (tone, words) = self.status.as_ref()?;
        Some(
            div()
                .id("settings-status")
                .test_support()
                .flex_none()
                .px(px(28.))
                .py(px(8.))
                .border_t_1()
                .border_color(tokens.line)
                .slot(TextRole::Meta, tokens)
                .text_color(tone.colour(tokens))
                .child(words.clone())
                .into_any_element(),
        )
    }
}

impl Render for SettingsSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *tokens(cx);
        self.fields.begin_frame();
        // What Settings › Skills lists and the search finds, read again only
        // when it went stale or the session in front changed.
        let _ = self.skills_found(cx);
        let _ = self.plugins_found(cx);
        self.note_session(cx);
        let aim = self.aim.clone();
        // Where the element was is only what this frame says: a page that
        // does not draw it leaves it unplaced.
        if let Some(aim) = &aim {
            aim.forget();
        }
        let content = kit::aiming(aim.as_ref(), || match self.section {
            NavSection::Providers => self.providers_page(&tokens, window, cx),
            NavSection::Defaults => self.defaults_page(&tokens, window, cx),
            NavSection::Effort => self.effort_page(&tokens, window, cx),
            NavSection::Context => self.context_page(&tokens, window, cx),
            NavSection::Permissions => self.permissions_page(&tokens, cx),
            NavSection::Security => self.security_page(&tokens, window, cx),
            NavSection::Profiles => self.profiles_page(&tokens, cx),
            NavSection::Capabilities => self.capabilities_page(&tokens, window, cx),
            NavSection::Skills => self.skills_page(&tokens, window, cx),
            NavSection::Plugins => self.plugins_page(&tokens, window, cx),
            NavSection::Mcp => self.mcp_page(&tokens, window, cx),
            NavSection::WebSearch => self.web_search_page(&tokens, window, cx),
            NavSection::Editor => self.editor_page(&tokens, window, cx),
            NavSection::Appearance => self.appearance_page(&tokens, window, cx),
            NavSection::Logs => self.logs_page(&tokens, window, cx),
        });
        self.release_gone_fields(window, cx);
        self.arrive(window, cx);
        let nav = self.nav(&tokens, cx);
        let status = self.status_line(&tokens);
        // The sheet around it keeps the key context and the keys that close
        // it (`shell`'s `sheet`).
        h_flex()
            .id("settings")
            .test_support()
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(
                |settings, event: &gpui_kit::MouseDownEvent, window, cx| {
                    settings.leave_focused(event.position, window, cx);
                },
            ))
            .size_full()
            .text_color(tokens.text)
            .slot(TextRole::Ui, &tokens)
            .child(nav)
            .child(
                v_flex()
                    .id("settings-content")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().flex_1().min_h_0().child(content))
                    .children(status),
            )
    }
}

impl EventEmitter<Close> for SettingsSheet {}

impl SettingsSheet {
    /// A config change was handed to the writer and needs no rebuild of the
    /// agent (the app's own preferences, the logs): tell the tray
    /// and write the file off this thread, saying `message` when it is there.
    fn written(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        let config = self.backend.saver.config();
        self.backend.config_saved(&config, cx);
        let saver = self.backend.saver.clone();
        let work = self.backend.bridge.run(async move {
            tokio::task::spawn_blocking(move || saver.flush())
                .await
                .map_err(SaveError::from)
                .and_then(|flushed| flushed.map_err(SaveError::from))
        });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| match outcome {
                Ok(Ok(())) => {
                    if let Some(words) = message {
                        settings.say(Tone::Muted, words, cx);
                    }
                }
                Ok(Err(why)) => {
                    settings.say(
                        Tone::Err,
                        agent::present::config_not_saved(&why.to_string()),
                        cx,
                    );
                }
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }
}

impl SettingsSheet {
    /// Where the box `id` takes its bounds as it is drawn: a secret's box
    /// ([`kit::secret_box`]), made by [`Self::field`] first.
    fn reach_of(&self, id: &str) -> Reach {
        self.fields
            .inputs
            .get(id)
            .map(|field| field.reach.clone())
            .unwrap_or_default()
    }

    /// The input box `id` (`p.key`, `a.editor`), once a frame has drawn it; for
    /// a test that types into it.
    #[must_use]
    pub fn input_of(&self, id: &str) -> Option<Entity<InputState>> {
        self.fields.inputs.get(id).map(|field| field.state.clone())
    }
}

impl SettingsSheet {
    /// Something was pressed outside the fields being typed in: leave every one
    /// that holds what it did not show, so a button or a row sees the typed
    /// values (Create provider with the key just typed, Test connection, a
    /// section change). Focus does not move on a press of a plain element, so no
    /// `Blur` says it; this does. A press inside the field that has the keyboard
    /// is the caret moving, not a leaving.
    fn leave_focused(
        &mut self,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The row a search marked is marked until something is pressed.
        if self.aim.take().is_some() {
            cx.notify();
        }
        self.leave_dirty(Some(at), window, cx);
    }

    /// `esc`, the sheet's ladder (§6): the search, then an open list, then an
    /// open delete question, then a field that has the keyboard (left, and
    /// saved as any leaving saves it), then the sheet. A widget with an `esc`
    /// of its own has taken it before this.
    pub(in crate::views) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clear_search(window, cx) {
            return;
        }
        // The colour picker is drawn by the sheet, and `esc` closes it with the
        // colour it shows kept: it goes before the sheet does.
        if self.close_picker(window, cx) {
            return;
        }
        // The menu of a searchable select that is open (Model, Font): its
        // search field has the keyboard, and the key would close the sheet.
        if self.model_menu_open(window, cx) || self.font_menu_open(window, cx) {
            window.dispatch_action(Box::new(gpui_kit::base::actions::Cancel), cx);
            return;
        }
        // The Protocol and Engine lists, the Add plugin menu and the delete
        // questions are drawn by the sheet, with no keyboard of their own:
        // they go first.
        if self.providers.menu.take().is_some()
            || (self.section == NavSection::Plugins && self.plugins.dismiss())
        {
            cx.notify();
        } else if self.providers.asking_delete || self.integrations.asking_delete {
            self.providers.asking_delete = false;
            self.integrations.asking_delete = false;
            cx.notify();
        } else if self.editing(window, cx) {
            self.leave_for_close(window, cx);
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            self.close(window, cx);
        }
    }

    /// The row a search took the sheet to has been drawn: its text box takes
    /// the keyboard if the page drew it (a box made for another page is not
    /// drawn, and the keyboard stays with the search field), and once the frame
    /// has laid it out the page scrolls to bring it into view (and draws again)
    /// unless the sheet has been taken somewhere else by then.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spot) = self.arrival.take() else {
            return;
        };
        let drawn = spot.field.filter(|key| self.fields.drawn.contains(key));
        if let Some(field) = drawn.and_then(|key| self.fields.inputs.get(&key)) {
            field.state.update(cx, |state, cx| state.focus(window, cx));
        }
        let Some(aim) = self.aim.clone() else {
            return;
        };
        let sheet = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = sheet.update(cx, |settings, cx| {
                // Another aim, or none, is another page's offset to keep.
                if settings.aim.as_ref().is_some_and(|now| now.same(&aim)) {
                    aim.reveal(&settings.scroll);
                    cx.notify();
                }
            });
        });
    }

    /// A field that has the keyboard and was not drawn this time (its page
    /// is gone) gives it back to the sheet, so `esc` is the sheet's.
    fn release_gone_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.fields.inputs.iter().any(|(id, field)| {
            !self.fields.drawn.contains(id)
                && gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window)
        });
        if gone {
            window.focus(&self.focus, cx);
        }
    }

    /// A field is being edited: it has the keyboard.
    #[must_use]
    pub fn editing(&self, window: &Window, cx: &App) -> bool {
        self.fields
            .inputs
            .values()
            .any(|field| gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window))
    }

    /// Close the sheet (it tells the window, which takes it away), saving a
    /// field mid-edit first: `esc`, `⌘W`, the `×` and a press on the scrim end
    /// here.
    pub(in crate::views) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_for_close(window, cx);
        cx.emit(Close);
    }

    /// The sheet is closing or giving way to Help, with a field mid-edit: save
    /// it first, as leaving it does.
    pub(in crate::views) fn leave_for_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A colour the picker has put in force and not saved is saved too.
        self.close_picker(window, cx);
        self.leave_dirty(None, window, cx);
    }

    fn leave_dirty(
        &mut self,
        pressed: Option<gpui_kit::Point<gpui_kit::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut dirty: Vec<(String, String)> = Vec::new();
        let mut left_alone = false;
        for (id, field) in &self.fields.inputs {
            let text = field.state.read(cx).value().to_string();
            let focused = gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window);
            // A secret's eye is in its box: a press on it is not a leaving.
            let inside = pressed.is_some_and(|at| {
                field.state.read(cx).input_bounds().contains(&at)
                    || field.reach.get().is_some_and(|reach| reach.contains(&at))
            });
            if text == field.shown {
                // The accent box left as it was: if `Custom` was chosen for
                // it, nothing was typed, and the select goes back.
                left_alone |= id == "a.accent" && !(focused && inside);
                continue;
            }
            if focused && inside {
                continue;
            }
            dirty.push((id.clone(), text));
        }
        if left_alone && self.appearance.custom_left_unchanged() {
            cx.notify();
        }
        dirty.sort();
        for (id, text) in dirty {
            self.leave_field(&id, text, window, cx);
        }
    }
}

impl SettingsSheet {
    /// The words box `id` shows when it is empty, as the sheet last set them;
    /// for a test.
    #[must_use]
    pub fn placeholder_of(&self, id: &str) -> Option<String> {
        self.fields
            .inputs
            .get(id)
            .map(|field| field.placeholder.clone())
    }
}

/// A box the last frame drew, as a test reads it: its key, the text it holds,
/// the words it shows when empty, and whether it was made masked.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct BoxDrawn {
    id: String,
    value: String,
    placeholder: String,
    masked: bool,
}

#[cfg(test)]
impl SettingsSheet {
    /// The boxes the last frame drew, by key: those of the field book whose
    /// key is among the drawn.
    fn boxes_drawn(&self, cx: &App) -> Vec<BoxDrawn> {
        let mut boxes: Vec<BoxDrawn> = self
            .fields
            .inputs
            .iter()
            .filter(|(id, _)| self.fields.drawn.contains(*id))
            .map(|(id, field)| BoxDrawn {
                id: id.clone(),
                value: field.state.read(cx).value().to_string(),
                placeholder: field.placeholder.clone(),
                masked: field.secret,
            })
            .collect();
        boxes.sort_by(|one, other| one.id.cmp(&other.id));
        boxes
    }

    /// The keys of every box the field book holds, drawn or not, in order.
    fn boxes_held(&self) -> Vec<String> {
        let mut held: Vec<String> = self.fields.inputs.keys().cloned().collect();
        held.sort();
        held
    }
}
