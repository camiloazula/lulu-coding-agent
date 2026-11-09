//! The integrations page of the settings sheet (§10: `/mcp`
//! and `/websearch` open it with their row focused): one link per
//! integration, each opening its own sheet as a sub-screen, and one section
//! for web search.
//!
//! - `MCP servers`: the MCP sheet, whose server forms are one level deeper.
//! - `Web search`: one choose-one row per provider of `Slot("web-search")`
//!   the registry holds, the value column saying whether it has its key,
//!   then one per installed plugin that declares a `web_search` alias, the
//!   value column saying where its claim stands
//!   ([`agent::capability_rows::web_search_members`]). `enter` chooses the
//!   one web search uses (saved to the config): a plugin is turned on and
//!   the other claimants off; a provider takes the slot and every claimant
//!   is turned off. `ctrl+e` opens a provider's settings (its API key, its
//!   result limit). Turning web search on or off is the Capabilities tab's.
//!
//! `esc` in an integration's sheet goes back one level: from a server form
//! to the server list, from any list to this page.

use std::path::PathBuf;
use std::sync::Arc;

use agent::{Config, Registry};

use super::capabilities::slot_settings_rows;
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::{CapabilitiesSheet, McpSheet, PanelAction};
use agent::capabilities_core::ServerSecrets;
use agent::capability_rows::{
    choose_web_search, setting_of, web_search_members, web_search_note, web_search_notice, Member,
    PLUGIN_MEMBER, WEB_SEARCH, WEB_SEARCH_GROUP,
};
use agent::config_writer::ConfigWriter;
use agent::present::Frontend;
use agent::server_keys::KeyBook;

/// The rows' ids: `/mcp` opens on its. A provider's row is
/// its capability's id.
pub(crate) const MCP: &str = "mcp";

/// The integration whose sheet is open over the page.
#[derive(Debug)]
enum Open {
    Mcp(Box<McpSheet>),
    /// The keys a plugin's server is owed, opened from the plugin's row in
    /// Web search (`ctrl+e`): the MCP sheet on that server's form, so `esc`
    /// comes straight back to the page.
    Keys(Box<McpSheet>),
    /// A web search provider's settings.
    Provider(Box<CapabilitiesSheet>),
}

impl Open {
    fn owner(&self) -> &dyn SheetOwner {
        match self {
            Open::Mcp(sheet) | Open::Keys(sheet) => &**sheet,
            Open::Provider(sheet) => &**sheet,
        }
    }

    fn owner_mut(&mut self) -> &mut dyn SheetOwner {
        match self {
            Open::Mcp(sheet) | Open::Keys(sheet) => &mut **sheet,
            Open::Provider(sheet) => &mut **sheet,
        }
    }
}

#[derive(Debug)]
pub(crate) struct IntegrationsSheet {
    mcp: Arc<capability_mcp::McpCapability>,
    registry: Arc<Registry>,
    /// The session's folders: a project's plugins are web search choices.
    workspace_dirs: Arc<[PathBuf]>,
    list: Sheet,
    open: Option<Open>,
    /// Where the keys servers are owed are kept; none for a sheet built bare.
    keys: Option<KeyBook>,
    /// The servers plugins bundle that are owed keys.
    plugin_servers: Vec<ServerSecrets>,
}

impl IntegrationsSheet {
    pub(crate) fn new(
        mcp: Arc<capability_mcp::McpCapability>,
        registry: Arc<Registry>,
        workspace_dirs: Arc<[PathBuf]>,
        cfg: &Config,
        global_cfg: &Config,
    ) -> Self {
        let mut list = Sheet::new(
            "Integrations",
            Scope::Saved,
            rows(&registry, &workspace_dirs, cfg, global_cfg),
        )
        .with_note("Each opens its own settings; changes are saved at once.");
        // Open on the first integration, not on the provider chosen.
        list.set_focus(MCP);
        Self {
            mcp,
            registry,
            workspace_dirs,
            list,
            open: None,
            keys: None,
            plugin_servers: Vec::new(),
        }
    }

    /// The sheet with the keys servers are owed read from `keys`, and the
    /// servers plugins bundle that are owed some.
    pub(crate) fn with_keys(mut self, keys: KeyBook, plugin_servers: Vec<ServerSecrets>) -> Self {
        self.keys = Some(keys);
        self.plugin_servers = plugin_servers;
        self
    }

    /// Whether the MCP sheet is open: the run loop keeps it read-only while
    /// a turn runs.
    pub(crate) const fn edits_mcp(&self) -> bool {
        matches!(self.open, Some(Open::Mcp(_) | Open::Keys(_)))
    }

    /// The rows the palette lists for this tab (§9.13): the page's, then
    /// every web search provider's settings, whose ids name the provider
    /// ([`Self::focus`] opens its settings on them).
    pub(crate) fn palette_rows(&self, cfg: &Config) -> Vec<Row> {
        let mut rows = self.list.rows().to_vec();
        rows.extend(slot_settings_rows(cfg, &self.registry, WEB_SEARCH));
        rows
    }

    /// Focus row `id`: [`WEB_SEARCH`] focuses the provider chosen, and a
    /// provider's setting opens that provider's settings on it.
    pub(crate) fn focus(&mut self, id: &str, cfg: &Config) {
        if let Some((provider, _)) = setting_of(id) {
            let provider = provider.to_string();
            self.open_provider(&provider, cfg);
            self.sheet_mut().set_focus(id);
        } else if id == WEB_SEARCH {
            let (members, _) = web_search_members(cfg, &self.registry, &self.workspace_dirs);
            if let Some(member) = members.iter().find(|member| member.chosen) {
                self.list.set_focus(&member.id);
            }
        } else {
            self.list.set_focus(id);
        }
    }

    /// Open the integration of row `id`.
    fn open(&mut self, id: &str, global_cfg: &Config) {
        let open = match id {
            MCP => Open::Mcp(Box::new(self.mcp_sheet(global_cfg))),
            _ => return,
        };
        self.show(open);
    }

    /// The MCP sheet, with the keys servers are owed when this page has them.
    fn mcp_sheet(&self, global_cfg: &Config) -> McpSheet {
        let sheet = McpSheet::new(Arc::clone(&self.mcp), global_cfg);
        match &self.keys {
            Some(keys) => sheet.with_keys(keys.clone(), self.plugin_servers.clone(), global_cfg),
            None => sheet,
        }
    }

    /// `ctrl+e` on a plugin in Web search: the keys its alias server is owed,
    /// the first one focused. Nothing for a plugin that declares none.
    fn open_plugin_keys(&mut self, id: &str, cfg: &Config, global_cfg: &Config) {
        let (members, _) = web_search_members(cfg, &self.registry, &self.workspace_dirs);
        let Some(keys) = members
            .iter()
            .find(|member| member.id == id)
            .and_then(|member| member.keys.clone())
        else {
            return;
        };
        let mut sheet = McpSheet::new(Arc::clone(&self.mcp), global_cfg);
        if let Some(book) = &self.keys {
            sheet = sheet.with_keys(book.clone(), vec![keys.clone()], global_cfg);
        }
        sheet.open_keys_of(&keys.server, global_cfg);
        self.show(Open::Keys(Box::new(sheet)));
    }

    /// Open the settings of the web search provider `id`, if it has any.
    fn open_provider(&mut self, id: &str, cfg: &Config) {
        let (members, _) = web_search_members(cfg, &self.registry, &self.workspace_dirs);
        if members
            .iter()
            .any(|member| member.id == id && member.has_settings)
        {
            let sheet = CapabilitiesSheet::settings_of(cfg, Arc::clone(&self.registry), id);
            self.show(Open::Provider(Box::new(sheet)));
        }
    }

    /// Show `open` over the page: its list is a sub-screen of this page, so
    /// `esc` comes back here.
    fn show(&mut self, mut open: Open) {
        open.owner_mut().sheet_mut().set_going_back();
        self.open = Some(open);
    }

    /// `enter` on a web search row: web search uses it from the next turn.
    /// A plugin is turned on and the other plugins that claim `web_search`
    /// off. A provider takes the slot and every claiming plugin is turned
    /// off; while web search is on, the provider is turned on too, and while
    /// it is off, it stays off, the one turning it on brings.
    fn choose(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if choose_web_search(
            id,
            &self.registry,
            &self.workspace_dirs,
            cfg,
            global_cfg,
            writer,
        ) {
            PanelAction::ReloadConfig
        } else {
            PanelAction::None
        }
    }

    /// `esc` in the open integration: back one level inside it, or to this
    /// page from its list. A provider's settings were opened directly, so
    /// they come straight back.
    fn back(&mut self) {
        let inside = match &mut self.open {
            Some(Open::Mcp(sheet)) => sheet.back(),
            _ => false,
        };
        if !inside {
            self.open = None;
        }
    }
}

/// One link per integration, then the web search choices: the providers
/// the registry holds and the plugins that claim `web_search`, one
/// choose-one row each.
fn rows(
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    cfg: &Config,
    global_cfg: &Config,
) -> Vec<Row> {
    let servers = match super::mcp::server_count(global_cfg) {
        0 => "none".to_string(),
        1 => "1 server".to_string(),
        count => format!("{count} servers"),
    };
    let mut rows = vec![Row::link(MCP, "MCP servers", &servers)
        .describe("Tools from Model Context Protocol servers")];
    let (members, on) = web_search_members(cfg, registry, workspace_dirs);
    let no_plugin = web_search_notice(cfg, &members);
    rows.extend(
        members
            .iter()
            .map(|member| provider_row(member, on, no_plugin.as_deref())),
    );
    rows
}

/// A web search choice: chosen or not, its key's state (a plugin: its
/// claim) on the right, and `ctrl+e` for its settings when it has any.
fn provider_row(member: &Member, on: bool, no_plugin: Option<&str>) -> Row {
    let row = Row::choice(&member.id, &member.name, member.chosen)
        .describe(&member.description)
        .aside(&member.aside())
        .in_group(WEB_SEARCH_GROUP);
    let row = if member.has_settings {
        row.editing_details()
    } else {
        row
    };
    let note = web_search_note(on, Frontend::Tui);
    match no_plugin {
        Some(words) => row.detail(&format!("{note} {words}")),
        None => row.detail(&note),
    }
}

impl SheetOwner for IntegrationsSheet {
    fn sheet(&self) -> &Sheet {
        self.open
            .as_ref()
            .map_or(&self.list, |open| open.owner().sheet())
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.open {
            Some(open) => open.owner_mut().sheet_mut(),
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, cfg: &Config, global_cfg: &Config) {
        self.list
            .set_rows(rows(&self.registry, &self.workspace_dirs, cfg, global_cfg));
        if let Some(open) = &mut self.open {
            open.owner_mut().refresh(cfg, global_cfg);
        }
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let action = match (&mut self.open, event) {
            (_, SheetEvent::Close) => return PanelAction::Close,
            (Some(_), SheetEvent::Back) => {
                self.back();
                PanelAction::None
            }
            (Some(open), event) => open.owner_mut().answer(event, cfg, global_cfg, writer),
            (None, SheetEvent::Open(row)) => {
                self.open(&row, global_cfg);
                PanelAction::None
            }
            (None, SheetEvent::Choose(row)) => self.choose(&row, cfg, global_cfg, writer),
            (None, SheetEvent::Details) => {
                if let Some(id) = self.list.focused().map(|row| row.id.clone()) {
                    if id.starts_with(PLUGIN_MEMBER) {
                        self.open_plugin_keys(&id, cfg, global_cfg);
                    } else {
                        self.open_provider(&id, cfg);
                    }
                }
                PanelAction::None
            }
            (None, _) => PanelAction::None,
        };
        self.refresh(cfg, global_cfg);
        action
    }
}

#[cfg(test)]
mod tests;
