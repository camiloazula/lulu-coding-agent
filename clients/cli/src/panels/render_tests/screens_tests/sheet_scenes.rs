//! The screens drawn from a sheet or a scene of more than a line: one
//! function a screen, each what its arm of `Screen::draw` was.

use lulu_sdk::capabilities::plugins::ops::{self, Place, PluginFormNext};

use super::*;

/// The welcome block on a new session.
pub(super) fn welcome(size: Size) -> (Buffer, Option<Position>) {
    let mut app = new_session(0);
    let welcome = crate::runtime::welcome::Welcome::sample();
    terminal(&mut app, welcome.lines(usize::from(size.width)), size)
}

/// The welcome block in a defined project's primary.
pub(super) fn welcome_project(size: Size) -> (Buffer, Option<Position>) {
    let mut app = new_session(0);
    let welcome = crate::runtime::welcome::Welcome {
        project: Some("lulu".to_string()),
        ..crate::runtime::welcome::Welcome::sample()
    };
    terminal(&mut app, welcome.lines(usize::from(size.width)), size)
}

/// Two turns' diffs.
pub(super) fn diffs(size: Size) -> (Buffer, Option<Position>) {
    let mut app = on_model(28);
    app.conversation.transcript.pending_blocks = diffs_blocks();
    terminal(&mut app, Vec::new(), size)
}

/// The `/` palette over `/mo`.
pub(super) fn palette(size: Size) -> (Buffer, Option<Position>) {
    let mut app = after_a_turn(model_cfg());
    set_input(&mut app, "/mo");
    terminal(&mut app, Vec::new(), size)
}

/// The Model tab, on the model after the one in use.
pub(super) fn model(size: Size) -> (Buffer, Option<Position>) {
    let mut app = after_a_turn(model_cfg());
    app.panel = crate::panels::ActivePanel::settings(model_sheet());
    // The mockup's focus: the model after the one in use.
    press(&mut app, KeyCode::Down);
    terminal(&mut app, Vec::new(), size)
}

/// The Model tab with keys a project config withheld.
pub(super) fn model_no_key(size: Size) -> (Buffer, Option<Position>) {
    // A project config moved both providers' addresses: the keys held
    // for them are not used. `anthropic` is the protocol's own cloud, so
    // its list is not asked for and says why; `openai` is a local
    // address and is asked like any keyless server.
    let mut cfg = model_cfg();
    for (provider, changed) in [
        (agent::ProviderName::anthropic(), "protocol"),
        (agent::ProviderName::openai(), "base_url"),
    ] {
        cfg.set_resolved_key(
            &provider,
            Some(agent::credentials::SecretString::from(
                "sk-fake-for-a-golden",
            )),
        );
        cfg.providers.entry(provider).or_default().key_withheld =
            Some(agent::config::schema::WithheldKey {
                file: PathBuf::from("/work/repo/.lulu/config.yaml"),
                changed: vec![changed],
                had_key: true,
            });
    }
    let mut app = after_a_turn(cfg.clone());
    app.panel =
        crate::panels::ActivePanel::settings(crate::panels::model::ModelSheet::with_unasked_lists(
            &cfg,
            &[(
                agent::ProviderName::openai(),
                vec![
                    "nemotron-3.5-lightning".to_string(),
                    "qwen2.5-coder:14b".to_string(),
                    "gemma3:12b".to_string(),
                ],
            )],
        ));
    press(&mut app, KeyCode::Down);
    terminal(&mut app, Vec::new(), size)
}

/// The Providers tab.
pub(super) fn providers(size: Size) -> (Buffer, Option<Position>) {
    let cfg = providers_cfg();
    let mut app = after_a_turn(cfg.clone());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    SheetOwner::sheet_mut(&mut page).set_focus("provider:Work OpenAI");
    app.panel = crate::panels::ActivePanel::settings(page);
    terminal(&mut app, Vec::new(), size)
}

/// `/plugins` with three project plugins.
pub(super) fn plugins(size: Size) -> (Buffer, Option<Position>) {
    // Three project plugins: trusted and on, asking, and trusted
    // and off. Their folders read from the workspace, so the
    // screen does not hold a temporary path.
    let workspace = tempfile::tempdir().unwrap();
    let cfg = crate::panels::plugins::testing::fixtures::three_plugins(workspace.path());
    let mut app = after_a_turn(cfg.clone());
    let dirs: std::sync::Arc<[PathBuf]> =
        std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
    let mut page = crate::panels::PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs);
    SheetOwner::sheet_mut(&mut page).set_focus("project:shell-guard");
    app.panel = crate::panels::ActivePanel::Plugins(page);
    terminal(&mut app, Vec::new(), size)
}

/// `/plugins trust shell-guard` after a turn.
pub(super) fn trust_question(size: Size) -> (Buffer, Option<Position>) {
    let workspace = tempfile::tempdir().unwrap();
    let cfg = crate::panels::plugins::testing::fixtures::three_plugins(workspace.path());
    let dirs = [workspace.path().to_path_buf()];
    let place = Place {
        config: &cfg,
        home: agent::StorageDirs::lulu_home(),
        profile: agent::config::Profile::Off,
        workspace_dirs: &dirs,
        skill_names: None,
    };
    let PluginFormNext::AskTrust(ask) = ops::run(ops::parse("trust shell-guard"), &place) else {
        panic!("an untrusted project plugin is asked about");
    };
    let mut app = after_a_turn(cfg);
    crate::slash::plugins_command::ask_to_trust(&mut app, ask);
    terminal(&mut app, Vec::new(), size)
}

/// `/skills` on a folder the user added.
pub(super) fn skills(size: Size) -> (Buffer, Option<Position>) {
    let mut app = after_a_turn(crate::app::manual_test_config());
    let mut page = crate::panels::skills::testing::listing();
    SheetOwner::sheet_mut(&mut page).set_focus("folder:~/shared-skills");
    app.panel = crate::panels::ActivePanel::Skills(page);
    terminal(&mut app, Vec::new(), size)
}

/// A new provider's form, its API key being typed.
pub(super) fn provider_new(size: Size) -> (Buffer, Option<Position>) {
    let mut app = after_a_turn(crate::app::manual_test_config());
    app.panel = crate::panels::ActivePanel::settings(crate::panels::ProvidersSheet::new(
        &Config::default(),
    ));
    // `Add provider`, then the fields of the mockup, the key last.
    press(&mut app, KeyCode::Enter);
    for (row, text) in [
        ("name", "Groq"),
        ("base-url", "https://api.groq.com/openai/v1"),
    ] {
        focus(&mut app, row);
        press(&mut app, KeyCode::Enter);
        type_text(&mut app, text);
        press(&mut app, KeyCode::Enter);
    }
    focus(&mut app, "api-key");
    press(&mut app, KeyCode::Enter);
    type_text(&mut app, "sk-groq-0123456789abcdefghij");
    terminal(&mut app, Vec::new(), size)
}

/// An existing provider's form.
pub(super) fn provider_edit(size: Size) -> (Buffer, Option<Position>) {
    let cfg = providers_cfg();
    let mut app = after_a_turn(cfg.clone());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    SheetOwner::sheet_mut(&mut page).set_focus("provider:Work OpenAI");
    app.panel = crate::panels::ActivePanel::settings(page);
    press(&mut app, KeyCode::Enter);
    terminal(&mut app, Vec::new(), size)
}

/// A provider's form while its key is being written.
pub(super) fn provider_saving(size: Size) -> (Buffer, Option<Position>) {
    let cfg = providers_cfg();
    let mut app = after_a_turn(cfg.clone());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    SheetOwner::sheet_mut(&mut page).set_focus("provider:Local Ollama");
    app.panel = crate::panels::ActivePanel::settings(page);
    press(&mut app, KeyCode::Enter);
    // Type a key and save it: the keyring has not answered yet.
    focus(&mut app, "api-key");
    press(&mut app, KeyCode::Enter);
    type_text(&mut app, "sk-local-0123456789abcdefghij");
    press(&mut app, KeyCode::Enter);
    focus(&mut app, "api-key");
    terminal(&mut app, Vec::new(), size)
}

/// A provider's form with its test waiting, reachable or refused, as `screen` says.
pub(super) fn provider_test(screen: Screen, size: Size) -> (Buffer, Option<Position>) {
    let cfg = providers_cfg();
    let answer = match screen {
        Screen::ProviderTesting => None,
        Screen::ProviderReachable => Some(("reachable · 12 models", true)),
        _ => Some(("401: the key was refused", false)),
    };
    let form = crate::panels::providers::ProviderForm::edit(
        agent::ProviderName::new("Work OpenAI").expect("a provider name"),
        &cfg,
    )
    .with_test_standing_at(answer);
    let mut page = crate::panels::ProvidersSheet::new(&cfg).with_form(form);
    let mut app = after_a_turn(cfg);
    // Open the form as the person left it: on the row they pressed.
    SheetOwner::sheet_mut(&mut page).set_focus("test-connection");
    app.panel = crate::panels::ActivePanel::settings(page);
    terminal(&mut app, Vec::new(), size)
}

/// The engine picker over a provider.
pub(super) fn provider_engine(size: Size) -> (Buffer, Option<Position>) {
    let cfg = providers_cfg();
    let mut app = after_a_turn(cfg.clone());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    SheetOwner::sheet_mut(&mut page).set_focus("provider:Groq");
    app.panel = crate::panels::ActivePanel::settings(page);
    press(&mut app, KeyCode::Enter);
    focus(&mut app, "engine");
    press(&mut app, KeyCode::Enter);
    focus(&mut app, "engine:ollama");
    terminal(&mut app, Vec::new(), size)
}

/// The Settings sheet on a capability.
pub(super) fn settings(size: Size) -> (Buffer, Option<Position>) {
    let mut app = after_a_turn(crate::app::manual_test_config());
    let registry = std::sync::Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    let mut page = CapabilitiesSheet::new(&Config::default(), registry);
    page.sheet_mut().set_focus("cap:web-fetch-direct");
    app.panel = crate::panels::ActivePanel::settings(page);
    terminal(&mut app, Vec::new(), size)
}

/// The Security tab, on its Keys for `Screen::SecurityKeys`.
pub(super) fn security(screen: Screen, size: Size) -> (Buffer, Option<Position>) {
    // The sandbox is off in the fixture, so its words do not name
    // the kernel's mechanism (Seatbelt, Landlock): the screen is
    // the same on every machine.
    let mut cfg = crate::app::manual_test_config();
    cfg.set_capability_config_value(
        agent::capabilities_core::sandbox::CAPABILITY,
        agent::capabilities_core::sandbox::SANDBOX,
        serde_json::Value::Bool(false),
    );
    let mut app = after_a_turn(cfg.clone());
    let registry = std::sync::Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    if screen == Screen::SecurityKeys {
        // Saved for the next start; this run keeps the keyring.
        cfg.set_keys_in_force(agent::config::KeysInForce::Keyring);
        cfg.set_key_store(agent::config::KeyStore::Env);
    }
    let mut page = crate::panels::security::SecuritySheet::new(
        &cfg,
        registry,
        std::sync::Arc::from([]),
        capability_permission::Mode::Manual,
    );
    if screen == Screen::SecurityKeys {
        page.sheet_mut().set_focus("keys:env");
    }
    app.panel = crate::panels::ActivePanel::settings(page);
    terminal(&mut app, Vec::new(), size)
}

/// The Effort tab on an engine with a thinking switch.
pub(super) fn effort(size: Size) -> (Buffer, Option<Position>) {
    // A llama.cpp provider, which has a thinking switch recorded and reads an effort level:
    // `off` chosen, the effort level `low` kept below it.
    let mut cfg = Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            engine: Some(agent::model::EngineChoice::Named(
                agent::model::Engine::LlamaCpp,
            )),
            effort_levels: Some(crate::app::test_effort_levels()),
            ..Default::default()
        },
    );
    let mut app = after_a_turn(cfg);
    app.settings
        .session_thinking
        .insert(agent::ProviderName::openai(), "off".to_string());
    crate::slash::info::open(&mut app, crate::panels::SettingsTab::Effort, None);
    terminal(&mut app, Vec::new(), size)
}

/// The Effort tab on an engine with no levels declared.
pub(super) fn effort_unknown(size: Size) -> (Buffer, Option<Position>) {
    // The same provider with no levels declared: lulu cannot back an
    // effort, so the tab keeps the thinking switch and a locked row
    // takes the levels' place.
    let mut cfg = Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            engine: Some(agent::model::EngineChoice::Named(
                agent::model::Engine::LlamaCpp,
            )),
            ..Default::default()
        },
    );
    let mut app = after_a_turn(cfg);
    crate::slash::info::open(&mut app, crate::panels::SettingsTab::Effort, None);
    terminal(&mut app, Vec::new(), size)
}

/// The file picker after the last answer.
pub(super) fn files(size: Size) -> (Buffer, Option<Position>) {
    let mut app = palette_tests::picker_app();
    app.conversation.transcript.pending_blocks = the_last_answer();
    app.turn.context_used_tokens = 47_000;
    terminal(&mut app, Vec::new(), size)
}

/// The detail view, on the alternate screen.
pub(super) fn detail(size: Size) -> (Buffer, Option<Position>) {
    let mut app = detail_tests::detail_app();
    let mut buffer = Buffer::empty(Rect::new(0, 0, size.width, size.height));
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::tests::draw_detail(&mut app, &mut frame);
        frame.cursor_position()
    };
    (buffer, cursor)
}

/// A provider's form with an engine named and no base URL.
pub(super) fn provider_engine_unset(size: Size) -> (Buffer, Option<Position>) {
    let mut cfg = providers_cfg();
    let section = cfg
        .providers
        .get_mut(&agent::ProviderName::new("Local Ollama").expect("a provider name"))
        .expect("the provider is there");
    section.base_url = None;
    section.engine = Some(agent::model::EngineChoice::Named(
        agent::model::Engine::Ollama,
    ));
    let mut app = after_a_turn(cfg.clone());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    SheetOwner::sheet_mut(&mut page).set_focus("provider:Local Ollama");
    app.panel = crate::panels::ActivePanel::settings(page);
    press(&mut app, KeyCode::Enter);
    focus(&mut app, "engine");
    terminal(&mut app, Vec::new(), size)
}

/// `/model` › Engine and limits, as `screen` knows them.
pub(super) fn limits(screen: Screen, size: Size) -> (Buffer, Option<Position>) {
    let cfg = model_cfg();
    let mut app = after_a_turn(cfg.clone());
    let sheet = crate::panels::ModelSheet::showing_limits(&cfg, &limits_facts(screen));
    app.panel = crate::panels::ActivePanel::settings(sheet);
    terminal(&mut app, Vec::new(), size)
}
