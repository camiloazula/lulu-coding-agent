//! The integrations page of the settings sheet (§10: `/mcp`
//! and `/websearch` open it with their row focused): one link per
//! integration, each opening its own sheet as a sub-screen, and one section
//! for web search.
//!
//! - `MCP servers`: the MCP sheet, whose server forms are one level deeper.
//! - `Web search`: one choose-one row per installed plugin that declares a
//!   `web_search` alias, the value column saying where its claim stands
//!   ([`agent::capability_rows::web_search_members`]). `enter` chooses the
//!   one web search uses (saved to the config): the plugin is turned on and
//!   the other claimants off. `ctrl+e` opens the keys the plugin's server is
//!   owed. With no plugin installed the section says so and names the
//!   command that adds one.
//!
//! `esc` in an integration's sheet goes back one level: from a server form
//! to the server list, from any list to this page.

use std::path::PathBuf;
use std::sync::Arc;

use agent::{Config, Registry};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::{McpSheet, PanelAction};
use agent::capabilities_core::ServerSecrets;
use agent::capability_rows::{
    choose_web_search, web_search_members, web_search_note, web_search_notice, Member,
    PLUGIN_MEMBER, WEB_SEARCH_GROUP,
};
use agent::config_writer::ConfigWriter;
use agent::server_keys::KeyBook;

/// The rows' ids: `/mcp` opens on its. A plugin's row is `plugin:<name>`.
pub(crate) const MCP: &str = "mcp";

/// The id `/websearch` focuses: the plugin chosen, or, with none, the row that
/// says there is none.
pub(crate) const WEB_SEARCH: &str = "web-search";

/// The row in the Web search section while no plugin offers it.
const NO_PLUGIN: &str = "web-search-none";

/// The integration whose sheet is open over the page.
#[derive(Debug)]
enum Open {
    Mcp(Box<McpSheet>),
    /// The keys a plugin's server is owed, opened from the plugin's row in
    /// Web search (`ctrl+e`): the MCP sheet on that server's form, so `esc`
    /// comes straight back to the page.
    Keys(Box<McpSheet>),
}

impl Open {
    fn owner(&self) -> &dyn SheetOwner {
        match self {
            Open::Mcp(sheet) | Open::Keys(sheet) => &**sheet,
        }
    }

    fn owner_mut(&mut self) -> &mut dyn SheetOwner {
        match self {
            Open::Mcp(sheet) | Open::Keys(sheet) => &mut **sheet,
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

    /// The rows the palette lists for this tab (§9.13): the page's.
    pub(crate) fn palette_rows(&self) -> Vec<Row> {
        self.list.rows().to_vec()
    }

    /// Focus row `id`: [`WEB_SEARCH`] focuses the plugin chosen, or the row
    /// that says there is none.
    pub(crate) fn focus(&mut self, id: &str, cfg: &Config) {
        if id == WEB_SEARCH {
            let (members, _) = web_search_members(cfg, &self.registry, &self.workspace_dirs);
            match members.iter().find(|member| member.chosen) {
                Some(member) => self.list.set_focus(&member.id),
                None if members.is_empty() => self.list.set_focus(NO_PLUGIN),
                None => {}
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

    /// Show `open` over the page: its list is a sub-screen of this page, so
    /// `esc` comes back here.
    fn show(&mut self, mut open: Open) {
        open.owner_mut().sheet_mut().set_going_back();
        self.open = Some(open);
    }

    /// `enter` on a web search row: web search uses it from the next turn.
    /// The plugin is turned on and the other plugins that claim `web_search`
    /// off.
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

/// One link per integration, then the web search choices: the plugins that
/// claim `web_search`, one choose-one row each, or one row saying there is none.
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
    if members.is_empty() {
        let words = no_plugin.as_deref().unwrap_or_default();
        rows.push(
            Row::tagged(NO_PLUGIN, "Search plugins", "none installed")
                .detail(words)
                .in_group(WEB_SEARCH_GROUP),
        );
    }
    rows.extend(
        members
            .iter()
            .map(|member| plugin_row(member, on, no_plugin.as_deref())),
    );
    rows
}

/// A web search choice: chosen or not, where its claim stands on the right,
/// and `ctrl+e` for the keys its server is owed when it declares any.
fn plugin_row(member: &Member, on: bool, notice: Option<&str>) -> Row {
    let row = Row::choice(&member.id, &member.name, member.chosen)
        .describe(&member.description)
        .aside(&member.aside())
        .in_group(WEB_SEARCH_GROUP);
    let row = if member.has_settings {
        row.editing_details()
    } else {
        row
    };
    let words: Vec<String> = [web_search_note(on), notice.map(str::to_string)]
        .into_iter()
        .flatten()
        .collect();
    row.detail(&words.join(" "))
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
