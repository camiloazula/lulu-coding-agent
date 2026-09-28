use std::sync::Arc;

use agent::Config;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use crate::keymap::Keymap;
use crate::{config_writer::ConfigWriter, runtime::terminal::Frame};

use super::PanelChrome;
use crate::panels::{
    BrowserPanel, CapabilitiesPanel, CapabilitySettingsPanel, LoggerPanel, McpPanel, ModelPanel,
    PanelAction, SkillsPanel, TelemetryPanel,
};

impl PanelChrome for BrowserPanel {
    fn height(&self) -> u16 {
        9
    }

    fn keymap(&self) -> Keymap {
        BrowserPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        BrowserPanel::render(self, frame, area, cfg);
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

    fn keymap(&self) -> Keymap {
        CapabilitiesPanel::keymap(self)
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

    fn keymap(&self) -> Keymap {
        CapabilitySettingsPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        CapabilitySettingsPanel::render(self, frame, area, cfg);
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

impl PanelChrome for McpPanel {
    fn height(&self) -> u16 {
        12
    }

    fn keymap(&self) -> Keymap {
        McpPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config, global_cfg: &Config) {
        McpPanel::render(self, frame, area, global_cfg);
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

    fn keymap(&self) -> Keymap {
        ModelPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        ModelPanel::render(self, frame, area, cfg);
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

impl PanelChrome for SkillsPanel {
    fn height(&self) -> u16 {
        12
    }

    fn keymap(&self) -> Keymap {
        SkillsPanel::keymap(self)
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

impl PanelChrome for LoggerPanel {
    fn height(&self) -> u16 {
        9
    }

    fn keymap(&self) -> Keymap {
        LoggerPanel::keymap(self)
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

    fn keymap(&self) -> Keymap {
        TelemetryPanel::keymap(self)
    }

    fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config, _global_cfg: &Config) {
        TelemetryPanel::render(self, frame, area, cfg);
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
