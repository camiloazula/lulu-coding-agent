use std::sync::Arc;

use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use crate::keymap::Keymap;
use crate::{config_writer::ConfigWriter, runtime::terminal::Frame};

use super::PanelChrome;
use crate::panels::{
    CommandResultPanel, ContextPanel, HelpPanel, PanelAction, PermissionsPanel, ProfilePanel,
    SessionPanel, ThinkingPanel,
};

impl PanelChrome for CommandResultPanel {
    fn height(&self) -> u16 {
        14
    }

    fn keymap(&self) -> Keymap {
        CommandResultPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        CommandResultPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        CommandResultPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for ContextPanel {
    fn height(&self) -> u16 {
        11
    }

    fn keymap(&self) -> Keymap {
        ContextPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ContextPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        ContextPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for HelpPanel {
    fn height(&self) -> u16 {
        14
    }

    fn keymap(&self) -> Keymap {
        HelpPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config) {
        HelpPanel::render(self, frame, area, cfg, global_cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        HelpPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for PermissionsPanel {
    fn height(&self) -> u16 {
        6
    }

    fn keymap(&self) -> Keymap {
        PermissionsPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        PermissionsPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        PermissionsPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for ProfilePanel {
    fn height(&self) -> u16 {
        8
    }

    fn keymap(&self) -> Keymap {
        ProfilePanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ProfilePanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        ProfilePanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for SessionPanel {
    fn height(&self) -> u16 {
        12
    }

    fn keymap(&self) -> Keymap {
        SessionPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        SessionPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        SessionPanel::handle_key(self, key, cfg)
    }
}

impl PanelChrome for ThinkingPanel {
    fn height(&self) -> u16 {
        8
    }

    fn keymap(&self) -> Keymap {
        ThinkingPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ThinkingPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        ThinkingPanel::handle_key(self, key, cfg)
    }
}
