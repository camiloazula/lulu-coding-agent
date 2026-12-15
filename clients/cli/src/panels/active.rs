use std::sync::Arc;

use crate::keymap::{Action, Keymap};
use crate::runtime::terminal::Frame;
use agent::config_writer::ConfigWriter;
use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use super::providers::KeyJobEnd;
use super::sheet::SheetOwner;
use super::{
    ContextSheet, KeysSheet, PaletteSheet, PanelAction, PluginsSheet, SessionsSheet, SettingsSheet,
    SettingsTab, SkillsSheet, StatusSheet,
};

/// The set of panels the CLI can have open, every one a sheet.
/// `ActivePanel::None` means the regular streaming view is shown.
#[derive(Debug)]
pub(crate) enum ActivePanel {
    None,
    /// `/settings`, and every command that opens one of its tabs.
    Settings(Box<SettingsSheet>),
    Status(StatusSheet),
    Context(ContextSheet),
    Keys(KeysSheet),
    Session(SessionsSheet),
    Skills(SkillsSheet),
    Plugins(PluginsSheet),
    /// The `ctrl+k` palette (§9.13).
    Palette(PaletteSheet),
}

impl ActivePanel {
    pub(crate) fn is_open(&self) -> bool {
        !matches!(self, ActivePanel::None)
    }

    /// The settings tab shown, when the settings sheet is open.
    pub(crate) fn settings_tab(&self) -> Option<SettingsTab> {
        match self {
            ActivePanel::Settings(settings) => Some(settings.tab()),
            _ => None,
        }
    }

    /// The settings sheet opened on `page`, as a test builds it.
    #[cfg(test)]
    pub(crate) fn settings(page: impl Into<super::Page>) -> Self {
        ActivePanel::Settings(Box::new(SettingsSheet::with_page(
            super::SettingsContext::for_test(),
            page.into(),
        )))
    }

    /// The settings sheet's page, when it is open.
    #[cfg(test)]
    pub(crate) fn page(&self) -> Option<&super::Page> {
        match self {
            ActivePanel::Settings(settings) => Some(settings.page()),
            _ => None,
        }
    }

    /// Whether the MCP server list (or a server's form) is open.
    pub(crate) fn edits_mcp(&self) -> bool {
        matches!(self, ActivePanel::Settings(settings) if settings.edits_mcp())
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn owner(&self) -> Option<&dyn SheetOwner> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Settings(p) => Some(&**p),
            ActivePanel::Status(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Keys(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Plugins(p) => Some(p),
            ActivePanel::Palette(p) => Some(p),
        }
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn owner_mut(&mut self) -> Option<&mut dyn SheetOwner> {
        match self {
            ActivePanel::None => None,
            ActivePanel::Settings(p) => Some(&mut **p),
            ActivePanel::Status(p) => Some(p),
            ActivePanel::Context(p) => Some(p),
            ActivePanel::Keys(p) => Some(p),
            ActivePanel::Session(p) => Some(p),
            ActivePanel::Skills(p) => Some(p),
            ActivePanel::Plugins(p) => Some(p),
            ActivePanel::Palette(p) => Some(p),
        }
    }

    /// How many rows the open sheet wants in the dropdown chrome area below
    /// the input; 0 when none is open. The viewport sizer in
    /// `events::resize_viewport` adds this to the rest of the chrome, so an
    /// N-row sheet grows the inline viewport by N rows when opened and
    /// shrinks it back when closed. On a screen of `screen_rows` the sheet
    /// takes its share of it ([`super::sheet::Sheet::height_on`]).
    pub(crate) fn height(&self, screen_rows: Option<u16>) -> u16 {
        self.owner()
            .map_or(0, |owner| owner.sheet().height_on(screen_rows))
    }

    /// The rows the open sheet keeps on a screen of `screen_rows` before the
    /// rest of the live area gives up its own
    /// ([`super::sheet::Sheet::least_height_on`]); 0 when none is open.
    pub(crate) fn least_height(&self, screen_rows: Option<u16>) -> u16 {
        self.owner()
            .map_or(0, |owner| owner.sheet().least_height_on(screen_rows))
    }

    /// Draw the open sheet into `area`; its border is `hint` while it
    /// `has_keyboard`, else `line` (a question above has it).
    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, has_keyboard: bool) {
        if let Some(owner) = self.owner() {
            owner.sheet().render(frame, area, has_keyboard);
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

    /// A key write a form started ended as `settled` says (see
    /// [`SheetOwner::key_write_settled`]); a form that is gone has nothing to
    /// update.
    pub(crate) fn key_write_settled(&mut self, settled: &KeyJobEnd, cfg: &Config) {
        if let Some(owner) = self.owner_mut() {
            owner.key_write_settled(settled, cfg);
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(owner) = self.owner_mut() {
            owner.sheet_mut().paste(s);
        }
    }
}
