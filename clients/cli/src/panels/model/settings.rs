//! The model settings sub-screen of the model sheet: the sampling settings
//! (temperature, max tokens, top p, …) of one `provider:model`.
//!
//! The settings and their text are `agent::model_ops::settings`'s; this draws
//! one row each. The provider bakes them in when it is built, so each change
//! is saved and answers [`PanelAction::ReloadConfig`] to rebuild the bundle.

use std::sync::Arc;

use agent::config::{Config, ModelRef, AGENT_DEFAULT_TEMPERATURE};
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
/// rebuild the bundle when it changed.
pub(super) fn save(
    model: &ModelRef,
    row: &str,
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    if agent::model_ops::settings::save(model, row, text, cfg, global_cfg, writer) {
        PanelAction::ReloadConfig
    } else {
        PanelAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::sheet::RowKind;
    use agent::config::ModelSettings;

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

    /// A saved field is written under the model and rebuilds the bundle;
    /// an unparseable one changes nothing.
    #[test]
    fn saving_a_field_writes_the_models_settings() {
        let mut cfg = Arc::new(Config::default());
        let mut global = Arc::clone(&cfg);
        let writer = ConfigWriter::test_sink();
        let action = save(
            &model(),
            "Max tokens",
            " 4096 ",
            &mut cfg,
            &mut global,
            &writer,
        );
        assert!(matches!(action, PanelAction::ReloadConfig));
        assert_eq!(cfg.model_settings(&model()).max_tokens, Some(4096));
        assert_eq!(global.model_settings(&model()).max_tokens, Some(4096));

        let action = save(&model(), "Top k", "many", &mut cfg, &mut global, &writer);
        assert!(matches!(action, PanelAction::None));
        assert_eq!(cfg.model_settings(&model()).top_k, None);
        let action = save(&model(), "Nope", "1", &mut cfg, &mut global, &writer);
        assert!(matches!(action, PanelAction::None));
    }
}
