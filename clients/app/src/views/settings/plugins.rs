//! Settings › Plugins: the Agent Plugins the
//! session in front finds, and the ones the registry offers, managed where
//! the other settings are.
//!
//! The header has the title, **Refresh** (it looks in the plugin folders
//! again, as `/plugins reload` does, and asks the registry for its index
//! again) and **Add plugin**, a split button: the face opens the Add panel
//! (a registry name, a folder or a git address, where it goes, **Install**,
//! the plan of the install and then its report), the chevron a menu with
//! **New plugin…** and **Open plugins folder**.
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
//! the loader found about them), **Source** (what it was installed from, at
//! which commit, and whether its folder changed since) and **Folder** (its
//! folder). An opened plugin
//! in a plugin folder lulu may remove has **Uninstall** beside its switch,
//! which removes it at once; a typed `/plugins remove` asks on the row first.
//! **Trust** lists on the row what would be pinned and asks: **Trust** or
//! **Keep asking**.
//! Under **From the registry**, the plugins the registry lists that are not
//! installed, each with **Install**.
//!
//! An **Install** fetches the plugin and shows what installing it would do
//! (its parts, warnings and question); the **Install** under that installs it
//! (`installing`).
//!
//! Every row and every change are the plugins capability's
//! (`capability_plugins::sheet`, `ops::run`, `install::prepare`), the terminal's
//! and the editor's too; a change is written to the user's config and the
//! agent rebuilt from it, as every page's is. Nothing blocks the window: the
//! registry's index (a `git clone`) and an install are awaited off the UI
//! thread through the bridge.
//!
//! The plugins are read once ([`FoundPlugins`]) and kept until the page changes
//! them, the session in front changes, or the page is opened again: discovery
//! reads every manifest, too much for each draw. The registry's index is kept
//! for the page's life.

mod entries;
mod found;
mod installing;
mod marks;
mod panels;

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Bounds, Context, Global, Pixels};
use lulu_sdk::capabilities::plugins::install;
use lulu_sdk::capabilities::plugins::ops::{
    self, Command, Place, PluginFormNext, Removal, TrustAsk,
};
use lulu_sdk::capabilities::plugins::registry::Index;
use lulu_sdk::capabilities::plugins::sheet::{GLOBAL_GROUP, PROJECT_GROUP, REGISTRY_GROUP};
use lulu_sdk::capabilities::plugins::{PluginsConfigExt as _, Roots, Scope, DEFAULT_REGISTRY};

pub use self::found::FoundPlugins;
use self::installing::{Install, Installing};
pub(super) use self::panels::PluginsShown;
use super::kit::{self, Tone};
use super::SettingsSheet;
use crate::platform::{run, Platform};
use crate::theme::space;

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
/// A line of what a trust would pin.
const TRUST_LINE_ID: &str = "plugin-trust-line";
/// A line of an install's plan.
const PLAN_LINE_ID: &str = "plugin-plan-line";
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

/// The page's own state.
#[derive(Debug, Default)]
pub struct PluginsPageState {
    /// The removal being asked on its plugin's row: the plugin by its folder.
    removing: Option<Removal>,
    /// The trust being asked on its plugin's row, with what it would pin.
    trusting: Option<TrustAsk>,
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
    /// The install under way, from the Add panel or a registry's row.
    installing: Installing,
    /// How the last install ended.
    report: Option<Report>,
    /// The plugins opened in place, by folder.
    open: HashSet<PathBuf>,
}

impl PluginsPageState {
    /// Read the plugins again before the next draw.
    pub(super) fn forget(&mut self) {
        self.fresh = false;
    }

    /// The questions being asked and the install's plan go unanswered:
    /// another session came to the front.
    pub(super) fn withdraw(&mut self) {
        self.removing = None;
        self.leave();
    }

    /// The page is left, or its sheet closes: a plan shown goes with it, and
    /// what it fetched, and so does a trust question.
    pub(super) fn leave(&mut self) {
        self.installing.cancel();
        self.trusting = None;
    }

    /// `esc` on the page: the Add plugin menu goes, else an install's plan, a
    /// removal or a trust being asked; `true` when one went.
    pub(super) fn dismiss(&mut self) -> bool {
        if self.menu {
            self.menu = false;
            return true;
        }
        self.installing.cancel() || self.removing.take().is_some() || self.trusting.take().is_some()
    }

    /// Where the panels make a plugin. A plan the Add panel showed was for the
    /// place before, so it goes with a change of place.
    fn choose_project(&mut self, project: bool) {
        if self.project != project {
            self.installing.cancel_typed();
        }
        self.project = project;
    }

    /// Open `panel` under the header. A plan the Add panel showed goes when
    /// another takes its place.
    fn open_panel(&mut self, panel: Panel) {
        if panel != Panel::Add {
            self.installing.cancel_typed();
        }
        self.panel = panel;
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
            self.plugins.installing.cancel_offered();
            self.registry_fetch(cx);
        }
        self.plugins_run(command, cx);
    }

    /// `act` where the page's forms act: the session in front.
    fn at_the_place(
        &self,
        cx: &gpui_kit::App,
        act: impl FnOnce(&Place<'_>) -> PluginFormNext,
    ) -> PluginFormNext {
        let (config, at) = (self.backend.saver.config(), self.skills_at(cx));
        act(&Place {
            config: &config,
            home: agent::StorageDirs::lulu_home(),
            profile: at.profile,
            workspace_dirs: &at.folders,
            skill_names: Some(&capability_skills::skill_names),
        })
    }

    fn plugins_run(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let step = self.at_the_place(cx, |place| ops::run(command, place));
        self.plugins_follow(step, cx);
    }

    /// Uninstall on a plugin's row: the click is the yes, so the removal is
    /// confirmed at once instead of asked on the row (a typed `/plugins
    /// remove` still asks).
    fn plugins_uninstall(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        match self.at_the_place(cx, |place| ops::run(command, place)) {
            PluginFormNext::Ask(removal) => {
                self.plugins.trusting = None;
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
        let step = self.at_the_place(cx, |place| removal.confirm(place));
        self.plugins_follow(step, cx);
    }

    /// The trust asked on a row was answered Trust: what was listed is
    /// pinned, if the folder still holds it.
    fn confirm_plugin_trust(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.plugins.trusting.take() else {
            return;
        };
        if self.refuse_while_busy(cx) {
            return;
        }
        let step = self.at_the_place(cx, |place| ask.confirm(place));
        self.plugins_follow(step, cx);
    }

    /// Open the row of the plugin in `dir` and bring it into view, for the
    /// question asked on it.
    fn plugins_show_row(&mut self, dir: &std::path::Path, cx: &mut Context<Self>) {
        let found = self.plugins_found(cx);
        if let Some(row) = found.entries.iter().position(|entry| entry.dir == dir) {
            self.aim = Some(kit::SearchAim::new((PLUGIN_ID, row).into()));
        }
        self.plugins.open.insert(dir.to_path_buf());
        cx.notify();
    }

    /// Do what the plugins capability says comes next: write and reload, ask
    /// on the plugin's row, or say why nothing was done.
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
            // One question at a time.
            PluginFormNext::Ask(removal) => {
                self.plugins_show_row(&removal.dir, cx);
                self.plugins.trusting = None;
                self.plugins.removing = Some(removal);
            }
            PluginFormNext::AskTrust(ask) => {
                self.plugins_show_row(&ask.dir, cx);
                self.plugins.removing = None;
                self.plugins.trusting = Some(ask);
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
                self.plugins.open_panel(Panel::Closed);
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
}
