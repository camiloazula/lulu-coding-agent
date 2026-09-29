//! `/model` slash command.

use crate::app::App;
use crate::panels::{self, ActivePanel};

/// `/model` — open the model sheet: the two providers as tabs with their
/// models, where enter uses a model, `ctrl+e` edits the provider, and a
/// link opens the sampling settings of the model in use.
pub(crate) fn model(app: &mut App) {
    app.panel = ActivePanel::Model(panels::ModelSheet::new(&app.settings.config));
}
