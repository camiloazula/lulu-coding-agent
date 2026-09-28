use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::keymap::{Action, Keymap};
use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use super::{
    BrowserPanel, CapabilitiesPanel, CapabilitySettingsPanel, CommandResultPanel, ContextPanel,
    HelpPanel, LoggerPanel, McpPanel, ModelPanel, PanelAction, PanelChrome, PermissionsPanel,
    ProfilePanel, SessionPanel, SkillsPanel, TelemetryPanel, ThinkingPanel,
};

/// The set of panels the CLI can have open. `ActivePanel::None` means the
/// regular streaming view is shown.
#[derive(Debug)]
pub(crate) enum ActivePanel {
    None,
    Browser(BrowserPanel),
    Capabilities(CapabilitiesPanel),
    CapabilitySettings(CapabilitySettingsPanel),
    CommandResult(CommandResultPanel),
    Context(ContextPanel),
    Help(HelpPanel),
    Mcp(McpPanel),
    Model(ModelPanel),
    Permissions(PermissionsPanel),
    Profile(ProfilePanel),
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

    /// The slash command this panel is the interactive form of. Notices the
    /// panel raises (guards, validation) are rendered under this name so they
    /// look exactly like the typed-argument form of the same command.
    pub(crate) fn command_name(&self) -> &'static str {
        use crate::slash::BuiltinHandler;
        match self {
            ActivePanel::None | ActivePanel::CommandResult(_) => "command",
            // `/profile` and `/skills` are routed before the builtin catalog.
            ActivePanel::Profile(_) => "profile",
            ActivePanel::Skills(_) => "skills",
            ActivePanel::Browser(_) => BuiltinHandler::Browser.command_name(),
            ActivePanel::Capabilities(_) | ActivePanel::CapabilitySettings(_) => {
                BuiltinHandler::Capabilities.command_name()
            }
            ActivePanel::Context(_) => BuiltinHandler::Context.command_name(),
            ActivePanel::Help(_) => BuiltinHandler::Help.command_name(),
            ActivePanel::Mcp(_) => BuiltinHandler::Mcp.command_name(),
            ActivePanel::Model(_) => BuiltinHandler::Model.command_name(),
            ActivePanel::Permissions(_) => BuiltinHandler::Permissions.command_name(),
            ActivePanel::Session(_) => BuiltinHandler::Session.command_name(),
            ActivePanel::Thinking(_) => BuiltinHandler::Thinking.command_name(),
            ActivePanel::Logger(_) => BuiltinHandler::Logger.command_name(),
            ActivePanel::Telemetry(_) => BuiltinHandler::Telemetry.command_name(),
        }
    }

    fn panel(&self) -> Option<&dyn PanelChrome> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::CapabilitySettings(p) => Some(p),
            ActivePanel::CommandResult(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Help(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Profile(p) => Some(p),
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
            ActivePanel::CommandResult(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Help(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Profile(p) => Some(p),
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

    /// What the open panel answers to now; an empty sheet when none is open.
    pub(crate) fn keymap(&self) -> Keymap {
        self.panel()
            .map_or_else(|| Keymap::sheet(Vec::new()), PanelChrome::keymap)
    }

    /// Hand `key` to the open panel. Its keymap is the gate: a key it does
    /// not bind (or type into its field) never reaches the panel, and the
    /// binding that closes it (`esc`, and `←` where that is not a section
    /// key) closes it here. While a field is edited or a sub-screen is open,
    /// the panel binds `esc` itself: cancel the edit, or go back one level.
    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let keymap = self.keymap();
        let bound = keymap
            .bindings()
            .iter()
            .find(|binding| binding.matches(key))
            .map(|binding| binding.action);
        match bound {
            Some(Action::Close) => return PanelAction::Close,
            Some(_) => {}
            None if keymap.is_typing(key) => {}
            None => return PanelAction::None,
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
