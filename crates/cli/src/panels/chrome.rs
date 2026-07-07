use std::sync::Arc;

use config::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use crate::{config_writer::ConfigWriter, runtime::terminal::Frame};

use super::{
    BrowserPanel, CapabilitiesPanel, CapabilitySettingsPanel, ContextPanel, LoggerPanel, McpPanel,
    ModelPanel, PanelAction, PermissionsPanel, SessionPanel, SkillsPanel, TelemetryPanel,
    ThinkingPanel,
};

pub(super) trait PanelChrome {
    fn height(&self) -> u16;
    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, global_cfg: &Config);
    fn is_editing(&self) -> bool {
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

impl PanelChrome for BrowserPanel {
    fn height(&self) -> u16 {
        9
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        BrowserPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        BrowserPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        BrowserPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        BrowserPanel::paste(self, s);
    }
}

impl PanelChrome for CapabilitiesPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        CapabilitiesPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        CapabilitiesPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for CapabilitySettingsPanel {
    fn height(&self) -> u16 {
        5
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        CapabilitySettingsPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        CapabilitySettingsPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        CapabilitySettingsPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        CapabilitySettingsPanel::paste(self, s);
    }
}

impl PanelChrome for ContextPanel {
    fn height(&self) -> u16 {
        11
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

impl PanelChrome for McpPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config, global_cfg: &Config) {
        McpPanel::render(self, frame, area, global_cfg);
    }

    fn is_editing(&self) -> bool {
        McpPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        McpPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        McpPanel::paste(self, s);
    }
}

impl PanelChrome for ModelPanel {
    fn height(&self) -> u16 {
        14
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ModelPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        ModelPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        ModelPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        ModelPanel::paste(self, s);
    }
}

impl PanelChrome for PermissionsPanel {
    fn height(&self) -> u16 {
        6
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

impl PanelChrome for SessionPanel {
    fn height(&self) -> u16 {
        12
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

impl PanelChrome for SkillsPanel {
    fn height(&self) -> u16 {
        12
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        SkillsPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        SkillsPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for ThinkingPanel {
    fn height(&self) -> u16 {
        8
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

impl PanelChrome for LoggerPanel {
    fn height(&self) -> u16 {
        9
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        LoggerPanel::render(self, frame, area, cfg);
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        LoggerPanel::handle_key(self, key, cfg, global_cfg, writer)
    }
}

impl PanelChrome for TelemetryPanel {
    fn height(&self) -> u16 {
        7
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        TelemetryPanel::render(self, frame, area, cfg);
    }

    fn is_editing(&self) -> bool {
        TelemetryPanel::is_editing(self)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        TelemetryPanel::handle_key(self, key, cfg, global_cfg, writer)
    }

    fn paste(&mut self, s: &str) {
        TelemetryPanel::paste(self, s);
    }
}
