//! The integrations page of the settings sheet (§10: `/mcp`, `/browser`
//! and `/websearch` open it with their row focused): one link per
//! integration, each opening its own sheet as a sub-screen, and one section
//! for web search.
//!
//! - `MCP servers`: the MCP sheet, whose server forms are one level deeper.
//! - `Browser`: the browser sheet.
//! - `Web search`: one choose-one row per provider of `Slot("web-search")`
//!   the registry holds, the value column saying whether it has its key.
//!   `enter` chooses the provider the slot uses (saved to the config);
//!   `ctrl+e` opens that provider's settings (its API key, its result
//!   limit). Turning web search on or off is the Capabilities tab's.
//!
//! `esc` in an integration's sheet goes back one level: from a server form
//! to the server list, from any list to this page.

use std::sync::Arc;

use agent::{Config, Registry};

use super::capabilities::{setting_of, slot_members, slot_settings_rows, Member};
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::{BrowserSheet, CapabilitiesSheet, McpSheet, PanelAction};
use agent::config_writer::ConfigWriter;

/// The rows' ids: `/mcp` and `/browser` open on theirs. A provider's row is
/// its capability's id.
pub(crate) const MCP: &str = "mcp";
pub(crate) const BROWSER: &str = "browser";
/// The slot whose providers the web search section lists, and what
/// `/websearch` asks to focus: the provider chosen.
pub(crate) const WEB_SEARCH: &str = "web-search";
/// The web search section's heading.
const WEB_SEARCH_GROUP: &str = "Web search";

/// The integration whose sheet is open over the page.
#[derive(Debug)]
enum Open {
    Mcp(Box<McpSheet>),
    Browser(BrowserSheet),
    /// A web search provider's settings.
    Provider(CapabilitiesSheet),
}

impl Open {
    fn owner(&self) -> &dyn SheetOwner {
        match self {
            Open::Mcp(sheet) => &**sheet,
            Open::Browser(sheet) => sheet,
            Open::Provider(sheet) => sheet,
        }
    }

    fn owner_mut(&mut self) -> &mut dyn SheetOwner {
        match self {
            Open::Mcp(sheet) => &mut **sheet,
            Open::Browser(sheet) => sheet,
            Open::Provider(sheet) => sheet,
        }
    }
}

#[derive(Debug)]
pub(crate) struct IntegrationsSheet {
    mcp: Arc<capability_mcp::McpCapability>,
    browser: Arc<capability_browser::BrowserCapability>,
    registry: Arc<Registry>,
    list: Sheet,
    open: Option<Open>,
}

impl IntegrationsSheet {
    pub(crate) fn new(
        mcp: Arc<capability_mcp::McpCapability>,
        browser: Arc<capability_browser::BrowserCapability>,
        registry: Arc<Registry>,
        cfg: &Config,
        global_cfg: &Config,
    ) -> Self {
        let mut list = Sheet::new(
            "Integrations",
            Scope::Saved,
            rows(&browser, &registry, cfg, global_cfg),
        )
        .with_note("Each opens its own settings; changes are saved at once.");
        // Open on the first integration, not on the provider chosen.
        list.set_focus(MCP);
        Self {
            mcp,
            browser,
            registry,
            list,
            open: None,
        }
    }

    /// Whether the MCP sheet is open: the run loop keeps it read-only while
    /// a turn runs.
    pub(crate) const fn edits_mcp(&self) -> bool {
        matches!(self.open, Some(Open::Mcp(_)))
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
            let (members, _) = slot_members(cfg, &self.registry, WEB_SEARCH);
            if let Some(member) = members.iter().find(|member| member.chosen) {
                self.list.set_focus(&member.id);
            }
        } else {
            self.list.set_focus(id);
        }
    }

    /// Open the integration of row `id`.
    fn open(&mut self, id: &str, cfg: &Config, global_cfg: &Config) {
        let open = match id {
            MCP => Open::Mcp(Box::new(McpSheet::new(Arc::clone(&self.mcp), global_cfg))),
            BROWSER => Open::Browser(BrowserSheet::new(Arc::clone(&self.browser), cfg)),
            _ => return,
        };
        self.show(open);
    }

    /// Open the settings of the web search provider `id`, if it has any.
    fn open_provider(&mut self, id: &str, cfg: &Config) {
        let (members, _) = slot_members(cfg, &self.registry, WEB_SEARCH);
        if members
            .iter()
            .any(|member| member.id == id && member.has_settings)
        {
            let sheet = CapabilitiesSheet::settings_of(cfg, Arc::clone(&self.registry), id);
            self.show(Open::Provider(sheet));
        }
    }

    /// Show `open` over the page: its list is a sub-screen of this page, so
    /// `esc` comes back here.
    fn show(&mut self, mut open: Open) {
        open.owner_mut().sheet_mut().set_going_back();
        self.open = Some(open);
    }

    /// `enter` on a web search provider: the slot uses it from the next
    /// turn. While web search is on, the provider is turned on too, so it
    /// takes the slot; while it is off, it stays off, and the provider is
    /// the one turning it on brings.
    fn choose(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let (members, on) = slot_members(cfg, &self.registry, WEB_SEARCH);
        if !members.iter().any(|member| member.id == id) {
            return PanelAction::None;
        }
        agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
            c.set_capability_slot(WEB_SEARCH, id);
            if on {
                c.capabilities.entry(id.to_string()).or_default().enabled = true;
            }
        });
        PanelAction::ReloadConfig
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

/// One link per integration, then the web search providers the registry
/// holds, one choose-one row each.
fn rows(
    browser: &capability_browser::BrowserCapability,
    registry: &Registry,
    cfg: &Config,
    global_cfg: &Config,
) -> Vec<Row> {
    let servers = match super::mcp::server_count(global_cfg) {
        0 => "none".to_string(),
        1 => "1 server".to_string(),
        count => format!("{count} servers"),
    };
    let running = if browser.is_running() {
        "running"
    } else {
        "not running"
    };
    let mut rows = vec![
        Row::link(MCP, "MCP servers", &servers)
            .describe("Tools from Model Context Protocol servers"),
        Row::link(BROWSER, "Browser", running).describe("Chrome, for the browser tools"),
    ];
    let (members, on) = slot_members(cfg, registry, WEB_SEARCH);
    rows.extend(members.iter().map(|member| provider_row(member, on)));
    rows
}

/// A web search provider: chosen or not, its key's state on the right, and
/// `ctrl+e` for its settings when it has any.
fn provider_row(member: &Member, on: bool) -> Row {
    let row = Row::choice(&member.id, &member.name, member.chosen)
        .describe(&member.description)
        .aside(&member.key.words())
        .in_group(WEB_SEARCH_GROUP);
    let row = if member.has_settings {
        row.editing_details()
    } else {
        row
    };
    row.detail(if on {
        "Web search uses one provider at a time, from the next turn."
    } else {
        "Web search is off: the Capabilities tab turns it on."
    })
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
            .set_rows(rows(&self.browser, &self.registry, cfg, global_cfg));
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
                self.open(&row, cfg, global_cfg);
                PanelAction::None
            }
            (None, SheetEvent::Choose(row)) => self.choose(&row, cfg, global_cfg, writer),
            (None, SheetEvent::Details) => {
                if let Some(id) = self.list.focused().map(|row| row.id.clone()) {
                    self.open_provider(&id, cfg);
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
