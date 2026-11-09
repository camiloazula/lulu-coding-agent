//! Settings › Plugins (`app.md` §10, `plugins.md`): the Agent Plugins the
//! session in front finds, and the ones the registry offers, managed where
//! the other settings are.
//!
//! The header has the title, **Refresh** (it looks in the plugin folders
//! again, as `/plugins reload` does, and asks the registry for its index
//! again) and **Add plugin**, a split button: the face opens the Add panel
//! (a registry name, a folder or a git address, where it goes, **Install**,
//! and the install's report), the chevron a menu with **New plugin…** and
//! **Open plugins folder**.
//!
//! Under **Project** and **Global**, one row per plugin: a tile with its
//! first letter, its name with the one state that matters beside it (the
//! plugins capability's [`Pill`]), its description on one line and its
//! switch. A click on the row opens it in place: its state and folder, every
//! hook it declares with its matcher, `async` mark, timeout and the result of
//! its last check, every entry the loader refused (in `err`), its skills and
//! servers by count, and what can be done with it: **Trust** or **Untrust**
//! for a project plugin, **Reveal** for any, **Remove…** for one in a plugin
//! folder lulu may remove, which asks on the row first. Under **From the
//! registry**, the plugins the registry lists that are not installed, each
//! with **Install**.
//!
//! Every row and every change are the plugins capability's
//! (`capability_plugins::sheet`, `ops::run`, `install::add`), the terminal's
//! and the editor's too; a change is written to the user's config and the
//! agent rebuilt from it, as every page's is. Nothing blocks the window: the
//! registry's index (a `git clone`) and an install are awaited off the UI
//! thread through the bridge.
//!
//! The plugins are read once ([`Found`]) and kept until the page changes
//! them, the session in front changes, or the page is opened again: discovery
//! reads every manifest, too much for each draw. The registry's index is kept
//! for the page's life.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, Anchor, AnyElement, Bounds, BoxShadow, ClickEvent, Context,
    Global, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use lulu_sdk::capabilities::plugins::install::{self, AddReport};
use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, Removal, Step};
use lulu_sdk::capabilities::plugins::registry::{self, Index};
use lulu_sdk::capabilities::plugins::sheet::{
    self, AvailableRow, Entry, PillTone, GLOBAL_GROUP, PROJECT_GROUP, REGISTRY_GROUP,
};
use lulu_sdk::capabilities::plugins::{
    PluginsConfigExt as _, Roots, Scope, Source, DEFAULT_REGISTRY,
};

use super::kit::{self, Kind, Part, Tone};
use super::skills::SkillsAt;
use super::SettingsSheet;
use crate::icons::{Chrome, Glyph};
use crate::platform::{run, Platform};
use crate::theme::{space, Slot, Tokens, Type as _};

/// The page's headings.
pub const PROJECT: &str = PROJECT_GROUP;
pub const GLOBAL: &str = GLOBAL_GROUP;
pub const REGISTRY: &str = REGISTRY_GROUP;
/// A plugin's row.
pub const PLUGIN_ID: &str = "plugin";
/// A plugin the registry offers.
pub const OFFER_ID: &str = "plugin-offer";
/// A registry row's Install button.
const INSTALL_ID: &str = "plugin-install";
/// The Add panel's text box (a key the sheet does not save: the page reads it).
pub const ADD_KEY: &str = "s.plugin-add";
/// The New plugin panel's text box.
pub const NEW_KEY: &str = "s.plugin-new";
/// Where the Add panel's plugin goes.
const WHERE_ID: &str = "plugin-where";
/// A line of an install's report.
const REPORT_ID: &str = "plugin-report";
/// A hook line, a refused entry or a loader finding under a plugin's row.
const PLUGIN_HOOK_ID: &str = "plugin-hook";

/// The tile's side, and the room a row's text leaves it.
const TILE: f32 = 48.;
/// What the detail under a row is indented by: the tile and the gap after it
/// (and the row's own padding).
const DETAIL_INDENT: f32 = TILE + 14. + space::M;

/// Where the registry's index comes from. The app sets [`Self::Network`] when
/// it starts; a test sets [`Self::fixed`], so nothing it draws touches the
/// network. With neither set, the page has no registry section's rows.
#[derive(Clone)]
pub enum RegistryFeed {
    /// Clone the registry the config names (the default one when it names none).
    Network,
    /// This answer, at once.
    Fixed(Arc<Result<Index, String>>),
}

impl RegistryFeed {
    /// A feed that always answers `answer`.
    #[must_use]
    pub fn fixed(answer: Result<Index, String>) -> Self {
        Self::Fixed(Arc::new(answer))
    }
}

impl Global for RegistryFeed {}

/// What the page knows of the registry's index.
#[derive(Debug, Default)]
enum Registry {
    /// Not asked for: there is no feed, or the page was not shown yet.
    #[default]
    Off,
    Loading,
    Ready(Rc<Index>),
    Failed(String),
}

impl Registry {
    fn of(answer: Result<Index, String>) -> Self {
        match answer {
            Ok(index) => Self::Ready(Rc::new(index)),
            Err(why) => Self::Failed(why),
        }
    }
}

/// Which panel is open under the header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Panel {
    #[default]
    Closed,
    Add,
    New,
}

/// What an install ended as.
#[derive(Debug, Clone)]
enum Report {
    /// The plugin is in its folder; its check may have failed.
    Added { lines: Vec<String>, failed: bool },
    /// Nothing was installed.
    Refused(String),
}

/// What the page lists, read at once: the plugins `at` finds under a config,
/// global ones first, as the capability lists them.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub at: SkillsAt,
    pub entries: Vec<Entry>,
}

impl Found {
    /// Read the plugins `at` finds under `config`.
    #[must_use]
    pub fn read(config: &agent::Config, at: SkillsAt) -> Self {
        let entries = sheet::entries(config, &at.folders);
        Self { at, entries }
    }
}

/// The page's own state.
#[derive(Debug, Default)]
pub struct State {
    /// The removal being asked on its plugin's row: the plugin by its folder.
    removing: Option<Removal>,
    /// What the page lists, as last read.
    found: Rc<Found>,
    /// What the page lists was read since anything changed it; until then
    /// the next draw reads it again.
    fresh: bool,
    /// The registry's index, as last asked for.
    registry: Registry,
    /// Which ask for the index is the latest: an older answer is dropped.
    epoch: u64,
    panel: Panel,
    /// The Add plugin split button's menu is open.
    menu: bool,
    /// Where the split button's chevron was drawn: a press on it while the
    /// menu is open is the chevron's (it closes the menu), not a press outside
    /// the menu that closes it for the chevron's click to open it again.
    chevron: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The Add and New panels put the plugin in the project.
    project: bool,
    /// What is being installed: the Add panel's text, or a registry name.
    installing: Option<Install>,
    /// How the last install ended.
    report: Option<Report>,
    /// The plugins opened in place, by folder.
    open: HashSet<PathBuf>,
}

/// An install running.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Install {
    /// From the Add panel.
    Typed,
    /// From the registry's row of this name.
    Offered(String),
}

impl State {
    /// Read the plugins again before the next draw.
    pub(super) fn forget(&mut self) {
        self.fresh = false;
    }

    /// `esc` on the page: the Add plugin menu goes, else a removal being
    /// asked; `true` when one went.
    pub(super) fn dismiss(&mut self) -> bool {
        if self.menu {
            self.menu = false;
            return true;
        }
        self.removing.take().is_some()
    }

    /// What the page lists, as last read: what the sheet's search finds.
    pub(super) fn found(&self) -> &Found {
        &self.found
    }
}

impl SettingsSheet {
    /// What the page lists: read again when it went stale or the session in
    /// front reads plugins elsewhere, else as last read.
    pub(super) fn plugins_found(&mut self, cx: &gpui_kit::App) -> Rc<Found> {
        let at = self.skills_at(cx);
        if !self.plugins.fresh || self.plugins.found.at != at {
            self.plugins.found = Rc::new(Found::read(&self.backend.saver.config(), at));
            self.plugins.fresh = true;
        }
        Rc::clone(&self.plugins.found)
    }

    /// The page was shown: ask the registry for its index, once for the
    /// page's life.
    pub(super) fn plugins_enter(&mut self, cx: &mut Context<Self>) {
        self.plugins.forget();
        self.plugins.menu = false;
        if matches!(self.plugins.registry, Registry::Off) {
            self.registry_fetch(cx);
        }
    }

    /// The registry the config names.
    fn registry_url(&self) -> String {
        self.backend
            .saver
            .config()
            .plugins_registry()
            .unwrap_or_else(|| DEFAULT_REGISTRY.to_owned())
    }

    /// Ask the registry for its index, off this thread. An answer to an
    /// earlier ask is dropped. While a clone runs another is not started (a
    /// Refresh then waits for it): each can take up to git's time limit.
    fn registry_fetch(&mut self, cx: &mut Context<Self>) {
        let Some(feed) = cx.try_global::<RegistryFeed>().cloned() else {
            return;
        };
        if matches!(feed, RegistryFeed::Network)
            && matches!(self.plugins.registry, Registry::Loading)
        {
            return;
        }
        self.plugins.epoch += 1;
        let epoch = self.plugins.epoch;
        match feed {
            RegistryFeed::Fixed(answer) => {
                self.plugins.registry = Registry::of((*answer).clone());
            }
            RegistryFeed::Network => {
                self.plugins.registry = Registry::Loading;
                let roots = Roots::lulu(&self.skills_at(cx).folders);
                let work = self
                    .backend
                    .bridge
                    .run(install::fetch_registry(self.registry_url(), roots));
                cx.spawn(async move |this, cx| {
                    let outcome = work.await;
                    let _ = this.update(cx, |settings, cx| {
                        if settings.plugins.epoch != epoch {
                            return;
                        }
                        settings.plugins.registry = match outcome {
                            Ok(answer) => Registry::of(answer),
                            Err(failed) => Registry::Failed(failed.to_string()),
                        };
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Run `/plugins <form>` here (the composer, the palette and the page's
    /// own buttons hand it over), through the plugins capability's one flow.
    /// Reload is Refresh: the registry's index is asked for again too.
    /// Nothing is written while a key is being saved.
    pub fn plugins_command(&mut self, command: Command, cx: &mut Context<Self>) {
        if matches!(command, Command::Open(_)) {
            return;
        }
        if command == Command::Reload {
            self.registry_fetch(cx);
        }
        self.plugins_run(command, cx);
    }

    fn plugins_run(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let (config, at) = (self.backend.saver.config(), self.skills_at(cx));
        let step = ops::run(
            command,
            &Place {
                config: &config,
                profile: at.profile,
                workspace_dirs: &at.folders,
                skill_names: Some(capability_skills::skill_names),
            },
        );
        self.plugins_follow(step, cx);
    }

    /// The removal asked on a row was answered Remove.
    fn confirm_plugin_removal(&mut self, cx: &mut Context<Self>) {
        let Some(removal) = self.plugins.removing.take() else {
            return;
        };
        if self.refuse_while_busy(cx) {
            return;
        }
        let (config, at) = (self.backend.saver.config(), self.skills_at(cx));
        let step = removal.confirm(&Place {
            config: &config,
            profile: at.profile,
            workspace_dirs: &at.folders,
            skill_names: Some(capability_skills::skill_names),
        });
        self.plugins_follow(step, cx);
    }

    /// Do what the plugins capability says comes next: write and reload, ask
    /// on the plugin's row (opened and brought into view), or say why nothing
    /// was done.
    fn plugins_follow(&mut self, step: Step, cx: &mut Context<Self>) {
        match step {
            Step::Open(_) => {}
            Step::Save(saved) => {
                self.backend.saver.with_docs(|cfg, global, writer| {
                    agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                        for change in &saved.changes {
                            change.apply(doc);
                        }
                    });
                });
                self.plugins.forget();
                self.skills.forget();
                self.status = None;
                self.saved(Some(saved.words), Vec::new(), cx);
            }
            Step::Ask(removal) => {
                let found = self.plugins_found(cx);
                if let Some(row) = found
                    .entries
                    .iter()
                    .position(|entry| entry.dir == removal.dir)
                {
                    self.aim = Some(kit::Aim::new((PLUGIN_ID, row).into()));
                }
                self.plugins.open.insert(removal.dir.clone());
                self.plugins.removing = Some(removal);
                cx.notify();
            }
            Step::Refuse(words) => self.say(Tone::Err, words, cx),
        }
    }

    /// What the Add or New panel's text box holds.
    fn plugins_typed(&self, key: &str, cx: &gpui_kit::App) -> String {
        self.fields
            .get(key)
            .map(|field| field.state.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    /// Empty the text box `key` at the next draw.
    fn plugins_clear(&mut self, key: &str) {
        if let Some(field) = self.fields.get_mut(key) {
            field.shown = String::new();
            self.force.insert(key.to_string());
        }
    }

    /// Where a plugin the panels make goes: the project only when there is a
    /// workspace.
    fn plugins_scope(&self, cx: &gpui_kit::App) -> Scope {
        if self.plugins.project && !self.skills_at(cx).folders.is_empty() {
            Scope::Project
        } else {
            Scope::Global
        }
    }

    /// Install what the Add panel's text names (`enter` in the box, and
    /// Install).
    pub(super) fn plugins_install_typed(&mut self, cx: &mut Context<Self>) {
        if self.plugins.installing.is_some() {
            return;
        }
        let text = self.plugins_typed(ADD_KEY, cx);
        match Source::parse(&text) {
            Ok(source) => {
                let scope = self.plugins_scope(cx);
                self.plugins_install(Install::Typed, source, scope, cx);
            }
            Err(why) => {
                self.plugins.report = Some(Report::Refused(why));
                cx.notify();
            }
        }
    }

    /// Install the registry's plugin `name`, globally, from the index the page
    /// holds.
    fn plugins_install_offered(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.plugins.installing.is_some() {
            return;
        }
        let Registry::Ready(index) = &self.plugins.registry else {
            return;
        };
        match index.source_of(name, None, &self.registry_url()) {
            Ok(source) => {
                self.plugins_install(Install::Offered(name.to_owned()), source, Scope::Global, cx);
            }
            Err(why) => {
                self.plugins.report = Some(Report::Refused(why));
                cx.notify();
            }
        }
    }

    /// Put `source` in its folder off this thread, then read the plugins again
    /// and rebuild the agent from them. The button that asked says
    /// `Installing…` meanwhile.
    fn plugins_install(
        &mut self,
        what: Install,
        source: Source,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let config = self.backend.saver.config();
        let roots = Roots::lulu(&self.skills_at(cx).folders);
        let (registry, secret_env) = (self.registry_url(), config.secret_env_vars());
        // Its hooks are probed in the sandbox, as they run in a session.
        let sandbox = lulu_sdk::capabilities::io::sandbox::Settings::from_config(&config);
        let work = self.backend.bridge.run(async move {
            install::add(
                &source,
                &registry,
                &roots,
                scope,
                false,
                &secret_env,
                Some(&sandbox),
            )
            .await
        });
        self.plugins.installing = Some(what);
        self.plugins.report = None;
        // The page is held until the install ends, even when it is closed
        // meanwhile: a plugin that landed still reloads the agent.
        let page = cx.entity();
        cx.spawn(async move |_, cx| {
            let outcome = work.await;
            page.update(cx, |settings, cx| settings.plugins_installed(outcome, cx));
        })
        .detach();
        cx.notify();
    }

    /// An install ended: show its report, and when a plugin landed, read the
    /// folders again and rebuild the agent.
    fn plugins_installed(
        &mut self,
        outcome: Result<Result<AddReport, String>, crate::bridge::Failed>,
        cx: &mut Context<Self>,
    ) {
        let typed = self.plugins.installing.take() == Some(Install::Typed);
        match outcome {
            Ok(Ok(report)) => {
                if typed {
                    self.plugins_clear(ADD_KEY);
                }
                self.plugins.report = Some(Report::Added {
                    lines: report.lines(),
                    failed: report.failed(),
                });
                self.plugins_run(Command::Reload, cx);
            }
            Ok(Err(why)) => self.plugins.report = Some(Report::Refused(why)),
            Err(failed) => self.plugins.report = Some(Report::Refused(failed.to_string())),
        }
        self.plugins.forget();
        cx.notify();
    }

    /// Make the plugin the New panel names, where the choice says, and open
    /// its row (its folder, and Reveal to show it in the file manager). The
    /// file manager is not started unasked.
    pub(super) fn plugins_create(&mut self, cx: &mut Context<Self>) {
        let name = self.plugins_typed(NEW_KEY, cx);
        let scope = self.plugins_scope(cx);
        let roots = Roots::lulu(&self.skills_at(cx).folders);
        match install::new_plugin(&name, &roots, scope) {
            Ok(dir) => {
                self.plugins_clear(NEW_KEY);
                self.plugins.panel = Panel::Closed;
                self.plugins.forget();
                let found = self.plugins_found(cx);
                if let Some(row) = found.entries.iter().position(|entry| entry.dir == dir) {
                    self.aim = Some(kit::Aim::new((PLUGIN_ID, row).into()));
                }
                self.plugins.open.insert(dir.clone());
                self.say(
                    Tone::Muted,
                    format!(
                        "Made plugin {name} in {}/{name}.",
                        ops::folder_label(&dir, scope)
                    ),
                    cx,
                );
            }
            Err(why) => self.say(Tone::Err, why, cx),
        }
    }

    /// Open the folder global plugins live in.
    fn plugins_open_folder(&mut self, cx: &mut Context<Self>) {
        let roots = Roots::lulu(&self.skills_at(cx).folders);
        match install::plugins_folder(&roots, Scope::Global) {
            Ok(dir) => self.reveal(&dir, "the plugins folder", cx),
            Err(why) => self.say(Tone::Err, why, cx),
        }
    }

    /// Show `dir` in the platform's file manager; say so when nothing opens.
    fn reveal(&mut self, dir: &std::path::Path, what: &str, cx: &mut Context<Self>) {
        if !run(what, &[Platform::current().show_folder(dir)]) {
            self.say(Tone::Err, format!("Could not show {}.", dir.display()), cx);
        }
    }

    /// Open every plugin's row in place, for a test that measures their lines
    /// (a click needs the row in view, and the rows below it are not).
    pub fn open_all_plugins(&mut self, cx: &mut Context<Self>) {
        let found = self.plugins_found(cx);
        self.plugins
            .open
            .extend(found.entries.iter().map(|entry| entry.dir.clone()));
        cx.notify();
    }

    fn plugins_toggle(&mut self, dir: &PathBuf, cx: &mut Context<Self>) {
        if !self.plugins.open.remove(dir) {
            self.plugins.open.insert(dir.clone());
        }
        cx.notify();
    }

    // -- drawing --------------------------------------------------------

    pub(super) fn plugins_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = self.plugins_found(cx);
        let header = self.plugins_header(t, cx);
        let mut body = Vec::new();
        match self.plugins.panel {
            Panel::Add => body.push(self.add_panel(t, window, cx)),
            Panel::New => body.push(self.new_panel(t, window, cx)),
            Panel::Closed => {
                if let Some(report) = self.plugins.report.clone() {
                    body.push(report_lines(&report, t));
                }
            }
        }

        if found.entries.is_empty() {
            body.push(kit::note("plugins-none", sheet::EMPTY, Tone::Hint, t));
        }
        for (heading, scope) in [(PROJECT, Scope::Project), (GLOBAL, Scope::Global)] {
            let mut listed: Vec<AnyElement> = Vec::new();
            for (at, entry) in found
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.scope == scope)
            {
                listed.push(self.plugin_entry(at, entry, t, window, cx));
            }
            if listed.is_empty() {
                continue;
            }
            body.push(section_title(heading, None, t));
            body.push(v_flex().gap(px(2.)).children(listed).into_any_element());
        }

        body.push(section_title(
            REGISTRY,
            Some(registry::label(&self.registry_url())),
            t,
        ));
        body.extend(self.registry_rows(&found, t, cx));
        body.push(kit::note("plugins-trust-note", sheet::NOTE, Tone::Hint, t));
        body.push(kit::note(
            "plugins-note",
            "Changes apply from the next turn.",
            Tone::Hint,
            t,
        ));
        kit::page_with(&self.scroll, "plugins", header, body)
    }

    /// The title, **Refresh**, and the **Add plugin** split button with its
    /// menu.
    fn plugins_header(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let refresh = labelled_button(
            "plugins-refresh",
            Some(Chrome::Refresh.painted(t.muted)),
            "Refresh",
            t,
            cx.listener(|settings, _, _, cx| settings.plugins_command(Command::Reload, cx)),
        );
        let hover = t.on_accent_hover();
        let face = h_flex()
            .id("plugins-add")
            .test_support()
            .items_center()
            .gap(px(6.))
            .h_full()
            .pl(px(12.))
            .pr(px(10.))
            .cursor_pointer()
            .hover(move |face| face.bg(hover))
            .aria_label("Add plugin")
            .child(Chrome::NewSession.painted(t.bg))
            .child("Add plugin")
            .on_click(cx.listener(|settings, _, _, cx| {
                settings.plugins.menu = false;
                settings.plugins.panel = if settings.plugins.panel == Panel::Add {
                    Panel::Closed
                } else {
                    Panel::Add
                };
                cx.notify();
            }));
        let sensed = Rc::clone(&self.plugins.chevron);
        let chevron = h_flex()
            .id("plugins-add-menu")
            .test_support()
            .relative()
            .items_center()
            .h_full()
            .px(px(8.))
            .cursor_pointer()
            .hover(move |face| face.bg(hover))
            .aria_label("More ways to add a plugin")
            .child(Glyph::Unfolded.icon(t).text_color(t.bg))
            .child(
                gpui_kit::canvas(move |at, _, _| sensed.set(Some(at)), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_click(cx.listener(|settings, _, _, cx| {
                settings.plugins.menu = !settings.plugins.menu;
                cx.notify();
            }));
        let split = h_flex()
            .flex_none()
            .h(px(space::CONTROL))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(t.accent)
            .text_color(t.bg)
            .strong()
            .child(face)
            .child(div().w(px(1.)).h_full().bg(t.on_accent_rule()))
            .child(chevron);
        // The menu hangs from the split button's bottom right corner, so it
        // opens leftwards, inside the page's margin.
        let menu = self.plugins.menu.then(|| {
            div()
                .absolute()
                .top_full()
                .right_0()
                .child(self.add_menu(t, cx))
        });
        // Clear of the sheet's close button in the corner.
        h_flex()
            .items_center()
            .justify_between()
            .gap(px(space::M))
            .pr(px(space::XL))
            .child(kit::title("Plugins"))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(space::S))
                    .child(refresh)
                    .child(div().relative().child(split).children(menu)),
            )
            .into_any_element()
    }

    /// The chevron's menu, under the split button, right edges aligned.
    fn add_menu(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let raised = t.raised;
        let item = |id: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .test_support()
                .items_center()
                .h(px(space::ROW))
                .px(px(10.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |item| item.bg(raised))
                .aria_label(label)
                .text_color(t.text)
                .child(label)
        };
        let menu = v_flex()
            .id("plugins-menu")
            .test_support()
            .min_w(px(190.))
            .p(px(space::XS))
            .rounded(px(8.))
            .border_1()
            .border_color(t.line)
            .bg(t.surface)
            .shadow(vec![BoxShadow {
                color: t.shadow,
                offset: point(px(0.), px(10.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .slot(Slot::Ui)
            .child(item("plugins-new", "New plugin…").on_click(cx.listener(
                |settings, _, _, cx| {
                    settings.plugins.menu = false;
                    settings.plugins.panel = Panel::New;
                    cx.notify();
                },
            )))
            .child(
                item("plugins-open-folder", "Open plugins folder").on_click(cx.listener(
                    |settings, _, _, cx| {
                        settings.plugins.menu = false;
                        settings.plugins_open_folder(cx);
                        cx.notify();
                    },
                )),
            )
            // A press outside closes it; one on the chevron is left to the
            // chevron, whose click closes it (else it would open it again).
            .on_mouse_down_out(
                cx.listener(|settings, event: &gpui_kit::MouseDownEvent, _, cx| {
                    let on_chevron = settings
                        .plugins
                        .chevron
                        .get()
                        .is_some_and(|bounds| bounds.contains(&event.position));
                    if !on_chevron {
                        settings.plugins.menu = false;
                        cx.notify();
                    }
                }),
            );
        // Its top right corner 4 px under the split button's bottom right one.
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .position_mode(gpui_kit::AnchoredPositionMode::Local)
                .position(point(px(0.), px(4.)))
                .child(menu),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// Where the plugin goes: Global, and Project when there is a workspace.
    fn where_choices(&self, t: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let workspace = !self.skills_at(cx).folders.is_empty();
        let project = self.plugins.project && workspace;
        let mut choices = vec![kit::choice(
            (WHERE_ID, 0usize),
            "Global",
            "Every workspace; always trusted",
            !project,
            t,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.project = false;
                cx.notify();
            }),
        )];
        if workspace {
            choices.push(kit::choice(
                (WHERE_ID, 1usize),
                "Project",
                "This workspace only; asks before it loads",
                project,
                t,
                cx.listener(|settings, _, _, cx| {
                    settings.plugins.project = true;
                    cx.notify();
                }),
            ));
        }
        choices
    }

    /// The panel that installs: a text box, where it goes, **Install**, and
    /// the install's report under it.
    fn add_panel(&mut self, t: &Tokens, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let input = self.field(
            ADD_KEY,
            "",
            "A name from the registry, a folder, or a git address",
            false,
            window,
            cx,
        );
        let installing = self.plugins.installing == Some(Install::Typed);
        let install = kit::button(
            "plugins-install",
            if installing {
                "Installing…"
            } else {
                "Install"
            },
            if installing {
                Kind::Plain
            } else {
                Kind::Primary
            },
            t,
            cx.listener(|settings, _, _, cx| settings.plugins_install_typed(cx)),
        );
        let cancel = kit::button(
            "plugins-add-cancel",
            "Close",
            Kind::Plain,
            t,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.panel = Panel::Closed;
                cx.notify();
            }),
        );
        let report = self
            .plugins
            .report
            .as_ref()
            .map(|report| report_lines(report, t));
        panel(
            "plugins-add-panel",
            "Add plugin",
            kit::field(
                "plugin-add-field",
                "Plugin",
                kit::input_box(&input, "plugin-add-field"),
                None,
                t,
            ),
            self.where_choices(t, cx),
            h_flex().gap(px(space::S)).child(install).child(cancel),
            report,
            t,
        )
    }

    /// The panel that makes a plugin to write: a name and where it goes.
    fn new_panel(&mut self, t: &Tokens, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let input = self.field(NEW_KEY, "", "my-plugin", false, window, cx);
        let create = kit::button(
            "plugins-create",
            "Create plugin",
            Kind::Primary,
            t,
            cx.listener(|settings, _, _, cx| settings.plugins_create(cx)),
        );
        let cancel = kit::button(
            "plugins-new-cancel",
            "Close",
            Kind::Plain,
            t,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.panel = Panel::Closed;
                cx.notify();
            }),
        );
        panel(
            "plugins-new-panel",
            "New plugin",
            kit::field(
                "plugin-new-field",
                "Name",
                kit::input_box(&input, "plugin-new-field"),
                Some((
                    "Lower-case letters, digits, `-` and `.`. It opens in the list when it is made."
                        .to_string(),
                    Tone::Hint,
                )),
                t,
            ),
            self.where_choices(t, cx),
            h_flex().gap(px(space::S)).child(create).child(cancel),
            None,
            t,
        )
    }

    /// The registry's rows: what it is doing, why it failed, or the plugins it
    /// offers that are not installed.
    fn registry_rows(&self, found: &Found, t: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let words = |id: &'static str, text: String, tone| vec![kit::note(id, text, tone, t)];
        match &self.plugins.registry {
            Registry::Off => words(
                "plugins-registry-off",
                "The registry is not read here.".to_string(),
                Tone::Hint,
            ),
            Registry::Loading => words(
                "plugins-registry-loading",
                sheet::REGISTRY_LOADING.to_string(),
                Tone::Muted,
            ),
            Registry::Failed(why) => words(
                "plugins-registry-failed",
                sheet::registry_failed(why),
                Tone::Hint,
            ),
            Registry::Ready(index) => {
                let offered = sheet::available(&found.entries, index);
                if offered.is_empty() {
                    return words(
                        "plugins-registry-none",
                        sheet::REGISTRY_NOTHING_NEW.to_string(),
                        Tone::Hint,
                    );
                }
                let rows = offered
                    .iter()
                    .enumerate()
                    .map(|(at, row)| self.offer_row(at, row, t, cx))
                    .collect::<Vec<_>>();
                vec![v_flex().gap(px(2.)).children(rows).into_any_element()]
            }
        }
    }

    /// A plugin the registry offers: its tile, name and version, description
    /// and **Install**.
    fn offer_row(
        &self,
        at: usize,
        row: &AvailableRow,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let running = self.plugins.installing == Some(Install::Offered(row.name.clone()));
        let name = row.name.clone();
        let button = kit::button(
            (INSTALL_ID, at),
            if running { "Installing…" } else { "Install" },
            Kind::Plain,
            t,
            cx.listener(move |settings, _, _, cx| settings.plugins_install_offered(&name, cx)),
        );
        let pill = row
            .version
            .as_deref()
            .map(|version| pill_element(("plugin-version", at), version, PillTone::Quiet, t));
        let raised = t.raised;
        h_flex()
            .id((OFFER_ID, at))
            .test_support()
            .items_center()
            .gap(px(14.))
            .px(px(space::M))
            .py(px(10.))
            .rounded(px(10.))
            .hover(move |row| row.bg(raised))
            .aria_label(row.name.clone())
            .child(tile(&row.name, t))
            .child(titles(&row.name, pill, &row.description, t))
            .child(div().flex_none().child(button))
            .into_any_element()
    }

    /// A plugin's row: tile, name with its state, description and switch; a
    /// click opens its lines and what can be done with it under it.
    fn plugin_entry(
        &mut self,
        at: usize,
        entry: &Entry,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = if entry.can_switch {
            let command = entry.clone();
            let switch = kit::switch(
                ("plugin-switch", at),
                entry.on,
                &entry.name,
                t,
                SettingsSheet::on_switch(cx, move |settings, on, cx| {
                    settings.plugins_command(command.switch_command(on), cx);
                }),
            );
            // A press on the switch is the switch's, not the row's.
            div()
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(switch)
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let opened = self.plugins.open.contains(&entry.dir);
        let dir = entry.dir.clone();
        let id: gpui_kit::ElementId = (PLUGIN_ID, at).into();
        let raised = t.raised;
        let pill = entry
            .pill()
            .map(|pill| pill_element(("plugin-pill", at), pill.text, pill.tone, t));
        let words = if entry.can_switch {
            entry.description.clone()
        } else {
            entry.state_words()
        };
        // A key one of its servers needs and lacks is said on the row, in the
        // words /status prints.
        let keys = self.keys_of(&entry.secrets);
        let words = match agent::server_keys::missing_notice(&keys) {
            Some(notice) if words.is_empty() => notice,
            Some(notice) => format!("{words} · {notice}"),
            None => words,
        };
        let header = kit::reach(h_flex().id(id.clone()), &id, Part::Row, &entry.name, t)
            .test_support()
            .items_center()
            .gap(px(14.))
            .px(px(space::M))
            .py(px(10.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(move |row| row.bg(raised))
            .aria_label(entry.name.clone())
            .aria_value(if opened { "open" } else { "closed" })
            .child(tile(&entry.name, t))
            .child(titles(&entry.name, pill, &words, t))
            .child(control)
            .on_click(cx.listener(move |settings, _: &ClickEvent, _, cx| {
                settings.plugins_toggle(&dir, cx);
            }));
        let asked = self
            .plugins
            .removing
            .as_ref()
            .is_some_and(|removal| removal.dir == entry.dir);
        let detail = (opened || asked).then(|| self.plugin_detail(at, entry, &keys, t, window, cx));
        v_flex().child(header).children(detail).into_any_element()
    }

    /// What a plugin's open row shows: its state and folder, its lines, what
    /// can be done with it, and the removal's question while one is asked.
    fn plugin_detail(
        &mut self,
        at: usize,
        entry: &Entry,
        keys: &[agent::server_keys::KeyRow],
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut actions = h_flex()
            .gap(px(8.))
            .flex_wrap()
            .items_center()
            .child(kit::note(
                ("plugin-detail", at),
                entry.detail.clone(),
                Tone::Hint,
                t,
            ));
        if let Some(command) = entry.trust_toggle() {
            actions = actions.child(kit::button(
                ("plugin-trust", at),
                entry.trust_label(),
                Kind::Plain,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_command(command.clone(), cx);
                }),
            ));
        }
        let folder = entry.dir.clone();
        actions = actions.child(kit::button(
            ("plugin-reveal", at),
            "Reveal",
            Kind::Plain,
            t,
            cx.listener(move |settings, _, _, cx| {
                settings.reveal(&folder, "the plugin's folder", cx);
            }),
        ));
        if let Some(command) = entry.remove_command() {
            actions = actions.child(kit::button(
                ("plugin-remove", at),
                "Remove…",
                Kind::Danger,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_command(command.clone(), cx);
                }),
            ));
        }

        // The hooks, the refused entries and the parts, one line each.
        let mut lines = v_flex().gap(px(2.));
        for (k, hook) in entry.hooks.iter().enumerate() {
            lines = lines.child(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + k),
                hook.words(),
                if hook.check.failed() {
                    Tone::Err
                } else {
                    Tone::Muted
                },
                t,
            ));
        }
        for (k, refused) in entry.refused.iter().enumerate() {
            lines = lines.child(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + 50 + k),
                refused.words(),
                Tone::Err,
                t,
            ));
        }
        for (k, line) in entry.server_lines.iter().enumerate() {
            lines = lines.child(kit::note(
                ("plugin-server", at * 100 + k),
                format!("runs {line}"),
                Tone::Muted,
                t,
            ));
        }
        let parts = entry.parts_words();
        if !parts.is_empty() {
            lines = lines.child(kit::note(("plugin-parts", at), parts, Tone::Muted, t));
        }
        for (k, note) in entry.notes.iter().enumerate() {
            lines = lines.child(kit::note(
                ("plugin-finding", at * 100 + k),
                note.clone(),
                Tone::Muted,
                t,
            ));
        }

        // The keys its servers are owed, a masked box each.
        let key_fields = self.key_fields(keys, t, window, cx);

        let asking = self
            .plugins
            .removing
            .as_ref()
            .filter(|removal| removal.dir == entry.dir)
            .map(|removal| {
                let keep = removal.dir.clone();
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(kit::note(
                        ("plugin-asking", at),
                        removal.question.clone(),
                        Tone::Err,
                        t,
                    ))
                    .child(kit::button(
                        ("plugin-remove-yes", at),
                        "Remove",
                        Kind::Danger,
                        t,
                        cx.listener(|settings, _, _, cx| settings.confirm_plugin_removal(cx)),
                    ))
                    .child(kit::button(
                        ("plugin-remove-keep", at),
                        "Keep",
                        Kind::Plain,
                        t,
                        cx.listener(move |settings, _, _, cx| {
                            if settings
                                .plugins
                                .removing
                                .as_ref()
                                .is_some_and(|removal| removal.dir == keep)
                            {
                                settings.plugins.removing = None;
                                cx.notify();
                            }
                        }),
                    ))
            });
        v_flex()
            .gap(px(6.))
            .pl(px(DETAIL_INDENT))
            .pr(px(space::M))
            .pb(px(space::S))
            .child(actions)
            .children((!key_fields.is_empty()).then(|| v_flex().gap(px(10.)).children(key_fields)))
            .child(lines)
            .children(asking)
            .into_any_element()
    }
}

// -- pieces -------------------------------------------------------------

/// A section's title row: its heading, and a quiet note at the right.
fn section_title(heading: &str, aside: Option<String>, t: &Tokens) -> AnyElement {
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(space::M))
        .child(div().flex_none().child(kit::heading(heading, t)))
        .children(aside.map(|aside| {
            div()
                .min_w_0()
                .slot(Slot::Meta)
                .text_color(t.hint)
                .truncate()
                .child(aside)
        }))
        .into_any_element()
}

/// Which of `of` colours `name` takes: FNV-1a, which does not change between
/// runs or builds the way a `HashMap`'s hasher does, its high half folded
/// into the low one: FNV-1a's low bits depend on the low bits of each byte
/// only, so `% 8` alone gives most names of one shape one colour.
fn tint_index(name: &str, of: usize) -> usize {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash ^ (hash >> 16)) as usize % of
}

/// A plugin's tile: its first letter on a square tinted by its name.
fn tile(name: &str, t: &Tokens) -> AnyElement {
    let tint = t.tint(tint_index(name, Tokens::TINTS));
    let letter: String = name
        .chars()
        .next()
        .map(|first| first.to_uppercase().collect())
        .unwrap_or_default();
    div()
        .flex_none()
        .size(px(TILE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(12.))
        .bg(t.wash(tint))
        .text_color(tint)
        .slot(Slot::Title)
        .strong()
        .child(letter)
        .into_any_element()
}

/// A small badge: a state beside a name, or a version.
fn pill_element(id: (&'static str, usize), text: &str, tone: PillTone, t: &Tokens) -> AnyElement {
    let (word, fill) = match tone {
        PillTone::Quiet => (t.muted, t.raised),
        PillTone::Attention => (t.warn, t.wash(t.warn)),
        PillTone::Failed => (t.err, t.wash(t.err)),
    };
    div()
        .id(id)
        .test_support()
        .flex_none()
        .slot(Slot::Meta)
        .px(px(8.))
        .rounded(px(10.))
        .bg(fill)
        .text_color(word)
        .child(text.to_string())
        .into_any_element()
}

/// The name (with its badge) over a one-line description that ends in an
/// ellipsis when it is long.
fn titles(name: &str, pill: Option<AnyElement>, description: &str, t: &Tokens) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(
            h_flex()
                .items_center()
                .gap(px(space::S))
                .child(
                    div()
                        .text_color(t.text)
                        .strong()
                        .truncate()
                        .child(name.to_string()),
                )
                .children(pill),
        )
        .when(!description.is_empty(), |titles| {
            titles.child(
                div()
                    .slot(Slot::Meta)
                    .text_color(t.muted)
                    .truncate()
                    .child(description.to_string()),
            )
        })
        .into_any_element()
}

/// A 30 px button with an icon before its label.
fn labelled_button(
    id: &'static str,
    icon: Option<gpui_kit::component::Icon>,
    label: &str,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let raised = t.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(space::CONTROL))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .text_color(t.text)
        .strong()
        .cursor_pointer()
        .hover(move |button| button.bg(raised))
        .aria_label(label.to_string())
        .children(icon)
        .child(label.to_string())
        .on_click(on_click)
        .into_any_element()
}

/// The lines of an install's report: what the capability says, in `err` when
/// the plugin's check failed or nothing was installed.
fn report_lines(report: &Report, t: &Tokens) -> AnyElement {
    // A report quotes the plugin and git: what a reader would obey goes.
    let shown = |line: &str| agent::capabilities_core::sanitize_text(line).into_owned();
    let (lines, tone) = match report {
        Report::Added { lines, failed } => (
            lines.iter().map(|line| shown(line)).collect(),
            if *failed { Tone::Err } else { Tone::Muted },
        ),
        Report::Refused(why) => (vec![shown(why)], Tone::Err),
    };
    v_flex()
        .id("plugins-report")
        .test_support()
        .gap(px(2.))
        .children(
            lines
                .into_iter()
                .enumerate()
                .map(|(at, line)| kit::note((REPORT_ID, at), line, tone, t)),
        )
        .into_any_element()
}

/// An inline panel under the header: a title, a field, the choice of where,
/// its buttons and, when there is one, a report.
#[allow(
    clippy::too_many_arguments,
    reason = "a panel is its parts; two callers"
)]
fn panel(
    id: &'static str,
    title: &str,
    field: AnyElement,
    choices: Vec<AnyElement>,
    buttons: gpui_kit::Div,
    report: Option<AnyElement>,
    t: &Tokens,
) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .gap(px(space::M))
        .p(px(space::L))
        .rounded(px(10.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .child(div().strong().child(title.to_string()))
        .child(field)
        .child(v_flex().gap(px(2.)).children(choices))
        .child(buttons)
        .children(report)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_keeps_its_colour_between_runs() {
        // FNV-1a over the name: these indexes are what every build gives.
        assert_eq!(tint_index("", 8), 1);
        assert_eq!(tint_index("lulu-chrome", 8), tint_index("lulu-chrome", 8));
        for name in ["a", "lulu-chrome", "redact-paths", "turn-log", "x.y-z"] {
            assert!(tint_index(name, 8) < 8, "{name}");
        }
        let spread: HashSet<usize> = (0..40)
            .map(|n| tint_index(&format!("plugin-{n}"), 8))
            .collect();
        assert!(spread.len() >= 5, "{spread:?}");
        // Names whose bytes differ only above their low three bits (`a`, `i`,
        // `q` and `y` all end in `001`) do not all take one colour, as
        // FNV-1a's low bits alone would give them.
        let shapes: HashSet<usize> = ["ab", "ib", "qb", "yb"]
            .into_iter()
            .map(|name| tint_index(name, 8))
            .collect();
        assert!(shapes.len() >= 3, "{shapes:?}");
    }
}
