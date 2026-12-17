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
//! Under **Project** and **Global**, one row per plugin: a tile with two
//! letters of its name, its name with the one state the switch cannot say
//! beside it (the plugins capability's [`Pill`]: a missing key, a failed
//! check, a plugin that asks), its description on one line and its switch; a
//! plugin that is off has its name in `muted`. A click on the row opens it in
//! place, as one card: a grid of labelled lines, only those the plugin has.
//! **Trust** (how a project plugin loads, with **Trust** or **Untrust**),
//! **Key** (a masked box for each key its servers are owed), **Hooks** (every
//! hook with its matcher, `async` mark, timeout and the result of its last
//! check, and every entry the loader refused, in `err`), **Runs** (each
//! server it bundles: its name, how lulu guards it, and its command line in
//! the code face), **Contains** (its skills and servers by count, and what
//! the loader found about them) and **Folder** (its folder). An opened plugin
//! in a plugin folder lulu may remove has **Uninstall** beside its switch,
//! which removes it at once; a typed `/plugins remove` asks on the row first.
//! Under **From the registry**, the plugins the registry lists that are not
//! installed, each with **Install**.
//!
//! Every row and every change are the plugins capability's
//! (`capability_plugins::sheet`, `ops::run`, `install::add`), the terminal's
//! and the editor's too; a change is written to the user's config and the
//! agent rebuilt from it, as every page's is. Nothing blocks the window: the
//! registry's index (a `git clone`) and an install are awaited off the UI
//! thread through the bridge.
//!
//! The plugins are read once ([`FoundPlugins`]) and kept until the page changes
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
    Global, Hsla as Paint, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window,
};
use lulu_sdk::capabilities::plugins::install::{self, AddReport, InstallError};
use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, PluginFormNext, Removal};
use lulu_sdk::capabilities::plugins::registry::{self, Index};
use lulu_sdk::capabilities::plugins::sheet::{
    self, AvailableRow, Entry, PillTone, GLOBAL_GROUP, PROJECT_GROUP, REGISTRY_GROUP,
};
use lulu_sdk::capabilities::plugins::{
    PluginsConfigExt as _, Roots, Scope, Source, DEFAULT_REGISTRY,
};

use super::keys::KeyBoxes;
use super::kit::{self, ButtonPurpose, PagePart, Tone};
use super::skills::SkillsAt;
use super::{SettingsSheet, TextBox};
use crate::icons::{Chrome, Glyph};
use crate::platform::{run, Platform};
use crate::theme::{space, TextRole, TextSize, Tokens, Type as _};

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
/// An opened plugin's Uninstall button, beside its switch.
pub const UNINSTALL_ID: &str = "plugin-uninstall";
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

/// The pill beside a server lulu guards, in a plugin's opened row.
const PLUGIN_GUARD_ID: &str = "plugin-guard";

/// The tile's side.
const TILE: f32 = 32.;
/// What the detail under a row is indented by: the row's own padding, the
/// tile and the gap after it, so its labels start under the plugin's name.
const DETAIL_INDENT: f32 = space::MEDIUM + TILE + space::MEDIUM;
/// The width of the detail's label column.
const LABEL: f32 = 72.;
/// The space between two rows of a list, opened or closed: one gap, so two
/// opened cards stand as far apart as two closed rows.
pub const ROW_GAP: f32 = space::SMALL;

/// Where the registry's index comes from. The app sets [`Self::Network`] when
/// it starts; a test sets [`Self::fixed`], so nothing it draws touches the
/// network. With neither set, the page has no registry section's rows.
#[derive(Clone)]
pub enum RegistryFeed {
    /// Clone the registry the config names (the default one when it names none).
    Network,
    /// This answer, at once: an index, or a failure a test chose.
    Fixed(Arc<Result<Index, Box<dyn std::error::Error + Send + Sync>>>),
}

impl RegistryFeed {
    /// A feed that always answers `answer`.
    #[must_use]
    pub fn fixed(answer: Result<Index, Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Fixed(Arc::new(answer))
    }
}

impl Global for RegistryFeed {}

/// What the page knows of the registry's index.
#[derive(Debug, Default)]
enum RegistryIndex {
    /// Not asked for: there is no feed, or the page was not shown yet.
    #[default]
    Off,
    Loading,
    Ready(Rc<Index>),
    Failed(String),
}

impl RegistryIndex {
    fn of<E: std::fmt::Display>(answer: Result<Index, E>) -> Self {
        match answer {
            Ok(index) => Self::Ready(Rc::new(index)),
            Err(why) => Self::Failed(why.to_string()),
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
pub struct FoundPlugins {
    pub at: SkillsAt,
    pub entries: Vec<Entry>,
}

impl FoundPlugins {
    /// Read the plugins `at` finds under `cfg`.
    #[must_use]
    pub fn read(cfg: &agent::Config, at: SkillsAt) -> Self {
        let entries = sheet::entries(cfg, &at.folders);
        Self { at, entries }
    }
}

/// The page's own state.
#[derive(Debug, Default)]
pub struct PluginsPageState {
    /// The removal being asked on its plugin's row: the plugin by its folder.
    removing: Option<Removal>,
    /// What the page lists, as last read.
    found: Rc<FoundPlugins>,
    /// What the page lists was read since anything changed it; until then
    /// the next draw reads it again.
    fresh: bool,
    /// The registry's index, as last asked for.
    registry: RegistryIndex,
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

impl PluginsPageState {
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
    pub(super) fn found(&self) -> &FoundPlugins {
        &self.found
    }
}

impl SettingsSheet {
    /// What the page lists: read again when it went stale or the session in
    /// front reads plugins elsewhere, else as last read.
    pub(super) fn plugins_found(&mut self, cx: &gpui_kit::App) -> Rc<FoundPlugins> {
        let at = self.skills_at(cx);
        if !self.plugins.fresh || self.plugins.found.at != at {
            self.plugins.found = Rc::new(FoundPlugins::read(&self.backend.saver.config(), at));
            self.plugins.fresh = true;
        }
        Rc::clone(&self.plugins.found)
    }

    /// The page was shown: ask the registry for its index, once for the
    /// page's life.
    pub(super) fn plugins_enter(&mut self, cx: &mut Context<Self>) {
        self.plugins.forget();
        self.plugins.menu = false;
        if matches!(self.plugins.registry, RegistryIndex::Off) {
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
            && matches!(self.plugins.registry, RegistryIndex::Loading)
        {
            return;
        }
        self.plugins.epoch += 1;
        let epoch = self.plugins.epoch;
        match feed {
            RegistryFeed::Fixed(answer) => {
                self.plugins.registry = RegistryIndex::of((*answer).as_ref().map(Index::clone));
            }
            RegistryFeed::Network => {
                self.plugins.registry = RegistryIndex::Loading;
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
                            Ok(answer) => RegistryIndex::of(answer),
                            Err(failed) => RegistryIndex::Failed(failed.to_string()),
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

    /// Uninstall on a plugin's row: the click is the yes, so the removal is
    /// confirmed at once instead of asked on the row (a typed `/plugins
    /// remove` still asks).
    fn plugins_uninstall(&mut self, command: Command, cx: &mut Context<Self>) {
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
        match step {
            PluginFormNext::Ask(removal) => {
                self.plugins.removing = Some(removal);
                self.confirm_plugin_removal(cx);
            }
            other => self.plugins_follow(other, cx),
        }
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
    fn plugins_follow(&mut self, step: PluginFormNext, cx: &mut Context<Self>) {
        match step {
            PluginFormNext::Open(_) => {}
            PluginFormNext::Save(saved) => {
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
            PluginFormNext::Ask(removal) => {
                let found = self.plugins_found(cx);
                if let Some(row) = found
                    .entries
                    .iter()
                    .position(|entry| entry.dir == removal.dir)
                {
                    self.aim = Some(kit::SearchAim::new((PLUGIN_ID, row).into()));
                }
                self.plugins.open.insert(removal.dir.clone());
                self.plugins.removing = Some(removal);
                cx.notify();
            }
            PluginFormNext::Refuse(words) => self.say(Tone::Err, words, cx),
        }
    }

    /// What the Add or New panel's text box holds.
    fn plugins_typed(&self, key: &str, cx: &gpui_kit::App) -> String {
        self.fields.typed(key, cx)
    }

    /// Empty the text box `key` at the next draw.
    fn plugins_clear(&mut self, key: &str) {
        self.fields.clear(key);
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
                self.plugins.report = Some(Report::Refused(why.to_string()));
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
        let RegistryIndex::Ready(index) = &self.plugins.registry else {
            return;
        };
        match index.source_of(name, None, &self.registry_url()) {
            Ok(source) => {
                self.plugins_install(Install::Offered(name.to_owned()), source, Scope::Global, cx);
            }
            Err(why) => {
                self.plugins.report = Some(Report::Refused(why.to_string()));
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
            install::add(install::AddRequest {
                source: &source,
                registry: &registry,
                roots: &roots,
                scope,
                force: false,
                secret_env: &secret_env,
                sandbox: Some(&sandbox),
            })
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
        outcome: Result<Result<AddReport, InstallError>, crate::bridge::Failed>,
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
            Ok(Err(why)) => self.plugins.report = Some(Report::Refused(why.to_string())),
            Err(failed) => self.plugins.report = Some(Report::Refused(failed.to_string())),
        }
        self.plugins.forget();
        cx.notify();
    }

    /// Make the plugin the New panel names, where the choice says, and open
    /// its row, which names its folder. The file manager is not started
    /// unasked.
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
                    self.aim = Some(kit::SearchAim::new((PLUGIN_ID, row).into()));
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
            Err(why) => self.say(Tone::Err, why.to_string(), cx),
        }
    }

    /// Open the folder global plugins live in.
    fn plugins_open_folder(&mut self, cx: &mut Context<Self>) {
        let roots = Roots::lulu(&self.skills_at(cx).folders);
        match install::plugins_folder(&roots, Scope::Global) {
            Ok(dir) => self.reveal(&dir, "the plugins folder", cx),
            Err(why) => self.say(Tone::Err, why.to_string(), cx),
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
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = self.plugins_found(cx);
        let header = self.plugins_header(tokens, cx);
        let mut body = Vec::new();
        match self.plugins.panel {
            Panel::Add => body.push(self.add_panel(tokens, window, cx)),
            Panel::New => body.push(self.new_panel(tokens, window, cx)),
            Panel::Closed => {
                if let Some(report) = self.plugins.report.clone() {
                    body.push(report_lines(&report, tokens));
                }
            }
        }

        if found.entries.is_empty() {
            body.push(kit::note("plugins-none", sheet::EMPTY, Tone::Hint, tokens));
        }
        for (heading, scope) in [(PROJECT, Scope::Project), (GLOBAL, Scope::Global)] {
            let mut listed: Vec<AnyElement> = Vec::new();
            for (at, entry) in found
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.scope == scope)
            {
                listed.push(self.plugin_entry(at, entry, tokens, window, cx));
            }
            if listed.is_empty() {
                continue;
            }
            body.push(section_title(heading, None, tokens));
            body.push(
                v_flex()
                    .gap(px(ROW_GAP))
                    .children(listed)
                    .into_any_element(),
            );
        }

        body.push(section_title(
            REGISTRY,
            Some(registry::label(&self.registry_url())),
            tokens,
        ));
        body.extend(self.registry_rows(&found, tokens, cx));
        body.push(kit::note(
            "plugins-trust-note",
            sheet::NOTE,
            Tone::Hint,
            tokens,
        ));
        body.push(kit::note(
            "plugins-note",
            "Changes apply from the next turn.",
            Tone::Hint,
            tokens,
        ));
        kit::page_with(&self.scroll, "plugins", header, body)
    }

    /// The title, **Refresh**, and the **Add plugin** split button with its
    /// menu.
    fn plugins_header(&mut self, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let refresh = labelled_button(
            "plugins-refresh",
            Some(Chrome::Refresh.painted(tokens.muted)),
            "Refresh",
            tokens,
            cx.listener(|settings, _, _, cx| settings.plugins_command(Command::Reload, cx)),
        );
        let hover = tokens.on_accent_hover();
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
            .child(Chrome::Add.painted(tokens.bg))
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
            .child(Glyph::Unfolded.icon(tokens).text_color(tokens.bg))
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
            .h(px(space::control(tokens.size)))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(tokens.accent)
            .text_color(tokens.bg)
            .strong()
            .child(face)
            .child(div().w(px(1.)).h_full().bg(tokens.on_accent_rule()))
            .child(chevron);
        // The menu hangs from the split button's bottom right corner, so it
        // opens leftwards, inside the page's margin.
        let menu = self.plugins.menu.then(|| {
            div()
                .absolute()
                .top_full()
                .right_0()
                .child(self.add_menu(tokens, cx))
        });
        // Clear of the sheet's close button in the corner.
        h_flex()
            .items_center()
            .justify_between()
            .gap(px(space::MEDIUM))
            .pr(px(space::XL))
            .child(kit::title("Plugins", tokens))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(refresh)
                    .child(div().relative().child(split).children(menu)),
            )
            .into_any_element()
    }

    /// The chevron's menu, under the split button, right edges aligned.
    fn add_menu(&mut self, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let raised = tokens.raised;
        let item = |id: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .test_support()
                .items_center()
                .h(px(space::row(tokens.size)))
                .px(px(10.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |item| item.bg(raised))
                .aria_label(label)
                .text_color(tokens.text)
                .child(label)
        };
        let menu = v_flex()
            .id("plugins-menu")
            .test_support()
            .min_w(px(190.))
            .p(px(space::XS))
            .rounded(px(8.))
            .border_1()
            .border_color(tokens.line)
            .bg(tokens.surface)
            .shadow(vec![BoxShadow {
                color: tokens.shadow,
                offset: point(px(0.), px(10.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .slot(TextRole::Ui, tokens)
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
    fn where_choices(&self, tokens: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let workspace = !self.skills_at(cx).folders.is_empty();
        let project = self.plugins.project && workspace;
        let mut choices = vec![kit::choice(
            (WHERE_ID, 0usize),
            "Global",
            "Every project; always trusted",
            !project,
            tokens,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.project = false;
                cx.notify();
            }),
        )];
        if workspace {
            choices.push(kit::choice(
                (WHERE_ID, 1usize),
                "Project",
                "This project only; asks before it loads",
                project,
                tokens,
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
    fn add_panel(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.field(
            TextBox {
                id: ADD_KEY,
                value: "",
                placeholder: "A name from the registry, a folder, or a git address",
                masked: false,
            },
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
                ButtonPurpose::Plain
            } else {
                ButtonPurpose::Primary
            },
            tokens,
            cx.listener(|settings, _, _, cx| settings.plugins_install_typed(cx)),
        );
        let cancel = kit::button(
            "plugins-add-cancel",
            "Close",
            ButtonPurpose::Plain,
            tokens,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.panel = Panel::Closed;
                cx.notify();
            }),
        );
        let report = self
            .plugins
            .report
            .as_ref()
            .map(|report| report_lines(report, tokens));
        panel(
            "plugins-add-panel",
            "Add plugin",
            kit::field(
                "plugin-add-field",
                "Plugin",
                kit::input_box(&input, "plugin-add-field", tokens),
                None,
                tokens,
            ),
            self.where_choices(tokens, cx),
            h_flex().gap(px(space::SMALL)).child(install).child(cancel),
            report,
            tokens,
        )
    }

    /// The panel that makes a plugin to write: a name and where it goes.
    fn new_panel(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.field(
            TextBox {
                id: NEW_KEY,
                value: "",
                placeholder: "my-plugin",
                masked: false,
            },
            window,
            cx,
        );
        let create = kit::button(
            "plugins-create",
            "Create plugin",
            ButtonPurpose::Primary,
            tokens,
            cx.listener(|settings, _, _, cx| settings.plugins_create(cx)),
        );
        let cancel = kit::button(
            "plugins-new-cancel",
            "Close",
            ButtonPurpose::Plain,
            tokens,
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
                kit::input_box(&input, "plugin-new-field", tokens),
                Some((
                    "Lower-case letters, digits, `-` and `.`. It opens in the list when it is made."
                        .to_string(),
                    Tone::Hint,
                )),
                tokens,
            ),
            self.where_choices(tokens, cx),
            h_flex().gap(px(space::SMALL)).child(create).child(cancel),
            None,
            tokens,
        )
    }

    /// The registry's rows: what it is doing, why it failed, or the plugins it
    /// offers that are not installed.
    fn registry_rows(
        &self,
        found: &FoundPlugins,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let words = |id: &'static str, text: String, tone| vec![kit::note(id, text, tone, tokens)];
        match &self.plugins.registry {
            RegistryIndex::Off => words(
                "plugins-registry-off",
                "The registry is not read here.".to_string(),
                Tone::Hint,
            ),
            RegistryIndex::Loading => words(
                "plugins-registry-loading",
                sheet::REGISTRY_LOADING.to_string(),
                Tone::Muted,
            ),
            RegistryIndex::Failed(why) => words(
                "plugins-registry-failed",
                sheet::registry_failed(why),
                Tone::Hint,
            ),
            RegistryIndex::Ready(index) => {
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
                    .map(|(at, row)| self.offer_row(at, row, tokens, cx))
                    .collect::<Vec<_>>();
                // Inset by the edge an opened plugin's card has, so the tiles
                // of both lists share a column.
                vec![v_flex()
                    .gap(px(ROW_GAP))
                    .px(px(1.))
                    .children(rows)
                    .into_any_element()]
            }
        }
    }

    /// A plugin the registry offers: its tile, name and version, description
    /// and **Install**.
    fn offer_row(
        &self,
        at: usize,
        row: &AvailableRow,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let running = self.plugins.installing == Some(Install::Offered(row.name.clone()));
        let name = row.name.clone();
        let button = kit::button(
            (INSTALL_ID, at),
            if running { "Installing…" } else { "Install" },
            ButtonPurpose::Plain,
            tokens,
            cx.listener(move |settings, _, _, cx| settings.plugins_install_offered(&name, cx)),
        );
        let pill = row
            .version
            .as_deref()
            .map(|version| pill_element(("plugin-version", at), version, PillTone::Quiet, tokens));
        let raised = tokens.raised;
        h_flex()
            .id((OFFER_ID, at))
            .test_support()
            .items_center()
            .gap(px(space::MEDIUM))
            .px(px(space::MEDIUM))
            .py(px(space::SMALL))
            .rounded(px(10.))
            .hover(move |row| row.bg(raised))
            .aria_label(row.name.clone())
            .child(tile(&row.name, tokens))
            .child(titles(
                &row.name,
                tokens.text,
                pill,
                &row.description,
                tokens,
            ))
            .child(div().flex_none().child(button))
            .into_any_element()
    }

    /// A plugin's row: tile, name with its state, description and switch; a
    /// click opens its lines and what can be done with it under it, the row
    /// and its lines one card.
    fn plugin_entry(
        &mut self,
        at: usize,
        entry: &Entry,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let opened = self.plugins.open.contains(&entry.dir);
        let switch = entry.actions.can_switch.then(|| {
            let command = entry.clone();
            kit::switch(
                ("plugin-switch", at),
                entry.on,
                &entry.name,
                tokens,
                SettingsSheet::on_switch(cx, move |settings, on, cx| {
                    settings.plugins_command(command.switch_command(on), cx);
                }),
            )
        });
        // An opened plugin lulu may remove has Uninstall beside its switch:
        // the click is the answer, so it removes at once.
        let uninstall = entry.remove_command().filter(|_| opened).map(|command| {
            labelled_button(
                (UNINSTALL_ID, at),
                Some(Chrome::Delete.painted(tokens.muted)),
                "Uninstall",
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_uninstall(command.clone(), cx);
                }),
            )
        });
        // A press on the switch or the button is theirs, not the row's.
        let control = h_flex()
            .flex_none()
            .items_center()
            .gap(px(space::MEDIUM))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(uninstall)
            .children(switch)
            .into_any_element();
        let dir = entry.dir.clone();
        let id: gpui_kit::ElementId = (PLUGIN_ID, at).into();
        let raised = tokens.raised;
        // A key one of its servers needs and lacks is the row's pill: beside
        // the name, where a long description cannot push it out of sight.
        let keys = self.keys_of(&entry.secrets);
        let needs_key = agent::server_keys::missing_notice(&keys).is_some();
        let pill = entry
            .pill(needs_key)
            .map(|pill| pill_element(("plugin-pill", at), pill.text, pill.tone, tokens));
        let words = if entry.actions.can_switch {
            entry.description.clone()
        } else {
            entry.state_words()
        };
        // The switch says on and off; the name of one that is off steps back.
        let name = if entry.actions.can_switch && !entry.on {
            tokens.muted
        } else {
            tokens.text
        };
        let header = kit::reach(
            h_flex().id(id.clone()),
            &id,
            PagePart::Row,
            &entry.name,
            tokens,
        )
        .test_support()
        .items_center()
        .gap(px(space::MEDIUM))
        .px(px(space::MEDIUM))
        .py(px(space::SMALL))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .aria_label(entry.name.clone())
        .aria_value(if opened { "open" } else { "closed" })
        .child(tile(&entry.name, tokens))
        .child(titles(&entry.name, name, pill, &words, tokens))
        .child(control)
        .on_click(cx.listener(move |settings, _: &ClickEvent, _, cx| {
            settings.plugins_toggle(&dir, cx);
        }));
        let asked = self
            .plugins
            .removing
            .as_ref()
            .is_some_and(|removal| removal.dir == entry.dir);
        let shown = opened || asked;
        let detail = shown.then(|| self.plugin_detail(at, entry, &keys, tokens, window, cx));
        // An opened plugin has an edge; a closed one keeps the edge's room, so
        // its tile and name stay where they were. Every row stands
        // [`ROW_GAP`] off the next, opened or closed.
        v_flex()
            .rounded(px(10.))
            .map(|card| {
                if shown {
                    card.border_1().border_color(tokens.line).bg(tokens.surface)
                } else {
                    card.p(px(1.))
                }
            })
            .child(header)
            .children(detail)
            .into_any_element()
    }

    /// What a plugin's open row shows: a grid of labelled lines (how it is
    /// trusted, the keys its servers are owed, its hooks, what it runs, what
    /// it contains, its folder), what can be done with it beside the line it
    /// is about, and the removal's question while one is asked.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn plugin_detail(
        &mut self,
        at: usize,
        entry: &Entry,
        keys: &[agent::server_keys::KeyRow],
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mono = crate::theme::mono(cx);
        let mut grid = v_flex()
            .id(("plugin-detail", at))
            .test_support()
            .gap(px(space::MEDIUM));

        // A plugin with no switch: why, in full. Its row says it on one line,
        // which a long reason does not fit.
        if !entry.actions.can_switch {
            let why = entry.state_words();
            grid = grid.child(line(
                "State",
                0.,
                div()
                    .id(("plugin-state", at))
                    .test_support()
                    .aria_label(why.clone())
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.text)
                    .child(why)
                    .into_any_element(),
                tokens,
            ));
        }

        // How a project plugin loads, and the button that changes it.
        if let Some(command) = entry.trust_toggle() {
            let button = kit::button(
                ("plugin-trust", at),
                entry.trust_label(),
                ButtonPurpose::Plain,
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_command(command.clone(), cx);
                }),
            );
            grid = grid.child(line(
                "Trust",
                control_lead(tokens.size),
                beside(
                    kit::note(
                        ("plugin-trusted", at),
                        entry.trust_words(),
                        Tone::Text,
                        tokens,
                    ),
                    vec![button],
                    tokens,
                ),
                tokens,
            ));
        }

        // The keys its servers are owed, a masked box each.
        for key in KeyBoxes::unlabelled(self, keys, window, cx).draw(self, keys, tokens, cx) {
            grid = grid.child(line("Key", control_lead(tokens.size), key, tokens));
        }

        // The hooks and the refused entries, one line each.
        let mut hooks = Vec::new();
        for (line_at, hook) in entry.hooks.iter().enumerate() {
            hooks.push(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + line_at),
                hook.words(),
                if hook.check.failed() {
                    Tone::Err
                } else {
                    Tone::Muted
                },
                tokens,
            ));
        }
        for (line_at, refused) in entry.refused.iter().enumerate() {
            hooks.push(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + 50 + line_at),
                refused.words(),
                Tone::Err,
                tokens,
            ));
        }
        if !hooks.is_empty() {
            grid = grid.child(line(
                "Hooks",
                0.,
                v_flex().gap(px(2.)).children(hooks).into_any_element(),
                tokens,
            ));
        }

        // Each server it bundles: its name and how lulu guards it, then the
        // command line that starts it, in the code face, read-only.
        for (line_at, server) in entry.server_rows.iter().enumerate() {
            let n = at * 100 + line_at;
            let guard = server.guarded.then(|| {
                pill_element(
                    (PLUGIN_GUARD_ID, n),
                    "egress proxy",
                    PillTone::Quiet,
                    tokens,
                )
            });
            let name = h_flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    div()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.text)
                        .child(server.name.clone()),
                )
                .children(guard);
            let command = div()
                .id(("plugin-server", n))
                .test_support()
                .aria_label(server.starts.clone())
                .px(px(space::SMALL))
                .py(px(6.))
                .rounded(px(6.))
                .bg(tokens.sunk)
                .code(TextRole::Meta, tokens, mono.clone())
                .text_color(tokens.muted)
                .child(server.starts.clone());
            let outside = server
                .outside_words()
                .map(|words| kit::note(("plugin-outside", n), words, Tone::Muted, tokens));
            grid = grid.child(line(
                "Runs",
                0.,
                v_flex()
                    .gap(px(6.))
                    .child(name)
                    .child(command)
                    .children(outside)
                    .into_any_element(),
                tokens,
            ));
        }

        // The variables its servers name a key in, said before anything reads
        // one (and where it asks to be trusted).
        if !entry.secrets.is_empty() {
            let asked: Vec<AnyElement> = entry
                .secrets
                .iter()
                .enumerate()
                .map(|(line_at, secrets)| {
                    kit::note(
                        ("plugin-asks-for", at * 100 + line_at),
                        secrets.asks_for(),
                        Tone::Muted,
                        tokens,
                    )
                })
                .collect();
            grid = grid.child(line(
                "Asks for",
                0.,
                v_flex().gap(px(2.)).children(asked).into_any_element(),
                tokens,
            ));
        }

        // Its skills and servers by count, then what the loader found about
        // them: the reason a count or a line is missing.
        let parts = entry.parts_words();
        if !parts.is_empty() || !entry.notes.is_empty() {
            let mut contains = v_flex().gap(px(2.));
            if !parts.is_empty() {
                contains =
                    contains.child(kit::note(("plugin-parts", at), parts, Tone::Text, tokens));
            }
            for (line_at, note) in entry.notes.iter().enumerate() {
                contains = contains.child(kit::note(
                    ("plugin-finding", at * 100 + line_at),
                    note.clone(),
                    Tone::Muted,
                    tokens,
                ));
            }
            grid = grid.child(line("Contains", 0., contains.into_any_element(), tokens));
        }

        // Its folder.
        grid = grid.child(line(
            "Folder",
            0.,
            div()
                .id(("plugin-folder", at))
                .test_support()
                .aria_label(entry.folder.clone())
                .code(TextRole::Meta, tokens, mono)
                .text_color(tokens.muted)
                .child(entry.folder.clone())
                .into_any_element(),
            tokens,
        ));

        let asking = self
            .plugins
            .removing
            .as_ref()
            .filter(|removal| removal.dir == entry.dir)
            .map(|removal| {
                let keep = removal.dir.clone();
                h_flex()
                    .gap(px(space::SMALL))
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .child(kit::note(
                        ("plugin-asking", at),
                        removal.question.clone(),
                        Tone::Err,
                        tokens,
                    ))
                    .child(kit::button(
                        ("plugin-remove-yes", at),
                        "Remove",
                        ButtonPurpose::Danger,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.confirm_plugin_removal(cx)),
                    ))
                    .child(kit::button(
                        ("plugin-remove-keep", at),
                        "Keep",
                        ButtonPurpose::Plain,
                        tokens,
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
            .gap(px(space::MEDIUM))
            .pl(px(DETAIL_INDENT))
            .pr(px(space::MEDIUM))
            .pt(px(space::SMALL))
            .pb(px(space::MEDIUM))
            .child(grid)
            .children(asking)
            .into_any_element()
    }
}

// -- pieces -------------------------------------------------------------

/// A section's title row: its heading, and a quiet note at the right.
fn section_title(heading: &str, aside: Option<String>, tokens: &Tokens) -> AnyElement {
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(space::MEDIUM))
        .child(div().flex_none().child(kit::heading(heading, tokens)))
        .children(aside.map(|aside| {
            div()
                .min_w_0()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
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

/// What a label is lowered by beside a value that starts with a control (a
/// box, a button), so the label's words sit level with the control's.
fn control_lead(size: TextSize) -> f32 {
    (space::control(size) - TextRole::Meta.line_at(size)) / 2.
}

/// One line of a plugin's opened row: its label in `hint` in a column of its
/// own, lowered by `lead`, then what it says, which takes the rest of the
/// width and wraps there.
fn line(label: &str, lead: f32, value: AnyElement, tokens: &Tokens) -> AnyElement {
    h_flex()
        .items_start()
        .gap(px(space::MEDIUM))
        .child(
            div()
                .w(px(LABEL))
                .flex_none()
                .pt(px(lead))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().child(value))
        .into_any_element()
}

/// Words with the buttons that act on them at the right of the same line; in
/// a narrow window the buttons go under the words. The words keep a
/// control's height either way, so the line's label sits level with them.
fn beside(words: AnyElement, buttons: Vec<AnyElement>, tokens: &Tokens) -> AnyElement {
    h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(space::SMALL))
        .child(
            h_flex()
                .min_w_0()
                .min_h(px(space::control(tokens.size)))
                .items_center()
                .child(words),
        )
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .gap(px(space::SMALL))
                .children(buttons),
        )
        .into_any_element()
}

/// The two letters on a plugin's tile: the first letter of each of the name's
/// first two parts (`lulu-brave` is `LB`, `redact.paths` is `RP`), so the
/// plugins of one family do not all wear its letter. A name of one part has
/// one letter, and a name with no letter or digit in it (a folder the loader
/// rejected may be named anything) wears its first character.
fn initials(name: &str) -> String {
    let letters: String = name
        .split(|ch: char| !ch.is_alphanumeric())
        .filter_map(|part| part.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        // One letter may be two in capitals (`ß`): the tile has room for two.
        .take(2)
        .collect();
    if letters.is_empty() {
        name.chars().take(1).collect()
    } else {
        letters
    }
}

/// A plugin's tile: its [`initials`] on a square tinted by its name.
fn tile(name: &str, tokens: &Tokens) -> AnyElement {
    let tint = tokens.tint(tint_index(name, Tokens::TINTS));
    div()
        .flex_none()
        .size(px(TILE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(tokens.wash(tint))
        .text_color(tint)
        .slot(TextRole::Meta, tokens)
        .strong()
        .child(initials(name))
        .into_any_element()
}

/// A small badge: a state beside a name, or a version.
fn pill_element(
    id: (&'static str, usize),
    text: &str,
    tone: PillTone,
    tokens: &Tokens,
) -> AnyElement {
    let (word, fill) = match tone {
        PillTone::Quiet => (tokens.muted, tokens.raised),
        PillTone::Attention => (tokens.warn, tokens.wash(tokens.warn)),
        PillTone::Failed => (tokens.err, tokens.wash(tokens.err)),
    };
    div()
        .id(id)
        .test_support()
        .aria_label(text.to_string())
        .flex_none()
        .slot(TextRole::Meta, tokens)
        .px(px(8.))
        .rounded(px(10.))
        .bg(fill)
        .text_color(word)
        .child(text.to_string())
        .into_any_element()
}

/// The name, in `colour`, with its badge, over a one-line description that
/// ends in an ellipsis when it is long.
fn titles(
    name: &str,
    colour: Paint,
    pill: Option<AnyElement>,
    description: &str,
    tokens: &Tokens,
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(
            h_flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    div()
                        .text_color(colour)
                        .strong()
                        .truncate()
                        .child(name.to_string()),
                )
                .children(pill),
        )
        .when(!description.is_empty(), |titles| {
            titles.child(
                div()
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.muted)
                    .truncate()
                    .child(description.to_string()),
            )
        })
        .into_any_element()
}

/// A 30 px button with an icon before its label.
fn labelled_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: Option<gpui_kit::component::Icon>,
    label: &str,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let raised = tokens.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(space::control(tokens.size)))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .text_color(tokens.text)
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
fn report_lines(report: &Report, tokens: &Tokens) -> AnyElement {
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
                .map(|(at, line)| kit::note((REPORT_ID, at), line, tone, tokens)),
        )
        .into_any_element()
}

/// An inline panel under the header: a title, a field, the choice of where,
/// its buttons and, when there is one, a report.
#[expect(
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
    tokens: &Tokens,
) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .gap(px(space::MEDIUM))
        .p(px(space::LARGE))
        .rounded(px(10.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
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
    fn a_tile_wears_the_first_letter_of_the_names_first_two_parts() {
        for (name, letters) in [
            ("lulu-brave", "LB"),
            ("lulu-chrome", "LC"),
            ("redact-paths", "RP"),
            ("x.y-z", "XY"),
            ("turn", "T"),
            ("a--b", "AB"),
            ("ßx-y", "SS"),
            ("---", "-"),
            ("", ""),
        ] {
            assert_eq!(initials(name), letters, "{name}");
        }
    }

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
