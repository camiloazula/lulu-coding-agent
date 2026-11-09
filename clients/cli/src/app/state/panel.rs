//! The open sheet, kept up to date with the session.

use std::sync::Arc;

use crate::app::App;
use crate::panels::palette::{palette_command_entries, session_entries, setting_entries};
use crate::panels::{every_row, ActivePanel, PaletteSheet, SettingsContext};

impl App {
    /// Open the palette (`ctrl+k`, §9.13) on every command, settings row
    /// and skill, and `sessions`, the recent ones. The command list and the
    /// file picker close under it. `tab` completes a command into the input
    /// only while the input is empty: it never replaces what was typed.
    pub(crate) fn open_palette(&mut self, sessions: &[agent::capabilities_core::SessionMeta]) {
        self.close_lists();
        let commands = crate::slash::palette(self);
        let completes = self.composer.input_buf.is_empty() && self.composer.attachments.is_empty();
        let settings = every_row(
            &self.settings_context(),
            &self.settings.config,
            &self.settings.global_config,
        );
        let mut entries = palette_command_entries(&commands, completes);
        entries.extend(setting_entries(settings));
        entries.extend(session_entries(sessions, chrono::Utc::now()));
        self.panel = ActivePanel::Palette(PaletteSheet::new(entries));
    }
    /// What the settings sheet's pages are built from: the agent's handles,
    /// and the session's settings as they stand now.
    pub(crate) fn settings_context(&self) -> SettingsContext {
        let handles = &self.settings.capabilities;
        SettingsContext {
            registry: Arc::clone(&handles.registry),
            mcp: Arc::clone(&handles.mcp),
            mode: self.permission_mode(),
            profile: self.profile(),
            effort_levels: self
                .settings
                .model
                .as_ref()
                .map(|model| agent::effort_levels_for(&self.settings.config, model))
                .unwrap_or_default(),
            effort_unavailable: self
                .settings
                .model
                .as_ref()
                .and_then(|model| agent::effort_unavailable(&self.settings.config, model)),
            effort: self.effort_level(),
            thinking: self.thinking_state(),
            workspace_dirs: Arc::clone(&self.settings.workspace_dirs),
            keys: Some(self.settings.config_writer.server_keys().clone()),
        }
    }

    /// Bring the open sheet up to date before the viewport is sized, before
    /// every frame and before every key: the settings sheet takes the
    /// session's settings as they are now (a model chosen on its Model tab
    /// changes the Effort tab's levels), then the sheet reads its rows again
    /// (see [`crate::panels::sheet::SheetOwner::refresh`]).
    pub(crate) fn refresh_panel(&mut self) {
        if matches!(self.panel, ActivePanel::Settings(_)) {
            let context = self.settings_context();
            if let ActivePanel::Settings(settings) = &mut self.panel {
                settings.set_context(context, &self.settings.config, &self.settings.global_config);
            }
        }
        self.panel
            .refresh(&self.settings.config, &self.settings.global_config);
    }
}
