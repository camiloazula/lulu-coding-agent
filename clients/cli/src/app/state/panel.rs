//! The open sheet, kept up to date with the session.

use std::sync::Arc;

use crate::app::App;
use crate::panels::{ActivePanel, SettingsContext};

impl App {
    /// What the settings sheet's pages are built from: the agent's handles,
    /// and the session's settings as they stand now.
    pub(crate) fn settings_context(&self) -> SettingsContext {
        let handles = &self.settings.capabilities;
        SettingsContext {
            registry: Arc::clone(&handles.registry),
            mcp: Arc::clone(&handles.mcp),
            browser: Arc::clone(&handles.browser),
            mode: self.permission_mode(),
            profile: self.profile(),
            effort_levels: self
                .settings
                .model
                .as_ref()
                .map(|model| agent::providers::effort_level_names(model.provider))
                .unwrap_or_default(),
            effort: self.thinking_level(),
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
