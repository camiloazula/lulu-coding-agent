//! The integrations page of the settings sheet (§10: `/mcp`, `/browser`,
//! `/ddg`, `/exa`, `/tavily` open it with their row focused): one link per
//! integration, each opening its own sheet as a sub-screen.
//!
//! - `MCP servers`: the MCP sheet, whose server forms are one level deeper.
//! - `Browser`: the browser sheet.
//! - The web-search backends the registry holds, under `Web search`: the
//!   capabilities sheet's web-search sub-screen, the backend's first
//!   setting focused (the slot's switch, the backend in use and every
//!   backend's settings live there, as on the capabilities page).
//!
//! `esc` in an integration's sheet goes back one level: from a server form
//! to the server list, from any list to this page.

use std::sync::Arc;

use agent::{Config, Registry};

use super::capabilities::listed;
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::{BrowserSheet, CapabilitiesSheet, McpSheet, PanelAction};
use crate::config_writer::ConfigWriter;

/// The rows' ids: `/mcp` and `/browser` open on theirs, `/ddg`, `/exa` and
/// `/tavily` on their backend's (the capability's id).
pub(crate) const MCP: &str = "mcp";
pub(crate) const BROWSER: &str = "browser";
pub(crate) const DDG: &str = "web-search-ddg";
pub(crate) const EXA: &str = "web-search-exa";
pub(crate) const TAVILY: &str = "web-search-tavily";
const BACKENDS: [&str; 3] = [DDG, EXA, TAVILY];

/// The integration whose sheet is open over the page.
#[derive(Debug)]
enum Open {
    Mcp(Box<McpSheet>),
    Browser(BrowserSheet),
    /// The capabilities sheet, on its web-search sub-screen.
    Search(CapabilitiesSheet),
}

impl Open {
    fn owner(&self) -> &dyn SheetOwner {
        match self {
            Open::Mcp(sheet) => &**sheet,
            Open::Browser(sheet) => sheet,
            Open::Search(sheet) => sheet,
        }
    }

    fn owner_mut(&mut self) -> &mut dyn SheetOwner {
        match self {
            Open::Mcp(sheet) => &mut **sheet,
            Open::Browser(sheet) => sheet,
            Open::Search(sheet) => sheet,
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
        let list = Sheet::new(
            "Integrations",
            Scope::Saved,
            rows(&browser, &registry, cfg, global_cfg),
        )
        .with_note("Each opens its own settings; changes are saved at once.");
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

    /// Open the integration of row `id`.
    fn open(&mut self, id: &str, cfg: &Config, global_cfg: &Config) {
        let mut open =
            match id {
                MCP => Open::Mcp(Box::new(McpSheet::new(Arc::clone(&self.mcp), global_cfg))),
                BROWSER => Open::Browser(BrowserSheet::new(Arc::clone(&self.browser), cfg)),
                backend if BACKENDS.contains(&backend) => Open::Search(
                    CapabilitiesSheet::opened_on(cfg, Arc::clone(&self.registry), backend),
                ),
                _ => return,
            };
        // Its list is a sub-screen of this page: `esc` comes back here.
        open.owner_mut().sheet_mut().set_going_back();
        self.open = Some(open);
    }

    /// `esc` in the open integration: back one level inside it, or to this
    /// page from its list. The web-search sub-screen was opened directly,
    /// so it comes straight back.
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

/// One link per integration; the backends only when the registry holds
/// them.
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
    rows.extend(BACKENDS.iter().filter_map(|id| {
        let backend = listed(cfg, registry, id)?;
        let value = if backend.in_use { "in use" } else { "" };
        Some(
            Row::link(id, &backend.name, value)
                .describe(&backend.description)
                .in_group("Web search"),
        )
    }));
    rows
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
            (None, _) => PanelAction::None,
        };
        self.refresh(cfg, global_cfg);
        action
    }
}

#[cfg(test)]
mod tests;
