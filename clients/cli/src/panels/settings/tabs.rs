//! `/settings` (§10): one sheet whose tabs are every setting, Model ·
//! Permissions · Security · Effort · Profile · Capabilities · Integrations · Logs.
//!
//! Each tab is a page: the sheet of the command that opens it (`/model`,
//! `/mode`, `/effort`, …), which builds its rows and answers its keys as it
//! does alone. The settings sheet only puts it in place: its list takes the
//! title `Settings` and the tabs, a sub-screen the trail
//! `Settings › <tab>` before its own title, and `←` `→` (the sheet's
//! [`SheetEvent::Tab`]) open the next page from any of them.

use std::sync::Arc;

use agent::config::Profile;
use agent::{Config, Registry};
use capability_permission::Mode;

use crate::panels::integrations::IntegrationsSheet;
use crate::panels::providers::KeyJobEnd;
use crate::panels::security::SecuritySheet;
use crate::panels::sheet::{Row, Sheet, SheetEvent, SheetOwner};
use crate::panels::{CapabilitiesSheet, ModelSheet, PanelAction, ProvidersSheet};
use agent::config_writer::ConfigWriter;

use super::{EffortSheet, LogsSheet, PermissionsSheet, ProfileSheet};

/// The settings sheet's tabs, in order (§10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Model,
    Providers,
    Permissions,
    Security,
    Effort,
    Profile,
    Capabilities,
    Integrations,
    Logs,
}

impl SettingsTab {
    pub(crate) const ALL: [Self; 9] = [
        Self::Model,
        Self::Providers,
        Self::Permissions,
        Self::Security,
        Self::Effort,
        Self::Profile,
        Self::Capabilities,
        Self::Integrations,
        Self::Logs,
    ];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Model => "Model",
            Self::Providers => "Providers",
            Self::Permissions => "Permissions",
            Self::Security => "Security",
            Self::Effort => "Effort",
            Self::Profile => "Profile",
            Self::Capabilities => "Capabilities",
            Self::Integrations => "Integrations",
            Self::Logs => "Logs",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }
}

/// What the pages are built from besides the config: the agent's handles,
/// and the session's settings. The App hands the sheet a fresh one before
/// every key and frame ([`SettingsSheet::set_context`]): a model chosen on
/// the Model tab keeps the sheet open, and changes the Effort tab's levels.
#[derive(Clone, Debug)]
pub(crate) struct SettingsContext {
    pub(crate) registry: Arc<Registry>,
    pub(crate) mcp: Arc<capability_mcp::McpCapability>,
    pub(crate) mode: Mode,
    pub(crate) profile: Profile,
    /// The model in use's provider's effort levels (none without a model),
    /// and the session's.
    pub(crate) effort_levels: Vec<&'static str>,
    /// Why the model in use has no effort levels although there is a model
    /// (`agent::effort_unavailable`): its engine takes none, or lulu cannot tell.
    pub(crate) effort_unavailable: Option<agent::EffortUnavailable>,
    pub(crate) effort: String,
    /// The session's thinking state (`on` or `off`) where the engine has an
    /// independent switch, `None` where it has none.
    pub(crate) thinking: Option<String>,
    /// The session's workspace folders: a project's plugins are among the
    /// web search choices.
    pub(crate) workspace_dirs: Arc<[std::path::PathBuf]>,
    /// Where the keys MCP servers are owed are kept (the config writer's
    /// book); none for a sheet built bare, which then shows no key rows.
    pub(crate) keys: Option<agent::server_keys::KeyBook>,
}

#[cfg(test)]
impl SettingsContext {
    /// A context for tests: an empty registry, a fresh MCP
    /// handle, the default mode and profile, and `OpenAI`'s effort levels.
    pub(crate) fn for_test() -> Self {
        Self {
            registry: Arc::default(),
            mcp: capability_mcp::McpCapability::shared(),
            mode: Mode::Manual,
            profile: Profile::default(),
            effort_levels: agent::providers::effort_level_names(agent::BackendProtocol::OpenAi),
            effort_unavailable: None,
            effort: "medium".to_string(),
            thinking: None,
            workspace_dirs: Arc::from([]),
            keys: None,
        }
    }
}

/// A tab's page.
#[derive(Debug)]
pub(crate) enum Page {
    Model(Box<ModelSheet>),
    Providers(Box<ProvidersSheet>),
    Permissions(PermissionsSheet),
    Security(Box<SecuritySheet>),
    Effort(EffortSheet),
    Profile(ProfileSheet),
    Capabilities(CapabilitiesSheet),
    Integrations(Box<IntegrationsSheet>),
    Logs(LogsSheet),
}

/// Tests build a page themselves and open the settings sheet on it.
#[cfg(test)]
macro_rules! page_from {
    ($($variant:ident($sheet:ty)),* $(,)?) => {$(
        impl From<$sheet> for Page {
            fn from(sheet: $sheet) -> Self {
                Page::$variant(sheet.into())
            }
        }
    )*};
}

#[cfg(test)]
page_from!(
    Model(ModelSheet),
    Providers(ProvidersSheet),
    Permissions(PermissionsSheet),
    Security(SecuritySheet),
    Effort(EffortSheet),
    Profile(ProfileSheet),
    Capabilities(CapabilitiesSheet),
    Integrations(IntegrationsSheet),
    Logs(LogsSheet),
);

impl Page {
    fn build(
        tab: SettingsTab,
        context: &SettingsContext,
        cfg: &Config,
        global_cfg: &Config,
    ) -> Self {
        match tab {
            SettingsTab::Model => Page::Model(Box::new(ModelSheet::new(cfg))),
            SettingsTab::Providers => Page::Providers(Box::new(ProvidersSheet::new(cfg))),
            SettingsTab::Permissions => Page::Permissions(PermissionsSheet::new(context.mode)),
            SettingsTab::Security => Page::Security(Box::new(SecuritySheet::new(
                cfg,
                Arc::clone(&context.registry),
                Arc::clone(&context.workspace_dirs),
                context.mode,
            ))),
            SettingsTab::Effort => Page::Effort(
                EffortSheet::new(&context.effort_levels, &context.effort)
                    .lacking_effort(context.effort_unavailable)
                    .with_thinking(context.thinking.as_deref()),
            ),
            SettingsTab::Profile => Page::Profile(ProfileSheet::new(context.profile)),
            SettingsTab::Capabilities => {
                Page::Capabilities(CapabilitiesSheet::new(cfg, Arc::clone(&context.registry)))
            }
            SettingsTab::Integrations => {
                let sheet = IntegrationsSheet::new(
                    Arc::clone(&context.mcp),
                    Arc::clone(&context.registry),
                    Arc::clone(&context.workspace_dirs),
                    cfg,
                    global_cfg,
                );
                Page::Integrations(Box::new(match &context.keys {
                    Some(keys) => sheet.with_keys(
                        keys.clone(),
                        super::super::server_keys::plugin_servers(cfg, &context.workspace_dirs),
                    ),
                    None => sheet,
                }))
            }
            SettingsTab::Logs => Page::Logs(LogsSheet::new(cfg)),
        }
    }

    const fn tab(&self) -> SettingsTab {
        match self {
            Page::Model(_) => SettingsTab::Model,
            Page::Providers(_) => SettingsTab::Providers,
            Page::Permissions(_) => SettingsTab::Permissions,
            Page::Security(_) => SettingsTab::Security,
            Page::Effort(_) => SettingsTab::Effort,
            Page::Profile(_) => SettingsTab::Profile,
            Page::Capabilities(_) => SettingsTab::Capabilities,
            Page::Integrations(_) => SettingsTab::Integrations,
            Page::Logs(_) => SettingsTab::Logs,
        }
    }

    fn owner(&self) -> &dyn SheetOwner {
        match self {
            Page::Model(page) => &**page,
            Page::Providers(page) => &**page,
            Page::Permissions(page) => page,
            Page::Security(page) => &**page,
            Page::Effort(page) => page,
            Page::Profile(page) => page,
            Page::Capabilities(page) => page,
            Page::Integrations(page) => &**page,
            Page::Logs(page) => page,
        }
    }

    /// Focus row `id`: on the Model and Integrations tabs it may name a row
    /// of a sub-screen (a provider's details or settings, the model's
    /// settings), which then opens.
    fn focus(&mut self, id: &str, cfg: &Config) {
        match self {
            Page::Model(page) => page.focus(id, cfg),
            Page::Integrations(page) => page.focus(id, cfg),
            page => page.owner_mut().sheet_mut().set_focus(id),
        }
    }

    fn owner_mut(&mut self) -> &mut dyn SheetOwner {
        match self {
            Page::Model(page) => &mut **page,
            Page::Providers(page) => &mut **page,
            Page::Permissions(page) => page,
            Page::Security(page) => &mut **page,
            Page::Effort(page) => page,
            Page::Profile(page) => page,
            Page::Capabilities(page) => page,
            Page::Integrations(page) => &mut **page,
            Page::Logs(page) => page,
        }
    }
}

/// Every settings row, tab by tab, as the palette lists them (§9.13): each
/// page's rows as it opens, for the Model tab the rows that need no model
/// list (every provider's details and the model in use's settings), since
/// its list is fetched live, and on the Integrations tab each web search
/// provider's settings too. Building them opens nothing.
pub(crate) fn every_row(
    context: &SettingsContext,
    cfg: &Config,
    global_cfg: &Config,
) -> Vec<(SettingsTab, Row)> {
    let mut rows = Vec::new();
    for tab in SettingsTab::ALL {
        let page_rows = match tab {
            SettingsTab::Model => ModelSheet::palette_rows(cfg),
            tab => match Page::build(tab, context, cfg, global_cfg) {
                Page::Integrations(page) => page.palette_rows(),
                page => page.owner().sheet().rows().to_vec(),
            },
        };
        // A row nothing acts on (a note, a fact, Security's facts the cursor
        // stops on) is not somewhere to go.
        rows.extend(
            page_rows
                .into_iter()
                .filter(|row| !row.inert && !row.fixed)
                .map(|row| (tab, row)),
        );
    }
    rows
}

#[derive(Debug)]
pub(crate) struct SettingsSheet {
    context: SettingsContext,
    page: Page,
}

impl SettingsSheet {
    /// Open on `tab`, with row `focus` focused when given (its default row,
    /// such as the chosen option, otherwise).
    pub(crate) fn open(
        context: SettingsContext,
        tab: SettingsTab,
        focus: Option<&str>,
        cfg: &Config,
        global_cfg: &Config,
    ) -> Self {
        let mut page = Page::build(tab, &context, cfg, global_cfg);
        if let Some(id) = focus {
            page.focus(id, cfg);
        }
        Self::on(context, page)
    }

    /// Open on `page`, already built: for tests that need a page's own
    /// shape (a model list that came in, a registry of their own).
    #[cfg(test)]
    pub(crate) fn with_page(context: SettingsContext, page: Page) -> Self {
        Self::on(context, page)
    }

    fn on(context: SettingsContext, page: Page) -> Self {
        let mut sheet = Self { context, page };
        sheet.place();
        sheet
    }

    pub(crate) const fn tab(&self) -> SettingsTab {
        self.page.tab()
    }

    #[cfg(test)]
    pub(crate) const fn page(&self) -> &Page {
        &self.page
    }

    /// Take the session's settings as they are now. The next tab opened is
    /// built from them, and the page shown is built again when what it
    /// lists changed: the Effort tab after a model swap, for one.
    pub(crate) fn set_context(
        &mut self,
        context: SettingsContext,
        cfg: &Config,
        global_cfg: &Config,
    ) {
        let old = &self.context;
        let stale = match self.page {
            Page::Permissions(_) | Page::Security(_) => old.mode != context.mode,
            Page::Effort(_) => {
                old.effort_levels != context.effort_levels
                    || old.effort_unavailable != context.effort_unavailable
                    || old.effort != context.effort
                    || old.thinking != context.thinking
            }
            Page::Profile(_) => old.profile != context.profile,
            _ => false,
        };
        self.context = context;
        if stale {
            self.page = Page::build(self.tab(), &self.context, cfg, global_cfg);
            self.place();
        }
    }

    /// Whether the MCP server list or a server's form is open.
    pub(crate) const fn edits_mcp(&self) -> bool {
        matches!(&self.page, Page::Integrations(page) if page.edits_mcp())
    }

    /// Put the page's sheet in place: the tabs, and the title `Settings` on
    /// its list, or the trail `Settings › <tab>` on a sub-screen.
    fn place(&mut self) {
        let tab = self.tab();
        let names = SettingsTab::ALL.map(SettingsTab::name);
        let sheet = self.page.owner_mut().sheet_mut();
        sheet.set_tabs(&names, tab.index());
        if sheet.goes_back() {
            let beneath: Vec<String> = sheet.beneath_titles().to_vec();
            let named = sheet.trail_tab().map(str::to_string);
            let mut trail = vec!["Settings", named.as_deref().unwrap_or(tab.name())];
            trail.extend(beneath.iter().map(String::as_str));
            sheet.set_trail(&trail);
        } else {
            sheet.set_title("Settings");
        }
    }
}

impl SheetOwner for SettingsSheet {
    fn sheet(&self) -> &Sheet {
        self.page.owner().sheet()
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        self.page.owner_mut().sheet_mut()
    }

    fn refresh(&mut self, cfg: &Config, global_cfg: &Config) {
        self.page.owner_mut().refresh(cfg, global_cfg);
        self.place();
    }

    fn key_write_settled(&mut self, settled: &KeyJobEnd, cfg: &Config) {
        self.page.owner_mut().key_write_settled(settled, cfg);
        self.place();
    }

    fn refuse_question(&mut self, global_cfg: &Config) -> Option<PanelAction> {
        self.page.owner_mut().refuse_question(global_cfg)
    }

    /// `←` `→` open the tab they moved to; every other event is the page's.
    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let action = match event {
            SheetEvent::Tab(at) => {
                if let Some(tab) = SettingsTab::ALL.get(at) {
                    self.page = Page::build(*tab, &self.context, cfg, global_cfg);
                }
                PanelAction::None
            }
            event => self.page.owner_mut().answer(event, cfg, global_cfg, writer),
        };
        self.place();
        action
    }
}

#[cfg(test)]
mod tests;
