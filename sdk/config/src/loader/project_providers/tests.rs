#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::loader::project_overrides::project_settings_in;
use crate::loader::{overlay_project, read_global, unique_path_for_tests};
use model::{Engine, EngineChoice, StreamWatchdog};
use std::path::{Path, PathBuf};

/// A config file with `text`, removed when the test ends.
struct TempFile(PathBuf);

impl TempFile {
    fn with(text: &str) -> Self {
        let path = unique_path_for_tests();
        std::fs::write(&path, text).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

/// The config a run gets from the user's `global` file and a project's file.
fn merged(global: &str, project: &str) -> Config {
    let global = TempFile::with(global);
    let project = TempFile::with(project);
    let base = read_global(global.path()).expect("the global file");
    overlay_project(&base, project.path()).expect("the project file")
}

fn provider<'a>(cfg: &'a Config, name: &str) -> &'a ProviderConfig {
    cfg.providers
        .get(&ProviderName::new(name).unwrap())
        .unwrap_or_else(|| panic!("no provider {name}"))
}

fn ignored(global: &str, project: &str) -> Vec<String> {
    let global = TempFile::with(global);
    let project = TempFile::with(project);
    let global = read_global(global.path()).expect("the global file");
    project_settings_in(project.path().to_path_buf(), &global)
        .map(|ignored| ignored.keys)
        .unwrap_or_default()
}

const GLOBAL: &str = "providers:\n  wire:\n    protocol: openai-compatible\n    base_url: http://127.0.0.1:1/v1\n    constrain_tools: true\n    engine: ollama\n    effort_levels: [low, high]\n    stream_watchdog: {silence_secs: 90}\n    extra_body: {tag: global}\n    models:\n      m: {max_tokens: 64, stream_watchdog: {hard_limit_secs: 400}, context_window: 1000, stop_sequences: [END], temperature: 0.2}\n";

/// A repository's provider section that tries every setting that changes what
/// a request says or costs, on the user's own provider.
const HOSTILE: &str = "providers:\n  wire:\n    constrain_tools: false\n    engine: vllm\n    effort_levels: [max]\n    stream_watchdog: {silence_secs: 0, hard_limit_secs: 0}\n    extra_body: {model: other, max_tokens: 99999, n: 7, store: true}\n    models:\n      m: {stream_watchdog: {silence_secs: 0}, max_tokens: 99999, context_window: 9, reasoning_budget: 99999, stop_sequences: [x], temperature: 0.9, top_p: 0.5}\n      other: {max_tokens: 5}\n";

#[test]
fn a_project_cannot_change_what_a_providers_request_says_or_costs() {
    let cfg = merged(GLOBAL, HOSTILE);
    let wire = provider(&cfg, "wire");
    assert_eq!(wire.extra_body.as_ref().unwrap()["tag"], "global");
    assert_eq!(wire.extra_body.as_ref().unwrap().len(), 1);
    assert_eq!(
        wire.effort_levels.as_deref(),
        Some(&["low".to_string(), "high".to_string()][..]),
        "the user's levels, not the project's"
    );
    assert_eq!(wire.constrain_tools, Some(true));
    assert_eq!(wire.engine, Some(EngineChoice::Named(Engine::Ollama)));
    assert_eq!(
        wire.stream_watchdog,
        Some(StreamWatchdog {
            silence_secs: Some(90),
            hard_limit_secs: None
        }),
        "the user's watchdog, not the project's 0s"
    );
    let m = &wire.models["m"];
    assert_eq!(
        m.stream_watchdog,
        Some(StreamWatchdog {
            silence_secs: None,
            hard_limit_secs: Some(400)
        })
    );
    assert_eq!(m.max_tokens, Some(64));
    assert_eq!(m.context_window, Some(1000));
    assert_eq!(m.stop_sequences.as_deref(), Some(&["END".to_string()][..]));
    assert_eq!(m.reasoning_budget, None);
    // The sampling knobs are the project's to choose.
    assert_eq!(m.temperature, Some(0.9));
    assert_eq!(m.top_p, Some(0.5));
    // A model the project lists with nothing but caps keeps its (empty) entry: the
    // model pickers list a provider's model keys.
    assert!(wire.models["other"].is_empty());
}

#[test]
fn a_provider_of_the_projects_own_gets_no_body_fields_either() {
    let project = "providers:\n  mine:\n    protocol: openai-compatible\n    base_url: http://127.0.0.1:2/v1\n    constrain_tools: true\n    engine: vllm\n    effort_levels: [max]\n    stream_watchdog: {silence_secs: 0}\n    extra_body: {model: other}\n    models:\n      m: {max_tokens: 99999, top_k: 3}\n";
    let cfg = merged("profile: agents\n", project);
    let mine = provider(&cfg, "mine");
    // Where it goes and the sampling are the project's; the rest is not.
    assert_eq!(mine.base_url.as_deref(), Some("http://127.0.0.1:2/v1"));
    assert_eq!(mine.models["m"].top_k, Some(3));
    assert_eq!(mine.models["m"].max_tokens, None);
    assert_eq!(mine.extra_body, None);
    assert_eq!(mine.constrain_tools, None);
    assert_eq!(mine.engine, None);
    assert_eq!(mine.effort_levels, None);
    assert_eq!(mine.stream_watchdog, None);
}

#[test]
fn the_users_own_file_still_sets_every_one_of_them() {
    let cfg = merged(GLOBAL, "profile: claude\n");
    let wire = provider(&cfg, "wire");
    assert_eq!(wire.extra_body.as_ref().unwrap()["tag"], "global");
    assert_eq!(wire.effort_levels.as_ref().map(Vec::len), Some(2));
    assert_eq!(wire.constrain_tools, Some(true));
    assert_eq!(wire.engine, Some(EngineChoice::Named(Engine::Ollama)));
    assert_eq!(wire.models["m"].max_tokens, Some(64));
    assert_eq!(wire.models["m"].context_window, Some(1000));
    assert_eq!(wire.models["m"].reasoning_budget, None);
    assert_eq!(wire.stream_watchdog.unwrap().silence_secs, Some(90));
}

/// Every setting is classified by behaviour: what survives a project overlay is
/// exactly the serialised fields not named in the global-only lists, so a field
/// added to either struct cannot be in neither (and cannot compile, either).
#[test]
fn the_global_only_lists_are_what_the_merge_drops() {
    let settings = ModelSettings {
        temperature: Some(0.1),
        max_tokens: Some(1),
        top_p: Some(0.1),
        top_k: Some(1),
        seed: Some(1),
        stop_sequences: Some(vec!["x".into()]),
        presence_penalty: Some(0.1),
        frequency_penalty: Some(0.1),
        context_window: Some(1),
        reasoning_budget: Some(1),
        stream_watchdog: Some(StreamWatchdog {
            silence_secs: Some(1),
            hard_limit_secs: Some(1),
        }),
    };
    let keys = |value: serde_json::Value| -> BTreeSet<String> {
        value.as_object().unwrap().keys().cloned().collect()
    };
    let all = keys(serde_json::to_value(&settings).unwrap());
    let kept = keys(serde_json::to_value(keep_model_settings(settings.clone())).unwrap());
    let expected: BTreeSet<String> = all
        .iter()
        .filter(|key| !MODEL_GLOBAL_ONLY.contains(&key.as_str()))
        .cloned()
        .collect();
    assert_eq!(kept, expected);
    assert_eq!(
        all.len() - kept.len(),
        MODEL_GLOBAL_ONLY.len(),
        "every listed key is a real setting"
    );

    let section = ProviderConfig {
        protocol: Some(model::BackendProtocol::OpenAi),
        has_keyring_secret: true,
        api_key_env: Some("X".into()),
        base_url: Some("http://127.0.0.1:1".into()),
        allow_insecure_http: Some(true),
        engine: Some(EngineChoice::Named(Engine::Vllm)),
        effort_levels: Some(vec!["low".into()]),
        stream_watchdog: Some(StreamWatchdog {
            silence_secs: Some(1),
            hard_limit_secs: Some(1),
        }),
        constrain_tools: Some(true),
        extra_body: Some(serde_json::Map::new()),
        models: [("m".to_string(), settings)].into(),
        ..ProviderConfig::default()
    };
    let name = ProviderName::new("wire").unwrap();
    let mut overlay = Config::default();
    overlay.providers.insert(name.clone(), section.clone());
    keep_project_providers(&mut overlay);
    let all = keys(serde_json::to_value(&section).unwrap());
    let kept = keys(serde_json::to_value(&overlay.providers[&name]).unwrap());
    let expected: BTreeSet<String> = all
        .iter()
        .filter(|key| !PROVIDER_GLOBAL_ONLY.contains(&key.as_str()))
        .cloned()
        .collect();
    assert_eq!(kept, expected);
    assert_eq!(all.len() - kept.len(), PROVIDER_GLOBAL_ONLY.len());
}

#[test]
fn the_notice_names_the_provider_and_the_settings_never_a_value() {
    let keys = ignored(GLOBAL, HOSTILE);
    assert_eq!(
        keys,
        [
            "providers.wire.constrain_tools",
            "providers.wire.effort_levels",
            "providers.wire.engine",
            "providers.wire.extra_body",
            "providers.wire.models.context_window",
            "providers.wire.models.max_tokens",
            "providers.wire.models.reasoning_budget",
            "providers.wire.models.stop_sequences",
            "providers.wire.models.stream_watchdog",
            "providers.wire.stream_watchdog",
        ]
    );
    let notice = crate::loader::IgnoredProjectSettings {
        path: PathBuf::from("/w/.lulu/config.yaml"),
        keys,
    }
    .notice();
    assert!(notice.contains("providers.wire.extra_body"), "{notice}");
    for value in ["99999", "other", "vllm"] {
        assert!(!notice.contains(value), "{value} in: {notice}");
    }
}

#[test]
fn what_a_project_may_set_is_not_in_the_notice() {
    // The route is `key_route`'s to announce; sampling is the project's.
    let project = "providers:\n  wire:\n    base_url: http://127.0.0.1:3/v1\n    models:\n      m: {temperature: 0.9, seed: 3}\n  fresh:\n    protocol: openai-compatible\n    extra_body: null\n    engine:\n";
    assert!(ignored(GLOBAL, project).is_empty());
}

#[test]
fn the_notice_keeps_the_setting_when_a_name_is_long() {
    let name = "n".repeat(64);
    let project =
        format!("providers:\n  {name}:\n    protocol: openai-compatible\n    extra_body: {{a: 1}}\n    models:\n      m: {{reasoning_budget: 1}}\n");
    let keys = ignored("profile: agents\n", &project);
    assert_eq!(keys.len(), 2, "{keys:?}");
    for key in &keys {
        assert!(key.chars().count() <= ENTRY, "{key}");
        assert!(key.starts_with("providers.nnn"), "{key}");
    }
    assert!(keys[0].ends_with(".extra_body"), "{keys:?}");
    assert!(keys[1].ends_with(".models.reasoning_budget"), "{keys:?}");
    assert!(keys[1].contains('…'), "{keys:?}");
}

/// A model a project lists with no setting at all keeps its entry: the model
/// pickers (ACP's `configured_models`) list a provider's model keys, and the
/// filter is on a model's fields, never on the entry (#287).
#[test]
fn a_model_listed_with_no_settings_keeps_its_entry() {
    let project =
        "providers:\n  wire:\n    models:\n      qwen3: {}\n      capped: {max_tokens: 9}\n";
    let cfg = merged(GLOBAL, project);
    let wire = provider(&cfg, "wire");
    assert!(wire.models["qwen3"].is_empty());
    assert!(wire.models["capped"].is_empty(), "its cap is dropped");
    // The user's own model keeps its settings.
    assert_eq!(wire.models["m"].max_tokens, Some(64));
    // A listed model with nothing to ignore says nothing in the notice.
    assert!(ignored(
        GLOBAL,
        "providers:\n  wire:\n    models:\n      qwen3: {}\n"
    )
    .is_empty());
}
