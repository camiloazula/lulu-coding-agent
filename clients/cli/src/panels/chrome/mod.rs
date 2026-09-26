use std::sync::Arc;

use config::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use crate::panels::PanelAction;
use crate::{config_writer::ConfigWriter, runtime::terminal::Frame};

mod configuration;
mod standard;

pub(super) trait PanelChrome {
    fn height(&self) -> u16;
    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config);
    fn is_editing(&self) -> bool {
        false
    }
    fn captures_left_key(&self) -> bool {
        false
    }
    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction;
    fn paste(&mut self, _s: &str) {}
}
