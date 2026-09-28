use std::sync::Arc;

use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use crate::keymap::Keymap;
use crate::panels::sheet::SheetOwner;
use crate::panels::PanelAction;
use crate::{config_writer::ConfigWriter, runtime::terminal::Frame};

mod configuration;
mod standard;

pub(super) trait PanelChrome {
    fn height(&self) -> u16;
    /// What the panel answers to in its current state: its hint row is drawn
    /// from this, and `ActivePanel` passes it no other key.
    fn keymap(&self) -> Keymap;
    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config);
    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction;
    fn paste(&mut self, _s: &str) {}
}

/// A panel on the sheet is the sheet, but for the answers to its events.
impl<T: SheetOwner> PanelChrome for T {
    fn height(&self) -> u16 {
        self.sheet().height()
    }

    fn keymap(&self) -> Keymap {
        self.sheet().keymap()
    }

    fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config, _global_cfg: &Config) {
        self.sheet().render(frame, area);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let event = self.sheet_mut().handle_key(key);
        self.answer(event, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        self.sheet_mut().paste(s);
    }
}
