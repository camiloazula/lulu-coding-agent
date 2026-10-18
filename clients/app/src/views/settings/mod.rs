//! The Settings window (`app.md` §10): a window of its own, 1040 × 720 at
//! first, its size kept; twelve sections on the left in four groups and the
//! section's content on the right. Every field saves as you leave it, through
//! the SDK's operations (`agent::provider_ops`, `agent::provider_form`,
//! `agent::capability_rows`, `agent::mcp_config`, the config writer), the way
//! the terminal UI's sheets do, with the same rules and the same words. The
//! window is the saved config; the tray's popovers are the session's.

mod app_prefs;
mod integrations;
pub mod jobs;
pub mod kit;
mod model_pages;
mod providers;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent::capabilities_core::Registry;
use agent::{AgentOp, ProviderName};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, size, AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity,
    FocusHandle, FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window, WindowOptions,
};

use self::kit::Tone;
use super::{Link, Workspace};
use crate::bridge::Bridge;
use crate::sections::{Group, Section};
use crate::settings::Saver;
use crate::theme::{tokens, Tokens};

/// The window's first size (`app.md` §10).
pub const SIZE: (f32, f32) = (1040., 720.);
/// The least it may be made.
const MIN_SIZE: (f32, f32) = (860., 560.);
/// The section list's width.
const SECTIONS_WIDTH: f32 = 220.;

/// What the integrations pages act on: the registry the capabilities are read
/// from, and the two capabilities the app holds itself.
#[derive(Clone)]
pub struct Integrations {
    pub registry: Arc<Registry>,
    pub mcp: Arc<capability_mcp::McpCapability>,
    pub browser: Arc<capability_browser::BrowserCapability>,
}

impl Global for Integrations {}

/// What the Settings window reaches the running app through: set when the
/// conversation's window opens, read when Settings opens from anywhere.
#[derive(Clone)]
pub struct Hub {
    pub link: Link,
    pub workspace: Option<WeakEntity<Workspace>>,
}

impl Global for Hub {}

/// The conversation's window opened: Settings may reach the app through it.
pub(super) fn register(link: &Link, workspace: WeakEntity<Workspace>, cx: &mut App) {
    cx.set_global(Hub {
        link: link.clone(),
        workspace: Some(workspace),
    });
}

/// Everything the window saves and reloads through.
#[derive(Clone)]
pub struct Backend {
    pub saver: Arc<Saver>,
    pub bridge: Bridge,
    /// The agent, to rebuild from the saved config. Absent in a window with no
    /// agent behind it (a test's).
    pub op_tx: Option<tokio::sync::mpsc::Sender<AgentOp>>,
    pub integrations: Option<Integrations>,
    /// The conversation's window, whose tray follows a saved change.
    pub workspace: Option<WeakEntity<Workspace>>,
    /// The Lulu home as the UI names it (`~/.lulu`).
    pub home: String,
}

impl Backend {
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
                    .read_with(cx, |ws, _| ws.current.clone())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    }

    /// Hand the conversation's window the config that was just saved.
    fn config_saved(&self, config: &agent::Config, cx: &mut App) {
        crate::settings::Editor::remember(config, cx);
        if let Some(workspace) = &self.workspace {
            let config = config.clone();
            let _ = workspace.update(cx, |ws, cx| {
                ws.facts.set_config(config);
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
        let _ = workspace.update(cx, |ws, cx| {
            ws.facts.reloaded(config, &renames, model);
            cx.notify();
        });
    }
}

/// What a finished save says: why it did not work, else `message`.
fn outcome_words(reloaded: &jobs::Reloaded, message: Option<String>) -> Option<(Tone, String)> {
    if let Err(why) = &reloaded.flushed {
        return Some((Tone::Err, format!("Could not save the config: {why}")));
    }
    if let Some(Err(why)) = &reloaded.agent {
        return Some((Tone::Err, format!("The agent could not use it: {why}")));
    }
    message.map(|words| (Tone::Muted, words))
}

/// A key job ended (or its task was lost): tell the tray and, if the window
/// that started it is still open, the window.
fn land_key(
    outcome: Result<jobs::KeyRun, crate::bridge::Failed>,
    backend: &Backend,
    window: &WeakEntity<SettingsWindow>,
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
/// it shows now.
struct Field {
    state: Entity<InputState>,
    shown: String,
    placeholder: String,
    _subscription: Subscription,
}

/// The one Settings window, once it is open, and the section last shown.
struct Open {
    window: AnyWindowHandle,
    view: WeakEntity<SettingsWindow>,
}

impl Global for Open {}

/// The section the window showed last, and the size it had. The shell
/// watches it to keep the size between launches.
#[derive(Clone, Copy)]
pub(in crate::views) struct Remembered {
    section: Section,
    size: Option<(f32, f32)>,
}

impl Global for Remembered {}

/// The size the window was last left at, if it has been.
#[must_use]
pub fn kept_size(cx: &App) -> Option<(f32, f32)> {
    remembered(cx).size
}

/// The window opens at `size`: what the last launch left, read from the
/// app's state.
pub(in crate::views) fn keep_size(size: (f32, f32), cx: &mut App) {
    let mut now = remembered(cx);
    now.size = Some(size);
    cx.set_global(now);
}

fn remembered(cx: &App) -> Remembered {
    cx.try_global::<Remembered>()
        .copied()
        .unwrap_or(Remembered {
            section: Section::Providers,
            size: None,
        })
}

/// `kept` as the window may open: not under its least, and not larger than
/// the screen it opens on (a size kept on a larger display).
fn fitted(kept: (f32, f32), screen: Option<(f32, f32)>) -> (f32, f32) {
    let (mut width, mut height) = (kept.0.max(MIN_SIZE.0), kept.1.max(MIN_SIZE.1));
    if let Some((room_w, room_h)) = screen {
        width = width.min(room_w.max(MIN_SIZE.0));
        height = height.min(room_h.max(MIN_SIZE.1));
    }
    (width, height)
}

/// The window's options: the transparent title bar the rest of the app
/// uses, at the size it had, or Settings' first.
fn options(cx: &App) -> WindowOptions {
    let screen = cx.primary_display().map(|display| {
        let size = display.bounds().size;
        (f32::from(size.width), f32::from(size.height))
    });
    let (width, height) = fitted(remembered(cx).size.unwrap_or(SIZE), screen);
    WindowOptions {
        window_bounds: Some(gpui_kit::WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        ))),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        ..TitleBar::window_options()
    }
}

/// What opens the window on a section: `None` is the one last shown
/// (`/settings`, `⌘,`), and `provider` is the one to show in Providers (the
/// model popover's link).
#[derive(Debug, Clone, Default)]
pub struct Show {
    pub section: Option<Section>,
    pub provider: Option<ProviderName>,
}

impl Show {
    #[must_use]
    pub fn section(section: Section) -> Self {
        Self {
            section: Some(section),
            provider: None,
        }
    }

    #[must_use]
    pub fn provider(provider: ProviderName) -> Self {
        Self {
            section: Some(Section::Providers),
            provider: Some(provider),
        }
    }
}

/// Open the Settings window on `show`, or bring the open one forward and show
/// it there. Needs the running app (`Hub`), set when the conversation's
/// window opened.
pub fn open(show: Show, cx: &mut App) {
    let Some(hub) = cx.try_global::<Hub>() else {
        tracing::warn!("Settings was asked for before the app started");
        return;
    };
    let integrations = cx.try_global::<Integrations>().cloned();
    let backend = Backend::of(hub, integrations);
    open_with(backend, show, cx);
}

/// [`open`] over `backend`: a test's window has none of the app's.
pub fn open_with(backend: Backend, show: Show, cx: &mut App) -> Option<Entity<SettingsWindow>> {
    if let Some(open) = cx.try_global::<Open>() {
        let (window, view) = (open.window, open.view.clone());
        let shown = window.update(cx, |_, window, cx| {
            let _ = view.update(cx, |settings, cx| settings.show(&show, window, cx));
            window.activate_window();
        });
        if shown.is_ok() {
            return view.upgrade();
        }
    }
    let section = show.section.unwrap_or_else(|| remembered(cx).section);
    let mut made = None;
    let opened = cx.open_window(options(cx), |window, cx| {
        let settings = cx.new(|cx| SettingsWindow::new(backend, section, &show, window, cx));
        made = Some(settings.clone());
        cx.new(|cx| gpui_kit::component::Root::new(settings, window, cx))
    });
    match (opened, made) {
        (Ok(window), Some(view)) => {
            cx.set_global(Open {
                window: window.into(),
                view: view.downgrade(),
            });
            Some(view)
        }
        (Err(failed), _) => {
            tracing::error!("open the Settings window: {failed}");
            None
        }
        (Ok(_), None) => None,
    }
}

pub struct SettingsWindow {
    section: Section,
    backend: Backend,
    fields: HashMap<String, Field>,
    /// The fields the last draw put on the page: one that has the keyboard
    /// and is not among them is gone, and the keyboard goes back to the window.
    drawn: HashSet<String>,
    /// Fields to show the config's value in at the next draw, whatever they
    /// hold (a refusal puts the saved value back; a key typed is cleared).
    force: HashSet<String>,
    providers: providers::State,
    models: model_pages::State,
    integrations: integrations::State,
    /// The last words the window said, and how.
    status: Option<(Tone, String)>,
    /// Takes the keyboard when a field is left with `esc`, so the next `esc`
    /// is the window's.
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SettingsWindow {
    pub fn new(
        backend: Backend,
        section: Section,
        show: &Show,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The size the window has now is the size it opens at next time.
        let resized = cx.observe_window_bounds(window, |_, window, cx| {
            let bounds = window.bounds();
            let mut now = remembered(cx);
            now.size = Some((f32::from(bounds.size.width), f32::from(bounds.size.height)));
            cx.set_global(now);
        });
        let mut this = Self {
            section,
            backend,
            fields: HashMap::new(),
            drawn: HashSet::new(),
            force: HashSet::new(),
            providers: providers::State::default(),
            models: model_pages::State::default(),
            integrations: integrations::State::default(),
            status: None,
            focus: cx.focus_handle(),
            _subscriptions: vec![resized],
        };
        // The close button with a field mid-edit saves it first.
        let closing = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = closing.update(cx, |settings, cx| settings.leave_for_close(window, cx));
            true
        });
        this.show(show, window, cx);
        // The window has the keyboard from the start, so `esc` is its own
        // before any field is.
        window.focus(&this.focus, cx);
        this
    }

    /// Show `show.section`, or the one last shown.
    pub fn show(&mut self, show: &Show, window: &mut Window, cx: &mut Context<Self>) {
        let section = show.section.unwrap_or(self.section);
        self.go(section, window, cx);
        if let Some(provider) = &show.provider {
            self.select_provider(provider.clone(), cx);
        }
    }

    /// The section on show, for a test.
    #[must_use]
    pub fn section(&self) -> Section {
        self.section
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

    fn go(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        // A field of the page being left may have the keyboard; it is not drawn
        // on the next page, and `esc` must still be the window's.
        window.focus(&self.focus, cx);
        if self.section != section {
            self.status = None;
        }
        self.section = section;
        let mut now = remembered(cx);
        now.section = section;
        cx.set_global(now);
        match section {
            Section::Providers => self.enter_providers(cx),
            Section::Defaults => self.enter_defaults(cx),
            Section::Mcp => self.enter_mcp(cx),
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
        id: &str,
        value: &str,
        placeholder: &str,
        masked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let forced = self.force.remove(id);
        self.drawn.insert(id.to_string());
        if let Some(field) = self.fields.get_mut(id) {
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
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let text = state.read(cx).value().to_string();
                    this.leave_field(&key, text, window, cx);
                }
            },
        );
        self.fields.insert(
            id.to_string(),
            Field {
                state: state.clone(),
                shown: value.to_string(),
                placeholder: placeholder.to_string(),
                _subscription: subscription,
            },
        );
        state
    }

    /// Show the config's value in every field at the next draw (another
    /// provider was chosen, a form was reset).
    fn resync_fields(&mut self, prefix: &str) {
        for id in self.fields.keys() {
            if id.starts_with(prefix) {
                self.force.insert(id.clone());
            }
        }
    }

    /// A field was left (`enter` or focus away) holding `text`: save it if
    /// it is not what it showed.
    fn leave_field(&mut self, id: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get_mut(id) else {
            return;
        };
        if field.shown == text {
            return;
        }
        field.shown.clone_from(&text);
        // Whatever the save does, the field shows the config's value next.
        self.force.insert(id.to_string());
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
            "a" => self.save_app_field(rest, &text, cx),
            _ => {}
        }
        cx.notify();
    }

    // -- saving ---------------------------------------------------------

    /// A config change was handed to the writer: tell the tray, write the file
    /// off this thread, and rebuild the agent from it, saying `message` when it
    /// has. The work holds no window: it ends whether or not this one is open.
    fn saved(
        &mut self,
        message: Option<String>,
        renames: Vec<(ProviderName, ProviderName)>,
        cx: &mut Context<Self>,
    ) {
        let config = self.backend.saver.config();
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
    /// the runtime holding no window (`jobs`). Nothing else changes meanwhile,
    /// in this window or one opened later (`Saver::begin_key`); the window, if
    /// it is open when the job ends, is told the outcome.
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

    /// A switch's handler that changes this window.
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

    fn nav(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let current = self.section;
        v_flex()
            .id("settings-sections")
            .test_support()
            .w(px(SECTIONS_WIDTH))
            .flex_none()
            .h_full()
            .py(px(10.))
            .bg(t.sunk)
            .border_r_1()
            .border_color(t.line)
            .overflow_y_scroll()
            .children(Group::ALL.into_iter().map(|group| {
                v_flex()
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(12.))
                            .pb(px(4.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.hint)
                            .child(group.name().to_uppercase()),
                    )
                    .children(group.sections().map(|section| {
                        let here = section == current;
                        h_flex()
                            .id(("settings-section", section as usize))
                            .test_support()
                            .px(px(20.))
                            .py(px(7.))
                            .cursor_pointer()
                            .text_color(if here { t.text } else { t.muted })
                            .border_l_2()
                            .border_color(if here { t.accent } else { t.clear() })
                            .when(here, |item| item.bg(t.raised))
                            .aria_label(section.name())
                            .child(section.name())
                            .on_click(cx.listener(move |settings, _, window, cx| {
                                settings.go(section, window, cx);
                            }))
                    }))
            }))
            .into_any_element()
    }

    /// The words under the content: the last thing said.
    fn status_line(&self, t: &Tokens) -> Option<AnyElement> {
        let (tone, words) = self.status.as_ref()?;
        Some(
            div()
                .id("settings-status")
                .test_support()
                .flex_none()
                .px(px(28.))
                .py(px(8.))
                .border_t_1()
                .border_color(t.line)
                .text_size(px(12.))
                .text_color(tone.colour(t))
                .child(words.clone())
                .into_any_element(),
        )
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *tokens(cx);
        self.drawn.clear();
        let content = match self.section {
            Section::Providers => self.providers_page(&t, window, cx),
            Section::Defaults => self.defaults_page(&t, window, cx),
            Section::Effort => self.effort_page(&t, cx),
            Section::Permissions => self.permissions_page(&t, cx),
            Section::Profiles => self.profiles_page(&t, cx),
            Section::Capabilities => self.capabilities_page(&t, window, cx),
            Section::Mcp => self.mcp_page(&t, window, cx),
            Section::WebSearch => self.web_search_page(&t, window, cx),
            Section::Browser => self.browser_page(&t, window, cx),
            Section::Editor => self.editor_page(&t, window, cx),
            Section::Appearance => self.appearance_page(&t, cx),
            Section::Logs => self.logs_page(&t, window, cx),
        };
        self.release_gone_fields(window, cx);
        let nav = self.nav(&t, cx);
        let status = self.status_line(&t);
        v_flex()
            .id("settings")
            .test_support()
            .key_context(crate::keymap::SETTINGS)
            .track_focus(&self.focus)
            .on_action(cx.listener(|settings, _: &Escape, window, cx| {
                settings.escape(window, cx);
            }))
            .capture_any_mouse_down(cx.listener(
                |settings, event: &gpui_kit::MouseDownEvent, window, cx| {
                    settings.leave_focused(event.position, window, cx);
                },
            ))
            .on_action(
                cx.listener(|settings, action: &crate::keymap::Do, window, cx| {
                    if action.0 == crate::keymap::Act::CloseTop {
                        settings.close(window, cx);
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .size_full()
            .bg(t.bg)
            .text_color(t.text)
            .text_size(px(13.))
            .child(
                TitleBar::new().bg(t.sunk).border_color(t.line).child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Settings"),
                ),
            )
            .child(
                h_flex().flex_1().min_h_0().child(nav).child(
                    v_flex()
                        .id("settings-content")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(div().flex_1().min_h_0().child(content))
                        .children(status),
                ),
            )
    }
}

impl SettingsWindow {
    /// A config change was handed to the writer and needs no rebuild of the
    /// agent (the app's own preferences, the logs, the browser): tell the tray
    /// and write the file off this thread, saying `message` when it is there.
    fn written(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        let config = self.backend.saver.config();
        self.backend.config_saved(&config, cx);
        let saver = self.backend.saver.clone();
        let work = self.backend.bridge.run(async move {
            tokio::task::spawn_blocking(move || saver.flush())
                .await
                .map_err(|failed| failed.to_string())
                .and_then(|flushed| flushed)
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
                    settings.say(Tone::Err, format!("Could not save the config: {why}"), cx);
                }
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }
}

impl SettingsWindow {
    /// The input box `id` (`p.key`, `a.editor`), once a frame has drawn it; for
    /// a test that types into it.
    #[must_use]
    pub fn input_of(&self, id: &str) -> Option<Entity<InputState>> {
        self.fields.get(id).map(|field| field.state.clone())
    }
}

/// The open Settings window, if there is one.
#[must_use]
pub fn current(cx: &App) -> Option<Entity<SettingsWindow>> {
    cx.try_global::<Open>()?.view.upgrade()
}

impl SettingsWindow {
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
        self.leave_dirty(Some(at), window, cx);
    }

    /// `esc`, the window's ladder (§6): an open list, then an open delete
    /// question, then a field that has the keyboard (left, and saved as any
    /// leaving saves it), then the window. A widget with an `esc` of its own
    /// has taken it before this.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The Protocol and Engine lists and the delete questions are drawn
        // by the window, with no keyboard of their own: they go first.
        if self.providers.menu.take().is_some() {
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

    /// A field that has the keyboard and was not drawn this time (its page
    /// is gone) gives it back to the window, so `esc` is the window's.
    fn release_gone_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.fields.iter().any(|(id, field)| {
            !self.drawn.contains(id)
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
            .values()
            .any(|field| gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window))
    }

    /// Close the window, saving a field mid-edit first.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_for_close(window, cx);
        window.remove_window();
    }

    /// `⌘W` or the close button with a field mid-edit: save it first.
    fn leave_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_dirty(None, window, cx);
    }

    fn leave_dirty(
        &mut self,
        pressed: Option<gpui_kit::Point<gpui_kit::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut dirty: Vec<(String, String)> = Vec::new();
        for (id, field) in &self.fields {
            let text = field.state.read(cx).value().to_string();
            if text == field.shown {
                continue;
            }
            let focused = gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window);
            let inside =
                pressed.is_some_and(|at| field.state.read(cx).input_bounds().contains(&at));
            if focused && inside {
                continue;
            }
            dirty.push((id.clone(), text));
        }
        dirty.sort();
        for (id, text) in dirty {
            self.leave_field(&id, text, window, cx);
        }
    }
}

impl SettingsWindow {
    /// The words box `id` shows when it is empty, as the window last set them;
    /// for a test.
    #[must_use]
    pub fn placeholder_of(&self, id: &str) -> Option<String> {
        self.fields.get(id).map(|field| field.placeholder.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_size_is_fitted_to_the_least_and_to_the_screen() {
        assert_eq!(fitted((1100., 760.), None), (1100., 760.));
        assert_eq!(fitted((300., 200.), None), MIN_SIZE, "not under its least");
        assert_eq!(
            fitted((2400., 1500.), Some((1440., 900.))),
            (1440., 900.),
            "not larger than the screen"
        );
        assert_eq!(
            fitted((1100., 760.), Some((800., 500.))),
            MIN_SIZE,
            "a screen under the least still gets the least"
        );
    }
}
