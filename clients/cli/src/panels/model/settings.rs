//! The model settings sub-screen of the model sheet: the sampling settings
//! (temperature, max tokens, top p, …) of one `provider:model`.
//!
//! The settings and their text are `agent::model_ops::settings`'s; this draws
//! one row each. The provider bakes them in when it is built, so each change
//! is saved and answers [`PanelAction::ReloadConfig`] to rebuild the bundle.

use std::sync::Arc;

use agent::config::{Config, ModelRef, ModelSettings, AGENT_DEFAULT_TEMPERATURE};
use agent::model_ops::settings::Field;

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
    Field::ALL
        .into_iter()
        .map(|field| {
            let unset = if field == Field::Temperature {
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
    save_over(model, row, text, &project, cfg, global_cfg, writer)
}

/// [`save`], with `project` what the project config of the folder sets for
/// the model.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub(super) fn save_over(
    model: &ModelRef,
    row: &str,
    text: &str,
    project: &ModelSettings,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    use agent::model_ops::settings::Saved;
    let saved =
        agent::model_ops::settings::save(model, row, text, project, cfg, global_cfg, writer);
    let Some(field) = Field::of(row) else {
        return PanelAction::None;
    };
    match saved {
        Saved::Nothing => PanelAction::None,
        Saved::Refused(why) => PanelAction::Message(agent::present::setting_refused(field, why)),
        Saved::Written if field.is_limit() => PanelAction::ReloadConfigWithMessage(
            agent::present::limit_saved(field, &model.to_string(), text),
        ),
        Saved::Written => PanelAction::ReloadConfig,
        Saved::Overridden(project) => PanelAction::ReloadConfigWithMessage(
            agent::present::setting_overridden(field, &model.to_string(), &project),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::sheet::RowKind;
    use agent::model_ops::settings::Refusal;

    fn model() -> ModelRef {
        ModelRef::new(agent::config::ProviderName::openai(), "m")
    }

    /// Unset fields say `not set`, temperature its default (the default is
    /// not the field's text: editing starts empty); labels are sentence case.
    #[test]
    fn the_rows_say_not_set_or_the_default_and_edit_the_stored_value() {
        let value = |rows: &[Row], field: Field| {
            rows.iter()
                .find(|row| row.id == field.label())
                .map(|row| row.kind.clone())
                .unwrap()
        };
        let mut cfg = Config::default();
        let rows_now = rows(&model(), &cfg);
        assert_eq!(rows_now.len(), Field::ALL.len());
        assert_eq!(
            value(&rows_now, Field::MaxTokens),
            RowKind::Value {
                value: None,
                unset: "not set".to_string()
            }
        );
        assert_eq!(
            value(&rows_now, Field::Temperature),
            RowKind::Value {
                value: None,
                unset: "0.2  default".to_string()
            }
        );
        cfg.set_model_settings(
            &model(),
            ModelSettings {
                temperature: Some(0.7),
                ..ModelSettings::default()
            },
        );
        assert!(matches!(
            value(&rows(&model(), &cfg), Field::Temperature),
            RowKind::Value { value: Some(value), .. } if value == "0.7"
        ));
        for field in Field::ALL {
            assert!(crate::format::is_label(field.label()), "{field:?}");
        }
    }

    /// A saved field is written under the model and rebuilds the bundle,
    /// saying what the app says; a refused value, a value no one would use
    /// and a project that still wins say why in the same words.
    #[test]
    fn saving_a_field_writes_the_models_settings_and_says_what_happened() {
        let mut cfg = Arc::new(Config::default());
        let mut global = Arc::clone(&cfg);
        let writer = ConfigWriter::test_sink();
        let none = ModelSettings::default();
        let mut go = |row: &str, text: &str, project: &ModelSettings| {
            save_over(&model(), row, text, project, &mut cfg, &mut global, &writer)
        };
        let action = go("Reply room", " 4096 ", &none);
        assert!(
            matches!(&action, PanelAction::ReloadConfigWithMessage(words)
                if *words == agent::present::limit_saved(Field::MaxTokens, "openai:m", " 4096 ")),
            "{action:?}"
        );
        // Temperature has no tokens to speak of: the bundle reloads, silently.
        assert!(matches!(
            go("Temperature", "0.5", &none),
            PanelAction::ReloadConfig
        ));

        let action = go("Top k", "many", &none);
        assert!(
            matches!(&action, PanelAction::Message(words)
                if *words == agent::present::setting_refused(Field::TopK, Refusal::NotANumber)),
            "{action:?}"
        );
        let action = go("Reply room", "0", &none);
        assert!(
            matches!(&action, PanelAction::Message(words)
                if *words == agent::present::setting_refused(Field::MaxTokens, Refusal::Zero)),
            "{action:?}"
        );
        let hot = ModelSettings {
            temperature: Some(0.9),
            ..ModelSettings::default()
        };
        let action = go("Temperature", "0.1", &hot);
        assert!(
            matches!(&action, PanelAction::ReloadConfigWithMessage(words)
                if *words == agent::present::setting_overridden(Field::Temperature, "openai:m", "0.9")),
            "{action:?}"
        );
        assert!(matches!(go("Nope", "1", &none), PanelAction::None));
        drop(go);
        assert_eq!(cfg.model_settings(&model()).max_tokens, Some(4096));
        assert_eq!(global.model_settings(&model()).max_tokens, Some(4096));
        assert_eq!(cfg.model_settings(&model()).top_k, None);
        assert_eq!(global.model_settings(&model()).temperature, Some(0.1));
    }
}
