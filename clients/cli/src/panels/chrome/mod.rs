use std::sync::Arc;

use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use crate::keymap::Keymap;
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
