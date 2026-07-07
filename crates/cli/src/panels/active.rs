use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use config::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

use super::{
    BrowserPanel, CapabilitiesPanel, CapabilitySettingsPanel, ContextPanel, LoggerPanel, McpPanel,
    ModelPanel, PanelAction, PanelChrome, PermissionsPanel, SessionPanel, SkillsPanel,
    TelemetryPanel, ThinkingPanel,
};

/// The set of panels the CLI can have open. `ActivePanel::None` means the
/// regular streaming view is shown.
#[derive(Debug)]
pub(crate) enum ActivePanel {
    None,
    Browser(BrowserPanel),
    Capabilities(CapabilitiesPanel),
    CapabilitySettings(CapabilitySettingsPanel),
    Context(ContextPanel),
    Mcp(McpPanel),
    Model(ModelPanel),
    Permissions(PermissionsPanel),
    Session(SessionPanel),
    Skills(SkillsPanel),
    Thinking(ThinkingPanel),
    Logger(LoggerPanel),
    Telemetry(TelemetryPanel),
}

impl ActivePanel {
    pub(crate) fn is_open(&self) -> bool {
        !matches!(self, ActivePanel::None)
    }

    fn panel(&self) -> Option<&dyn PanelChrome> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::CapabilitySettings(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Thinking(p) => Some(p),
            ActivePanel::Logger(p) => Some(p),
            ActivePanel::Telemetry(p) => Some(p),
        }
    }

    fn panel_mut(&mut self) -> Option<&mut dyn PanelChrome> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::CapabilitySettings(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Thinking(p) => Some(p),
            ActivePanel::Logger(p) => Some(p),
            ActivePanel::Telemetry(p) => Some(p),
        }
    }

    /// How many rows this panel wants in the dropdown chrome area below
    /// the input. Returns 0 when no panel is open. Numbers are tuned per
    /// panel based on its natural content (list/form + hint row).
    /// The viewport sizer in `events::resize_viewport` adds this to the
    /// rest of the chrome, so an N-row panel grows the inline viewport
    /// by N rows when opened and shrinks it back when closed.
    pub(crate) fn height(&self) -> u16 {
        self.panel().map_or(0, PanelChrome::height)
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config) {
        if let Some(panel) = self.panel() {
            panel.render(frame, area, cfg, global_cfg);
        }
    }

    /// Whether the active panel is in a text-editing sub-state. When true,
    /// `handle_key` lets Esc reach the panel (to cancel the edit) instead
    /// of closing the panel outright.
    fn is_editing(&self) -> bool {
        self.panel().is_some_and(PanelChrome::is_editing)
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        // Universal escape: every panel closes on Esc or ← ("back" at the top
        // level backs out of the panel itself) — unless the panel reports
        // is_editing(), which routes the key to the panel instead: mid
        // text-edit Esc cancels the edit (← is inert there, so cursor habits
        // can't drop typed input), and drilled panels (/model, /mcp) treat
        // both as back-to-list.
        if (key.code == KeyCode::Esc || key.code == KeyCode::Left) && !self.is_editing() {
            return PanelAction::Close;
        }
        self.panel_mut().map_or(PanelAction::None, |panel| {
            panel.handle_key(key, cfg, global_cfg, writer)
        })
    }

    /// Route a clipboard paste to the active panel's focused edit field. A
    /// no-op when the panel has no text field or isn't mid-edit — paste
    /// arrives on a separate event path from key presses (bracketed paste),
    /// so without this the text would fall through to the chat composer
    /// hidden behind the panel. The caller forwards a paste here whenever a
    /// panel is open, so it is also the swallow point for non-editing panels.
    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(panel) = self.panel_mut() {
            panel.paste(s);
        }
    }
}
