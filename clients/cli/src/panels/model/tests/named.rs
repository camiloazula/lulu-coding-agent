//! Model tab tests of named providers: their groups, many of them, odd names, a deleted one.

use super::*;

fn with_named_providers() -> Config {
    let mut cfg = Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    for (name, protocol, base_url) in [
        (
            "Local Ollama",
            BackendProtocol::OpenAi,
            "http://127.0.0.1:11434/v1",
        ),
        (
            "Work Claude",
            BackendProtocol::Anthropic,
            "https://claude.example",
        ),
    ] {
        cfg.providers.insert(
            ProviderName::new(name).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(protocol),
                base_url: Some(base_url.to_string()),
                ..Default::default()
            },
        );
    }
    cfg
}

/// A custom provider is a group named after it, and what its details offer
/// follows its PROTOCOL, never its name: strict tool calls only on an
/// OpenAI-compatible one, and only the engines that speak its protocol.
#[test]
fn a_named_provider_is_a_group_and_its_rows_follow_its_protocol() {
    let cfg = with_named_providers();
    let ollama = ProviderName::new("Local Ollama").unwrap();
    let claude = ProviderName::new("Work Claude").unwrap();
    let sheet = ModelSheet::with_loaded_models(
        &cfg,
        &[
            (ollama.clone(), vec!["qwen3:latest".to_string()]),
            (claude.clone(), vec!["claude-x".to_string()]),
        ],
    );
    let rows = sheet.sheet().rows();
    let groups: Vec<&str> = rows.iter().filter_map(|row| row.group.as_deref()).collect();
    for name in ["Local Ollama", "Work Claude", "anthropic", "openai"] {
        assert!(groups.contains(&name), "{name} is not a group: {groups:?}");
    }
    assert!(
        rows.iter()
            .any(|row| row.id == "model:Local Ollama:qwen3:latest"),
        "a model row's id carries the provider's name"
    );

    let labels = |provider: &ProviderName| -> Vec<String> {
        form::engine_rows(cfg.protocol_of(provider), cfg.provider_engine(provider))
            .into_iter()
            .map(|row| row.label)
            .collect()
    };
    assert_eq!(labels(&ollama), labels(&ProviderName::openai()));
    assert_eq!(labels(&claude), labels(&ProviderName::anthropic()));
    let row_ids = |provider: &ProviderName| -> Vec<String> {
        form::rows_for(provider, &cfg)
            .into_iter()
            .map(|row| row.id)
            .collect()
    };
    assert!(row_ids(&ollama).contains(&STRICT_TOOLS.to_string()));
    assert!(!row_ids(&claude).contains(&STRICT_TOOLS.to_string()));
}

/// A provider only the project file declares is edited by writing a section
/// into the GLOBAL doc: it takes its protocol along, so the doc still loads
/// and later saves are not refused.
#[tokio::test]
async fn editing_a_project_only_provider_keeps_the_global_doc_loadable() {
    let merged = with_named_providers();
    let mut cfg = Arc::new(merged);
    let mut global = Arc::new(Config::default());
    let writer = ConfigWriter::test_sink();
    let ollama = ProviderName::new("Local Ollama").unwrap();
    let mut local = ProviderForm::edit(ollama.clone(), &cfg);
    local.answer(
        SheetEvent::Save {
            row: BASE_URL.to_string(),
            value: "http://127.0.0.1:9/v1".to_string(),
        },
        &mut cfg,
        &mut global,
        &writer,
    );
    assert_eq!(global.unresolved_protocol(), None, "{:?}", global.providers);
    assert_eq!(global.protocol_of(&ollama), Some(BackendProtocol::OpenAi));
    assert_eq!(
        global.provider_base_url(&ollama).as_deref(),
        Some("http://127.0.0.1:9/v1")
    );
    // Its engine and strict-tools edits do the same.
    let claude = ProviderName::new("Work Claude").unwrap();
    let mut work = ProviderForm::edit(claude, &cfg);
    for event in [
        SheetEvent::Open(ENGINE.to_string()),
        SheetEvent::Choose("engine:auto".to_string()),
    ] {
        work.answer(event, &mut cfg, &mut global, &writer);
    }
    local.answer(
        SheetEvent::Toggle(STRICT_TOOLS.to_string()),
        &mut cfg,
        &mut global,
        &writer,
    );
    assert_eq!(global.unresolved_protocol(), None);
}

// --- Named providers on the Model tab ----------------------------------------

/// `n` OpenAI-protocol providers `P1`..`Pn`, each with `models` models.
fn many_providers(n: usize, models: usize) -> (Config, Vec<(ProviderName, Vec<String>)>) {
    let mut cfg = Config::default();
    let mut listed = Vec::new();
    for at in 1..=n {
        let provider = ProviderName::new(format!("P{at}")).unwrap();
        cfg.providers.insert(
            provider.clone(),
            agent::config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some(format!("http://127.0.0.1:{}/v1", 9000 + at)),
                ..Default::default()
            },
        );
        listed.push((
            provider,
            (1..=models).map(|model| format!("m{at}-{model}")).collect(),
        ));
    }
    (cfg, listed)
}

/// Six providers of ten models: the list asks for few rows and scrolls, yet
/// every model is reachable with the arrows, and a group heading is not a row
/// the cursor stops on.
#[test]
fn many_providers_with_many_models_stay_reachable() {
    let (mut cfg, listed) = many_providers(6, 10);
    cfg.model = Some("P1:m1-1".parse().unwrap());
    let cfg = Arc::new(cfg);
    let mut global = Arc::clone(&cfg);
    let (mut cfg_mut, writer) = (Arc::clone(&cfg), ConfigWriter::test_sink());
    let mut sheet = ModelSheet::with_loaded_models(&cfg, &listed);
    assert!(
        usize::from(sheet.sheet().height()) < sheet.sheet().rows().len(),
        "the list scrolls, it does not grow with its rows"
    );
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..80 {
        if let Some(row) = sheet.sheet().focused() {
            seen.insert(row.label.clone());
            assert!(
                !row.label.starts_with('P') || row.label.len() > 2,
                "{}",
                row.label
            );
        }
        press(
            &mut sheet,
            KeyCode::Down,
            &mut cfg_mut,
            &mut global,
            &writer,
        );
    }
    for at in 1..=6 {
        for model in 1..=10 {
            assert!(
                seen.contains(&format!("m{at}-{model}")),
                "m{at}-{model} unreachable"
            );
        }
    }
    // The groups are the providers, by name, in order.
    let groups: Vec<&str> = {
        let mut groups = Vec::new();
        for row in sheet.sheet().rows() {
            if let Some(group) = row.group.as_deref() {
                if groups.last() != Some(&group) {
                    groups.push(group);
                }
            }
        }
        groups
    };
    assert_eq!(groups, ["P1", "P2", "P3", "P4", "P5", "P6"]);
}

/// A provider name with a space or a dot rides in a row id and comes back out:
/// the model row, the provider row and the palette's detail rows all name it.
#[test]
fn provider_names_with_spaces_and_dots_round_trip_through_row_ids() {
    let mut cfg = Config::default();
    for provider in ["Work OpenAI", "llama.cpp box", "v1.5 beta"] {
        cfg.providers.insert(
            ProviderName::new(provider).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some("http://127.0.0.1:9/v1".to_string()),
                ..Default::default()
            },
        );
    }
    let sheet = ModelSheet::with_loaded_models(
        &cfg,
        &[(
            ProviderName::new("llama.cpp box").unwrap(),
            vec!["qwen3:latest".to_string()],
        )],
    );
    let model_row = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id.starts_with("model:"))
        .unwrap();
    assert_eq!(model_row.id, "model:llama.cpp box:qwen3:latest");
    assert_eq!(
        ModelSheet::provider_of(&model_row.id, &cfg),
        Some(ProviderName::new("llama.cpp box").unwrap())
    );
    for provider in ["Work OpenAI", "v1.5 beta"] {
        let row = sheet
            .sheet()
            .rows()
            .iter()
            .find(|row| row.group.as_deref() == Some(provider))
            .unwrap();
        assert_eq!(row.id, format!("provider:{provider}"));
        assert_eq!(
            ModelSheet::provider_of(&row.id, &cfg),
            Some(ProviderName::new(provider).unwrap())
        );
    }
    let palette = ModelSheet::palette_rows(&cfg);
    assert!(palette
        .iter()
        .any(|row| row.id == "provider:Work OpenAI/api-key" && row.description == "Work OpenAI"));
}

/// Three named providers: a keyless local one is asked for its models (no `No
/// API key` row), and choosing a model of another swaps to it.
#[tokio::test]
async fn named_providers_are_groups_and_choosing_one_swaps_the_model() {
    let mut cfg = Config::default();
    for (provider, url) in [
        ("Local Ollama", "http://127.0.0.1:9/v1"),
        ("Groq", "http://127.0.0.1:9/v1"),
        ("Work OpenAI", "http://127.0.0.1:9/v1"),
    ] {
        cfg.providers.insert(
            ProviderName::new(provider).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some(url.to_string()),
                ..Default::default()
            },
        );
    }
    cfg.model = Some("Local Ollama:qwen".parse().unwrap());
    let mut cfg = Arc::new(cfg);
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = ModelSheet::with_loaded_models(
        &cfg,
        &[
            (
                ProviderName::new("Local Ollama").unwrap(),
                vec!["qwen".to_string()],
            ),
            (
                ProviderName::new("Groq").unwrap(),
                vec!["llama-3.3-70b".to_string()],
            ),
            (
                ProviderName::new("Work OpenAI").unwrap(),
                vec!["gpt-5.5".to_string()],
            ),
        ],
    );
    let groups: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .filter_map(|row| row.group.as_deref())
        .collect();
    for provider in ["Groq", "Local Ollama", "Work OpenAI"] {
        assert!(groups.contains(&provider), "{groups:?}");
    }
    sheet.sheet_mut().set_focus("model:Groq:llama-3.3-70b");
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let PanelAction::SwapModel(model) = action else {
        panic!("a swap, got {action:?}");
    };
    assert_eq!(model.to_string(), "Groq:llama-3.3-70b");

    // A keyless local provider is fetched: no short-circuit error.
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    let fetch = spawn_models_fetch(
        Arc::clone(&state),
        &ProviderName::new("Local Ollama").unwrap(),
        &cfg,
        ActionWords::Tui,
    );
    assert!(fetch.is_some(), "a keyless local provider is asked");
    if let Some(fetch) = fetch {
        fetch.abort();
    }
}

/// A provider with a saved key is deleted from its form here as a key write
/// (off the event loop); when the keyring has answered, the form is gone, as it
/// is after `esc`, and the provider with it.
#[test]
fn a_provider_deleted_from_its_form_on_this_tab_closes_the_form() {
    let anthropic = ProviderName::anthropic();
    let mut base = in_use("openai:gpt-test");
    base.providers
        .entry(anthropic.clone())
        .or_default()
        .has_keyring_secret = true;
    let writer = ConfigWriter::test_sink();
    agent::credentials::store_provider_key(
        writer.credentials().as_ref(),
        &base,
        &anthropic,
        "sk-1".to_string().into(),
    )
    .unwrap();
    let mut cfg = Arc::new(base);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus("model:anthropic:claude-test");
    press_with(
        &mut sheet,
        KeyCode::Char('e'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    assert!(matches!(sheet.sub, Some(ModelSubScreen::Provider(..))));

    sheet.sheet_mut().set_focus("delete");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(cfg.providers.contains_key(&anthropic), "it asked first");
    // The form hands the deletion over; it has not happened yet.
    let job = match press_raw(
        &mut sheet,
        KeyCode::Enter,
        KeyModifiers::NONE,
        &mut cfg,
        &mut global,
        &writer,
    ) {
        PanelAction::WriteKey(job) => job,
        other => panic!("a key write, got {other:?}"),
    };
    assert!(cfg.providers.contains_key(&anthropic));
    assert!(matches!(sheet.sub, Some(ModelSubScreen::Provider(..))));

    let store = Arc::clone(writer.credentials());
    let (settled, _) = job.run_to_end(store.as_ref(), &mut cfg, &mut global, &writer);
    sheet.key_write_settled(&settled, &cfg);
    assert!(!cfg.providers.contains_key(&anthropic));
    assert!(store.get("provider:anthropic").unwrap().is_none());
    assert!(sheet.sub.is_none(), "the form is gone with its provider");
}

/// A provider the config alone cannot use says why on its row, whatever its
/// list is: an address with no protocol is told the fix, not a refusal.
#[test]
fn a_provider_the_config_cannot_use_says_why_even_when_its_list_is_in() {
    let mut cfg = in_use("openai:gpt-test");
    let lab = ProviderName::new("lab").unwrap();
    cfg.providers.insert(
        lab.clone(),
        agent::config::schema::ProviderConfig {
            base_url: Some("http://127.0.0.1:8000".to_string()),
            ..Default::default()
        },
    );
    let sheet = ModelSheet::with_loaded_models(&cfg, &[(lab, Vec::new())]);
    let row = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == "provider:lab")
        .expect("lab has a provider row");
    assert!(row.failed, "{row:?}");
    let RowKind::Link { value } = &row.kind else {
        panic!("a link row, got {row:?}");
    };
    assert!(value.contains("no `protocol`"), "{value}");
}
