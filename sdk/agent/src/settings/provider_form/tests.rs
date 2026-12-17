use std::path::PathBuf;

use config::schema::WithheldKey;
use config::{Config, ProviderName};
use model::Engine;

use super::*;
use crate::credentials::SecretString;
use crate::settings::provider_ops::KeyJobEnd;

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

fn groq() -> Config {
    let mut cfg = Config::default();
    cfg.add_provider(
        name("Groq"),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            ..Default::default()
        },
    );
    cfg
}

fn no_env(_: &str) -> Option<String> {
    None
}

/// A project config that moved the address leaves the key unused, and the
/// field says so in the words every frontend uses.
#[test]
fn a_key_a_project_took_away_is_a_warning_with_its_reason() {
    let mut cfg = groq();
    let section = cfg.providers.get_mut(&name("Groq")).unwrap();
    section.key_withheld = Some(WithheldKey {
        file: PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url"],
        had_key: true,
    });
    cfg.set_resolved_key(&name("Groq"), Some(SecretString::from("sk-test")));
    let view = FormView::of_provider(&name("Groq"), &cfg, &no_env);
    let field = key_field(&view, &cfg, false);
    assert!(field.failing);
    assert!(
        field.detail.starts_with("Not used in this project: "),
        "{}",
        field.detail
    );
    assert!(field.detail.contains("changes the base_url"));
    let variable = variable_field(&view);
    assert!(variable.detail.contains("Not used in this project"));
}

#[test]
fn a_key_for_another_address_is_not_used_and_says_what_to_do() {
    let mut cfg = groq();
    cfg.held_keys
        .refused_keys
        .insert(name("Groq"), KeyRefusal::OtherAddress);
    let view = FormView::of_provider(&name("Groq"), &cfg, &no_env);
    let field = key_field(&view, &cfg, false);
    assert!(field.failing);
    assert_eq!(field.detail, refused_words(KeyRefusal::OtherAddress));
    assert_eq!(field.value, KeyValue::NotSet);
}

#[test]
fn a_key_being_written_says_saving_and_a_set_variable_says_where_it_comes_from() {
    let cfg = groq();
    let view = FormView::of_provider(&name("Groq"), &cfg, &no_env);
    assert_eq!(key_field(&view, &cfg, true).value, KeyValue::Saving);
    let field = variable_key_field("GROQ_KEY", false);
    assert_eq!(field.value, KeyValue::Words("from $GROQ_KEY".to_string()));
    let held = variable_key_field("GROQ_KEY", true);
    assert_eq!(
        held.value,
        KeyValue::Words("overridden by $GROQ_KEY".to_string())
    );
}

#[test]
fn a_new_provider_names_the_account_its_key_will_be_saved_as() {
    let draft = NewProvider {
        name: Some(name("Work")),
        ..NewProvider::default()
    };
    let view = FormView::of_draft(&draft);
    let field = key_field(&view, &Config::default(), false);
    assert!(field.detail.contains("provider:Work"), "{}", field.detail);
    assert!(!field.failing);
}

#[test]
fn a_variable_that_is_no_usable_name_is_ignored() {
    let draft = NewProvider {
        key_env: Some("PATH".to_string()),
        ..NewProvider::default()
    };
    let field = variable_field(&FormView::of_draft(&draft));
    assert!(field.failing);
    assert_eq!(field.shown.as_deref(), Some("PATH"));
}

#[test]
fn the_engine_picker_lists_auto_and_the_engines_of_the_protocol() {
    let options = engine_options(Some(BackendProtocol::OpenAi), EngineChoice::Auto);
    assert_eq!(options[0].label, AUTO);
    assert!(options[0].chosen);
    assert!(options.len() > 1);
    assert!(options
        .iter()
        .skip(1)
        .all(|option| option.choice.named().is_some()));
    assert_eq!(engine_options(None, EngineChoice::Auto).len(), 1);
}

#[test]
fn a_named_engine_with_no_address_is_flagged() {
    let draft = NewProvider {
        name: Some(name("Work")),
        engine: EngineChoice::Named(Engine::Ollama),
        ..NewProvider::default()
    };
    let (words, failing) = engine_field(&FormView::of_draft(&draft));
    assert!(failing, "{words}");
    let (_, failing) = engine_field(&FormView::of_draft(&NewProvider::default()));
    assert!(!failing);
}

// --- The form as a model --------------------------------------------------

use std::sync::Arc;

use crate::credentials::{read_provider_key, MemoryStore};
use crate::settings::config_writer::ConfigWriter;
use crate::settings::provider_ops::Next;

fn docs(cfg: Config) -> (Arc<Config>, Arc<Config>) {
    (Arc::new(cfg.clone()), Arc::new(cfg))
}

/// A key typed on a new provider's form goes to the keyring bound to the
/// address the provider is created with, and the provider appears.
#[test]
fn creating_a_provider_with_a_key_writes_the_key_then_the_section() {
    let (mut cfg, mut global) = docs(Config::default());
    let writer = ConfigWriter::test_sink();
    let mut form = Form::new_provider();
    for effect in [
        form.save_name("Groq", &mut cfg, &mut global, &writer),
        form.save_base_url(
            "https://api.groq.com/openai/v1",
            &mut cfg,
            &mut global,
            &writer,
        ),
        form.save_key("sk-groq-test", &cfg, &global),
    ] {
        assert!(matches!(effect, Effect::Nothing), "{effect:?}");
    }
    let (effect, outcome) = form.create(&mut cfg, &mut global, &writer);
    assert_eq!(outcome, FormEnd::Stay, "the keyring has not answered yet");
    let Effect::WriteKey(job) = effect else {
        panic!("a key is a write: {effect:?}");
    };
    assert!(form.saving);
    let store = MemoryStore::new();
    let (settled, next) = job.run_to_end(&store, &mut cfg, &mut global, &writer);
    assert!(settled.created && settled.saved);
    assert!(matches!(next, Next::Reload(_)), "{next:?}");
    assert_eq!(form.settle(&settled), FormEnd::Created(name("Groq")));
    assert!(!form.saving);
    assert!(global.providers.contains_key(&name("Groq")));
    // The entry is the one the next start finds, for the address it was
    // entered for.
    let entry = read_provider_key(&store, &name("Groq"))
        .unwrap()
        .expect("an entry")
        .expect("in the format lulu writes");
    assert_eq!(
        crate::credentials::ExposeSecret::expose_secret(entry.key()),
        "sk-groq-test"
    );
}

/// A provider whose address only the project sets takes no key from the
/// user's form: nothing is written, and the words say where to start.
#[test]
fn a_key_for_an_address_only_the_project_sets_is_refused() {
    let mut merged = groq();
    merged
        .providers
        .get_mut(&name("Groq"))
        .unwrap()
        .key_withheld = Some(WithheldKey {
        file: PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url"],
        had_key: false,
    });
    let mut own = Config::default();
    own.add_provider(
        name("Groq"),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("https://own.example/v1".to_string()),
            ..Default::default()
        },
    );
    let mut form = Form::edit(name("Groq"));
    let effect = form.save_key("sk-typed", &merged, &own);
    let Effect::Say(words) = effect else {
        panic!("{effect:?}")
    };
    assert!(
        words.starts_with("Set the Base URL here first: this provider's address comes from "),
        "{words}"
    );
    assert!(!form.saving);
}

#[test]
fn an_empty_key_keeps_the_saved_one_and_a_bad_name_is_refused() {
    let (mut cfg, mut global) = docs(groq());
    let writer = ConfigWriter::test_sink();
    let mut form = Form::edit(name("Groq"));
    assert!(matches!(
        form.save_key("  ", &cfg, &global),
        Effect::Nothing
    ));
    assert!(matches!(
        form.save_name("not a name!", &mut cfg, &mut global, &writer),
        Effect::Say(words) if words.starts_with("Provider name:")
    ));
    assert!(matches!(
        form.save_name("Groq", &mut cfg, &mut global, &writer),
        Effect::Nothing
    ));
    assert_eq!(form.title(), "Groq");
    assert_eq!(Form::new_provider().title(), "New provider");
}

#[test]
fn a_form_whose_provider_went_is_gone_and_a_key_variable_is_checked() {
    let (mut cfg, mut global) = docs(groq());
    let writer = ConfigWriter::test_sink();
    let mut form = Form::edit(name("Groq"));
    assert!(!form.gone(&cfg));
    assert!(form.gone(&Config::default()));
    let effect = form.save_key_env("PATH", &mut cfg, &mut global, &writer);
    assert!(matches!(effect, Effect::Say(words) if words.contains("system variable")));
    let effect = form.save_key_env("GROQ_KEY", &mut cfg, &mut global, &writer);
    assert!(matches!(effect, Effect::Reload), "{effect:?}");
    assert_eq!(
        cfg.providers[&name("Groq")].api_key_env.as_deref(),
        Some("GROQ_KEY")
    );
}

#[test]
fn a_settled_write_of_another_provider_changes_nothing_here() {
    let mut form = Form::edit(name("Groq"));
    form.saving = true;
    let other = KeyJobEnd::key_saved(name("Other"));
    assert_eq!(form.settle(&other), FormEnd::Stay);
    assert!(form.saving, "still waiting for its own write");
    let mine = KeyJobEnd::key_saved(name("Groq"));
    assert_eq!(form.settle(&mine), FormEnd::Stay);
    assert!(!form.saving);
}
