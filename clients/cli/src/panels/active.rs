use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::keymap::{Action, Keymap};
use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use super::sheet::SheetOwner;
use super::{
    BrowserSheet, CapabilitiesSheet, ContextSheet, EffortSheet, KeysSheet, LogsSheet, McpSheet,
    ModelSheet, PanelAction, PermissionsSheet, ProfileSheet, SessionsSheet, SkillsSheet,
    StatusSheet, TelemetrySheet,
};

/// The set of panels the CLI can have open, every one a sheet.
/// `ActivePanel::None` means the regular streaming view is shown.
#[derive(Debug)]
pub(crate) enum ActivePanel {
    None,
    Browser(BrowserSheet),
    Capabilities(CapabilitiesSheet),
    Status(StatusSheet),
    Context(ContextSheet),
    Keys(KeysSheet),
    Mcp(McpSheet),
    Model(ModelSheet),
    Permissions(PermissionsSheet),
    Profile(ProfileSheet),
    Session(SessionsSheet),
    Skills(SkillsSheet),
    Effort(EffortSheet),
    Logs(LogsSheet),
    Telemetry(TelemetrySheet),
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
            ActivePanel::None => "command",
            // `/profile` and `/skills` are routed before the builtin catalog.
            ActivePanel::Profile(_) => "profile",
            ActivePanel::Skills(_) => "skills",
            ActivePanel::Browser(_) => BuiltinHandler::Browser.command_name(),
            ActivePanel::Capabilities(_) => BuiltinHandler::Capabilities.command_name(),
            ActivePanel::Context(_) => BuiltinHandler::Context.command_name(),
            ActivePanel::Keys(_) => BuiltinHandler::Help.command_name(),
            ActivePanel::Status(_) => BuiltinHandler::Status.command_name(),
            ActivePanel::Mcp(_) => BuiltinHandler::Mcp.command_name(),
            ActivePanel::Model(_) => BuiltinHandler::Model.command_name(),
            ActivePanel::Permissions(_) => BuiltinHandler::Permissions.command_name(),
            ActivePanel::Session(_) => BuiltinHandler::Session.command_name(),
            ActivePanel::Effort(_) => BuiltinHandler::Thinking.command_name(),
            ActivePanel::Logs(_) => BuiltinHandler::Logger.command_name(),
            ActivePanel::Telemetry(_) => BuiltinHandler::Telemetry.command_name(),
        }
    }

    fn owner(&self) -> Option<&dyn SheetOwner> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::Status(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Keys(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Profile(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Effort(p) => Some(p),
            ActivePanel::Logs(p) => Some(p),
            ActivePanel::Telemetry(p) => Some(p),
        }
    }

    fn owner_mut(&mut self) -> Option<&mut dyn SheetOwner> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Browser(p) => Some(p),
            ActivePanel::Capabilities(p) => Some(p),
            ActivePanel::Status(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Keys(p) => Some(p),
            ActivePanel::Mcp(p) => Some(p),
            ActivePanel::Model(p) => Some(p),
            ActivePanel::Permissions(p) => Some(p),
            ActivePanel::Profile(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Effort(p) => Some(p),
            ActivePanel::Logs(p) => Some(p),
            ActivePanel::Telemetry(p) => Some(p),
        }
    }

    /// How many rows the open sheet wants in the dropdown chrome area below
    /// the input; 0 when none is open. The viewport sizer in
    /// `events::resize_viewport` adds this to the rest of the chrome, so an
    /// N-row sheet grows the inline viewport by N rows when opened and
    /// shrinks it back when closed.
    pub(crate) fn height(&self) -> u16 {
        self.owner().map_or(0, |owner| owner.sheet().height())
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect) {
        if let Some(owner) = self.owner() {
            owner.sheet().render(frame, area);
        }
    }

    /// The open sheet, as it shows now.
    #[cfg(test)]
    pub(crate) fn sheet(&self) -> Option<&super::sheet::Sheet> {
        self.owner().map(SheetOwner::sheet)
    }

    #[cfg(test)]
    pub(crate) fn sheet_mut(&mut self) -> Option<&mut super::sheet::Sheet> {
        self.owner_mut().map(SheetOwner::sheet_mut)
    }

    /// Read again what the open sheet's rows show (see
    /// [`SheetOwner::refresh`]): before the viewport is sized, before every
    /// frame is drawn and before every key.
    pub(crate) fn refresh(&mut self, cfg: &Config, global_cfg: &Config) {
        if let Some(owner) = self.owner_mut() {
            owner.refresh(cfg, global_cfg);
        }
    }

    /// What the open sheet answers to now; an empty sheet when none is open.
    pub(crate) fn keymap(&self) -> Keymap {
        self.owner()
            .map_or_else(|| Keymap::sheet(Vec::new()), |owner| owner.sheet().keymap())
    }

    /// Hand `key` to the open sheet. Its keymap is the gate: a key it does
    /// not bind (or type into its filter or field) never reaches the sheet,
    /// and `esc` on a list closes it here. While a field is edited or a
    /// sub-screen is open, the sheet binds `esc` itself: cancel the edit, or
    /// go back one level.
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
        self.owner_mut().map_or(PanelAction::None, |owner| {
            owner.handle_key(key, cfg, global_cfg, writer)
        })
    }

    /// Route a clipboard paste to the open sheet: into the field being
    /// edited, else its filter. Paste arrives on a separate event path from
    /// key presses (bracketed paste), so without this the text would fall
    /// through to the chat composer hidden behind the sheet. The caller
    /// forwards a paste here whenever a sheet is open, so it is also the
    /// swallow point.
    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(owner) = self.owner_mut() {
            owner.sheet_mut().paste(s);
        }
    }
}
