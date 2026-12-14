//! The model settings rows: not set or the default, and what a saved field writes and says.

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
