//! The model settings sub-screen of the model sheet: the sampling settings
//! (temperature, max tokens, top p, …) of one `provider:model`.
//!
//! The settings and their text are `agent::model_ops::settings`'s; this draws
//! one row each. The provider bakes them in when it is built, so each change
//! is saved and answers [`PanelAction::ReloadConfig`] to rebuild the bundle.

use std::sync::Arc;

use agent::config::{Config, ModelRef, AGENT_DEFAULT_TEMPERATURE};
use agent::model_ops::settings::{Entered, SamplingField};

use super::super::sheet::Row;
use super::super::PanelAction;
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

/// One value row per field, as `model`'s settings stand in `cfg`.
pub(super) fn rows(model: &ModelRef, cfg: &Config) -> Vec<Row> {
    let settings = cfg.model_settings(model);
    // Temperature is the one field lulu defaults: unset, it still sends
    // `AGENT_DEFAULT_TEMPERATURE`.
    let temperature = AGENT_DEFAULT_TEMPERATURE.to_string();
    SamplingField::ALL
        .into_iter()
        .map(|field| {
            let unset = if field == SamplingField::Temperature {
                Unset::Default(Some(&temperature))
            } else {
                Unset::NotSet
            };
            Row::value(
                field.label(),
                field.label(),
                field.stored(&settings).as_deref(),
                unset,
            )
            .detail(field.detail())
        })
        .collect()
}

/// Enter in the field of `row`: save `text` as `model`'s setting, and
/// rebuild the bundle when it changed. What a refusal, a limit saved and a
/// project's config that still wins say is `agent::present`'s, as the app says
/// it.
pub(super) fn save(
    model: &ModelRef,
    row: &str,
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    let cwd = std::env::current_dir().unwrap_or_default();
    let project = agent::model_ops::settings::project_settings(&cwd, model);
    let entered = Entered {
        model,
        label: row,
        text,
        project: &project,
    };
    save_over(&entered, cfg, global_cfg, writer)
}

/// [`save`], with `entered.project` what the project config of the folder
/// sets for the model.
pub(super) fn save_over(
    entered: &Entered<'_>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    use agent::model_ops::settings::SavedSampling;
    let saved = agent::model_ops::settings::save(entered, cfg, global_cfg, writer);
    let Entered {
        model,
        label: row,
        text,
        ..
    } = *entered;
    let Some(field) = SamplingField::of(row) else {
        return PanelAction::None;
    };
    match saved {
        SavedSampling::Nothing => PanelAction::None,
        SavedSampling::Refused(why) => {
            PanelAction::Message(agent::present::setting_refused(field, why))
        }
        SavedSampling::Written if field.is_limit() => PanelAction::ReloadConfigWithMessage(
            agent::present::limit_saved(field, &model.to_string(), text),
        ),
        SavedSampling::Written => PanelAction::ReloadConfig,
        SavedSampling::Overridden(project) => PanelAction::ReloadConfigWithMessage(
            agent::present::setting_overridden(field, &model.to_string(), &project),
        ),
    }
}

#[cfg(test)]
mod tests;
