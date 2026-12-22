use super::*;
use capabilities_core::{AstSearchRequest, DetectLanguagesRequest, RepoMapRequest};
use model::{BackendProtocol, ProviderName};

struct RecordingCodeIntelligence {
    thread: Arc<std::sync::Mutex<Option<std::thread::ThreadId>>>,
}

#[async_trait::async_trait]
impl CodeIntelligence for RecordingCodeIntelligence {
    async fn repo_map(
        &self,
        _request: RepoMapRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in status test".into())
    }

    async fn detect_languages(
        &self,
        _request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in status test".into())
    }

    async fn ast_search(
        &self,
        _request: AstSearchRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in status test".into())
    }

    fn primary_language(&self) -> Option<String> {
        *self.thread.lock().unwrap() = Some(std::thread::current().id());
        Some("rust 100%".to_string())
    }
}

/// The `keyring` row, and the fix the missing-key warning names.
#[tokio::test]
async fn status_says_whether_the_keyring_is_available() {
    let mut cfg = Config {
        model: Some("openai:gpt-x".parse().unwrap()),
        ..Config::default()
    };
    let text = format_status_report(&cfg, None, 1, Vec::new(), None, &[]).await;
    assert!(text.contains("| keyring | available |"), "{text}");
    assert!(
        text.contains("| keyring service | none (keys are not kept in the OS keyring) |"),
        "{text}"
    );
    assert!(text.contains("Set it in /provider."), "{text}");

    cfg.held_keys.keyring_service = Some("lulu-coding-agent:/tmp/agent-1".to_string());
    cfg.set_keyring_unavailable(true);
    let text = format_status_report(&cfg, None, 1, Vec::new(), None, &[]).await;
    assert!(
        text.contains("| keyring service | lulu-coding-agent:/tmp/agent-1 |"),
        "{text}"
    );
    assert!(
        text.contains("| keyring | unavailable (keys come from the environment) |"),
        "{text}"
    );
    assert!(
        text.contains("Set OPENAI_API_KEY in the environment instead."),
        "{text}"
    );
}

/// With the keyring off by choice, `/status` says so and never that the machine
/// has none.
#[tokio::test]
async fn status_says_the_keyring_is_off_when_it_is_by_choice() {
    let mut cfg = Config {
        model: Some("openai:test-model".parse().unwrap()),
        ..Config::default()
    };
    cfg.set_keyring_unavailable(true);
    cfg.set_keys_in_force(config::KeysInForce::Env { by_variable: false });
    let text = format_status_report(&cfg, None, 1, Vec::new(), None, &[]).await;
    assert!(
        text.contains("| keyring | off (key_store: env; keys come from the environment) |"),
        "{text}"
    );
    assert!(
        text.contains("The OS keyring is off (key_store: env). Set OPENAI_API_KEY in the environment instead."),
        "{text}"
    );
    assert!(!text.contains("on this machine"), "{text}");
}

#[tokio::test]
async fn status_report_contains_workspace_model_and_checks() {
    let mut cfg = Config {
        model: Some("openai:test-model".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some("http://localhost:11434/v1".to_string());

    let text = format_status_report(
        &cfg,
        Some(&"openai:test-model".parse().unwrap()),
        7,
        Vec::new(),
        None,
        &[],
    )
    .await;

    assert!(text.contains("## Project"));
    assert!(text.contains("| capabilities | 7 |"));
    // Where the config, sessions and logs live is part of the report.
    assert!(text.contains("| home |"), "{text}");
    assert!(text.contains(".lulu |"), "{text}");
    assert!(text.contains("## Model"));
    assert!(text.contains("| provider | openai (openai-compatible) |"));
    assert!(text.contains("## Checks"));
}

#[tokio::test]
async fn unset_model_does_not_invent_an_anthropic_configuration() {
    let report = status_report(&Config::default(), None, 3, Vec::new(), None, &[]).await;
    let row = |field: &str| {
        report
            .model
            .iter()
            .find(|row| row.field == field)
            .map(|row| row.value.as_str())
    };

    assert_eq!(row("id"), Some("unset"));
    assert_eq!(row("provider"), Some("n/a"));
    assert_eq!(row("endpoint"), Some("n/a"));
    assert_eq!(row("api key"), Some("n/a"));
    assert_eq!(
        row("reasoning"),
        None,
        "reasoning is the effort setting's row, read per session"
    );
    assert!(report.capabilities.is_empty());
    assert!(report.openai.is_empty());
    assert!(report
        .warnings
        .iter()
        .any(|warning| warning.starts_with("No model configured")));
    assert!(report
        .warnings
        .iter()
        .all(|warning| !warning.contains("anthropic")));

    let markdown = report.to_markdown();
    assert!(markdown.contains("| provider | n/a |"));
    assert!(!markdown.contains("anthropic cloud"));
}

#[tokio::test]
async fn capability_rows_render_under_their_own_heading() {
    let with_rows = format_status_report(
        &Config::default(),
        None,
        1,
        vec![StatusRow::new("reasoning", "high")],
        None,
        &[],
    )
    .await;
    assert!(with_rows.contains("## Capabilities"));
    assert!(with_rows.contains("| reasoning | high |"));
    let capabilities = with_rows.find("## Capabilities").unwrap();
    assert!(with_rows.find("## Model").unwrap() < capabilities);
    assert!(capabilities < with_rows.find("## Checks").unwrap());

    let without_rows =
        format_status_report(&Config::default(), None, 1, Vec::new(), None, &[]).await;
    assert!(!without_rows.contains("## Capabilities"));
}

#[test]
fn workspace_status_uses_the_supplied_workspace_root() {
    let workspace = std::env::temp_dir().join("lulu-status-custom-workspace");
    let status = WorkspaceStatus::detect(Some(workspace), None);

    assert_eq!(
        status.cwd_name.as_deref(),
        Some("lulu-status-custom-workspace")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn language_detection_runs_off_the_async_reactor() {
    let reactor_thread = std::thread::current().id();
    let detector_thread = Arc::new(std::sync::Mutex::new(None));
    let code_intelligence = Arc::new(RecordingCodeIntelligence {
        thread: detector_thread.clone(),
    });

    let report = status_report(
        &Config::default(),
        None,
        0,
        Vec::new(),
        Some(code_intelligence),
        &[],
    )
    .await;

    assert_eq!(
        report
            .workspace
            .iter()
            .find(|row| row.field == "language")
            .map(|row| row.value.as_str()),
        Some("rust 100%")
    );
    assert_ne!(*detector_thread.lock().unwrap(), Some(reactor_thread));
}

/// A limit learned from a refusal for memory shows in `/status` as the
/// input limit with its source, in the words `/model` and ACP's `/settings`
/// use.
#[tokio::test]
async fn status_shows_a_learned_memory_limit() {
    let model: ModelRef = "openai:memory-status".parse().unwrap();
    let cfg = Config::default();
    providers::resolve_model(&model, &cfg).memory_limit(Some(13_000));
    let text = format_status_report(&cfg, Some(&model), 0, Vec::new(), None, &[]).await;
    assert!(
        text.contains("| Input limit | 13,000 tokens, learned from an out-of-memory refusal |"),
        "{text}"
    );
}

/// `/status` shows what each part of a request may take under the plan next
/// to the limits: the room held for the reply, the room a reasoning request
/// adds for thinking, and the length past which a tool result goes to a file. With no
/// window known they are the defaults (reply 8,192 tokens).
#[tokio::test]
async fn status_shows_what_each_part_of_a_request_may_take() {
    let model: ModelRef = "openai:plan-status".parse().unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some("http://plan-status.test/v1".into()),
            ..Default::default()
        },
    );
    providers::resolve_model(&model, &cfg).memory_limit(None);
    let report = status_report(&cfg, Some(&model), 0, Vec::new(), None, &[]).await;
    let fields: Vec<&str> = report.limits.iter().map(|row| row.field.as_str()).collect();
    let at = |field: &str| {
        fields
            .iter()
            .position(|listed| *listed == field)
            .expect(field)
    };
    assert!(at("Input budget") < at("Reply room"));
    assert!(at("Reply room") < at("Thinking allowance"));
    assert!(at("Thinking allowance") < at("Tool result cap"));
    let markdown = report.to_markdown();
    assert!(
        markdown.contains("| Reply room | 8,192 tokens |"),
        "{markdown}"
    );
    assert!(
        markdown.contains("| Tool result cap | 4,000 characters each, more goes to a file |"),
        "{markdown}"
    );
}

/// A custom provider shows its own name and protocol, its own endpoint and
/// key state, and the OpenAI-only rows follow its protocol, not its name.
#[tokio::test]
async fn a_named_provider_is_shown_with_its_protocol_and_endpoint() {
    let groq = ProviderName::new("Groq").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        groq.clone(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".into()),
            ..Default::default()
        },
    );
    let reference = ModelRef::new(groq, "llama-3.3-70b");
    let report = status_report(&cfg, Some(&reference), 0, Vec::new(), None, &[]).await;
    let row = |field: &str| {
        report
            .model
            .iter()
            .find(|row| row.field == field)
            .map(|row| row.value.as_str())
    };
    assert_eq!(row("provider"), Some("Groq (openai-compatible)"));
    assert_eq!(row("endpoint"), Some("https://api.groq.com/openai/v1"));
    assert_eq!(row("id"), Some("Groq:llama-3.3-70b"));
    assert!(
        report.openai.iter().any(|row| row.field == "strict tools"),
        "the OpenAI-only rows key on the protocol"
    );

    // An Anthropic-compatible provider has no OpenAI-only rows.
    let mut cfg = Config::default();
    let proxy = ProviderName::new("Claude Proxy").unwrap();
    cfg.providers.insert(
        proxy.clone(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::Anthropic),
            ..Default::default()
        },
    );
    let report = status_report(
        &cfg,
        Some(&ModelRef::new(proxy, "claude-x")),
        0,
        Vec::new(),
        None,
        &[],
    )
    .await;
    assert!(report.openai.is_empty());
}

/// A provider with no protocol, or none at all, is called out in the words the
/// resolver uses, not guessed at.
#[tokio::test]
async fn a_provider_without_a_protocol_is_flagged() {
    let provider_row = |report: &StatusReport| {
        report
            .model
            .iter()
            .find(|row| row.field == "provider")
            .map(|row| row.value.clone())
    };
    // No entry by that name.
    let reference = ModelRef::new(ProviderName::new("Mystery").unwrap(), "m");
    let report = status_report(
        &Config::default(),
        Some(&reference),
        0,
        Vec::new(),
        None,
        &[],
    )
    .await;
    assert_eq!(
        provider_row(&report).as_deref(),
        Some("Mystery (not configured)")
    );
    assert!(report
        .warnings
        .iter()
        .any(|warning| warning.contains("no provider named \"Mystery\"")));

    // An entry that names no protocol (it cannot load from a file, but an SDK
    // host builds configs in code).
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("Mystery").unwrap(),
        config::schema::ProviderConfig::default(),
    );
    let report = status_report(&cfg, Some(&reference), 0, Vec::new(), None, &[]).await;
    assert_eq!(
        provider_row(&report).as_deref(),
        Some("Mystery (no protocol)")
    );
    assert!(report
        .warnings
        .iter()
        .any(|warning| warning.contains("has no `protocol`")));
}

/// The `api key` row names the variable the key comes from (never a value), and
/// says so when a named variable is the reason there is none.
#[test]
fn the_api_key_row_names_the_variable() {
    assert_eq!(
        api_key_words(Some("GROQ_KEY"), Some("GROQ_KEY"), true),
        "set from $GROQ_KEY"
    );
    assert_eq!(api_key_words(None, Some("GROQ_KEY"), true), "set");
    assert_eq!(
        api_key_words(None, Some("GROQ_KEY"), false),
        "not set ($GROQ_KEY is not set)"
    );
    assert_eq!(api_key_words(None, None, false), "not set");
    assert_eq!(api_key_words(None, None, true), "set");
}

/// A provider whose named variable is not set in this environment: the row
/// says which one it waits for. (No variable of this name exists anywhere.)
#[tokio::test]
async fn the_api_key_row_for_a_provider_waiting_on_its_variable() {
    let reference: ModelRef = "Groq:m".parse().unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:1/v1".to_string()),
            api_key_env: Some("LULU_TEST_VARIABLE_THAT_IS_NEVER_SET".to_string()),
            ..config::schema::ProviderConfig::default()
        },
    );
    let report = status_report(&cfg, Some(&reference), 0, Vec::new(), None, &[]).await;
    let row = report
        .model
        .iter()
        .find(|row| row.field == "api key")
        .map(|row| row.value.clone());
    assert_eq!(
        row.as_deref(),
        Some("not set ($LULU_TEST_VARIABLE_THAT_IS_NEVER_SET is not set)")
    );
}

/// A key a project config took away is not used whatever the variable the
/// provider names holds, so the row says it is withheld before it says anything
/// of the variable (here never set, since a test cannot set one: the answer
/// must not blame the variable, which a set one would make untrue).
#[tokio::test]
async fn the_api_key_row_says_a_key_is_withheld_before_it_blames_the_variable() {
    let reference: ModelRef = "Groq:m".parse().unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            api_key_env: Some("LULU_TEST_VARIABLE_THAT_IS_NEVER_SET".to_string()),
            key_withheld: Some(config::schema::WithheldKey {
                file: "/work/.lulu/config.yaml".into(),
                changed: vec!["base_url"],
                had_key: true,
            }),
            ..config::schema::ProviderConfig::default()
        },
    );
    let report = status_report(&cfg, Some(&reference), 0, Vec::new(), None, &[]).await;
    let row = report
        .model
        .iter()
        .find(|row| row.field == "api key")
        .map(|row| row.value.clone());
    assert_eq!(row.as_deref(), Some("key not used (project config)"));
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.contains("No API key"))
        .expect("a warning");
    assert!(
        warning.contains("A project config changed where its key goes"),
        "{warning}"
    );

    // A withheld mark on a provider with no key to lose (a keyless server) is
    // no reason: the row says what it always did.
    cfg.providers
        .get_mut(&ProviderName::new("Groq").unwrap())
        .unwrap()
        .key_withheld
        .as_mut()
        .unwrap()
        .had_key = false;
    let report = status_report(&cfg, Some(&reference), 0, Vec::new(), None, &[]).await;
    let row = report.model.iter().find(|row| row.field == "api key");
    assert_eq!(
        row.map(|row| row.value.as_str()),
        Some("not set ($LULU_TEST_VARIABLE_THAT_IS_NEVER_SET is not set)")
    );
}

/// A key the keyring's entry refuses is named the same way (and a warning says
/// what to do), not as a key that was never there.
#[tokio::test]
async fn the_api_key_row_names_a_key_the_keyring_entry_refuses() {
    let reference: ModelRef = "Groq:m".parse().unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            ..config::schema::ProviderConfig::default()
        },
    );
    cfg.held_keys.refused_keys.insert(
        ProviderName::new("Groq").unwrap(),
        config::credentials::KeyRefusal::OtherAddress,
    );
    let report = status_report(&cfg, Some(&reference), 0, Vec::new(), None, &[]).await;
    let row = report.model.iter().find(|row| row.field == "api key");
    assert_eq!(
        row.map(|row| row.value.as_str()),
        Some("key not used (entered for another address)")
    );
    assert!(
        report.warnings.iter().any(|warning| warning.contains(
            "The saved key was entered for another address; enter it again in /provider."
        )),
        "{:?}",
        report.warnings
    );
}

fn report(warnings: &[&str]) -> StatusReport {
    StatusReport {
        workspace: vec![StatusRow::new("git", "main")],
        model: vec![StatusRow::new("max tokens", "4096")],
        limits: Vec::new(),
        openai: Vec::new(),
        capabilities: vec![StatusRow::new("changed files", "none")],
        checks: vec![StatusRow::new("grounding", "off")],
        warnings: warnings.iter().map(ToString::to_string).collect(),
    }
}

/// A sheet lists the groups in one order, whoever draws it, and the note says
/// whether the setup has warnings.
#[test]
fn the_groups_come_in_the_order_every_sheet_lists_them() {
    let report = report(&[]);
    let heads: Vec<&str> = report.groups().iter().map(|(head, _)| *head).collect();
    assert_eq!(
        heads,
        [
            "Project",
            "Model",
            "Limits",
            "OpenAI",
            "Capabilities",
            "Checks"
        ]
    );
    let rows: Vec<&str> = report
        .groups()
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|row| row.field.as_str()))
        .collect();
    assert_eq!(
        rows,
        ["git", "max tokens", "changed files", "grounding"],
        "the capabilities' own rows, `changed files` among them"
    );
    assert_eq!(report.note(), NO_WARNINGS_NOTE);
    assert_eq!(self::report(&["No model."]).note(), WARNINGS_NOTE);
}

/// A folder of a project the user defined says so after `cwd`: the project's
/// name and the folders the session works in, each spelled as `home` is. A
/// folder no project names (and a project's other source, which finds none)
/// has neither row, so the report reads as it always did.
#[tokio::test]
async fn a_defined_project_has_its_name_and_sources_after_cwd() {
    let primary = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let cfg = Config {
        projects: vec![config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![primary.path().to_path_buf(), library.path().to_path_buf()],
            guides: None,
        }],
        ..Config::default()
    };
    let sources = [primary.path().to_path_buf(), library.path().to_path_buf()];
    let report = status_report(&cfg, None, 0, Vec::new(), None, &sources).await;
    let fields: Vec<&str> = report
        .workspace
        .iter()
        .map(|row| row.field.as_str())
        .collect();
    assert_eq!(
        fields[..4],
        ["cwd", "project", "sources", "git"],
        "{fields:?}"
    );
    assert_eq!(report.workspace[1].value, "lulu");
    let home = std::env::home_dir();
    assert_eq!(
        report.workspace[2].value,
        format!(
            "2 folders: {}, {}",
            crate::present::folder(primary.path(), home.as_deref()),
            crate::present::folder(library.path(), home.as_deref()),
        )
    );
    let markdown = report.to_markdown();
    assert!(markdown.contains("| project | lulu |"), "{markdown}");
    assert!(markdown.contains("| sources | 2 folders: "), "{markdown}");

    for dirs in [
        vec![library.path().to_path_buf()],
        vec![elsewhere.path().to_path_buf()],
        Vec::new(),
    ] {
        let report = status_report(&cfg, None, 0, Vec::new(), None, &dirs).await;
        assert!(
            report
                .workspace
                .iter()
                .all(|row| row.field != "project" && row.field != "sources"),
            "{dirs:?}: {:?}",
            report.workspace
        );
    }
}

#[test]
fn the_sources_row_counts_its_folders() {
    // Absolute on this platform, and named with its separator.
    let at = |path: &str| PathBuf::from(if cfg!(windows) { "C:" } else { "" }.to_string() + path);
    let shown = |words: &str| {
        if cfg!(windows) {
            words.replace('/', "\\")
        } else {
            words.to_string()
        }
    };
    let home = at("/Users/me");
    assert_eq!(
        crate::present::sources(&[at("/Users/me/dev/lulu")], Some(&home)),
        shown("1 folder: ~/dev/lulu")
    );
    assert_eq!(
        crate::present::sources(&[at("/Users/me/dev/lulu"), at("/srv/guards")], Some(&home)),
        shown(if cfg!(windows) {
            "2 folders: ~/dev/lulu, C:/srv/guards"
        } else {
            "2 folders: ~/dev/lulu, /srv/guards"
        })
    );
}
mod warnings;

#[test]
fn the_shell_row_names_the_shell_or_says_how_to_get_one() {
    let found = shell_row(Ok("C:/Git/bin/bash.exe".to_string()));
    assert_eq!(found, StatusRow::new("shell", "C:/Git/bin/bash.exe"));
    let missing = shell_row(Err(ShellProgramError::NoGitBash));
    assert_eq!(
        missing,
        StatusRow::new("shell", ShellProgramError::NoGitBash.to_string())
    );
}
