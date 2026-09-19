//! `/model` slash command.

use crate::app::App;
use crate::panels::{self, ActivePanel};

/// `/model` — open the unified model surface: the two providers with their
/// models, where space activates a model and enter drills into a model's
/// sampling settings or a provider's api-key / base-URL editor.
pub(crate) fn model(app: &mut App) {
    app.panel = ActivePanel::Model(panels::ModelPanel::new(&app.settings.config));
}
