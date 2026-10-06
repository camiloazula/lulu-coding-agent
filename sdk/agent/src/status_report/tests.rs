use super::*;
use capabilities_core::{AstSearchRequest, DetectLanguagesRequest, RepoMapRequest};

struct RecordingCodeIntelligence {
    thread: Arc<std::sync::Mutex<Option<std::thread::ThreadId>>>,
}

#[async_trait::async_trait]
impl CodeIntelligence for RecordingCodeIntelligence {
    async fn repo_map(&self, _request: RepoMapRequest) -> Result<serde_json::Value, String> {
        Err("unused in status test".to_string())
    }

    async fn detect_languages(
        &self,
        _request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, String> {
        Err("unused in status test".to_string())
    }

    async fn ast_search(&self, _request: AstSearchRequest) -> Result<serde_json::Value, String> {
        Err("unused in status test".to_string())
    }

    fn primary_language(&self) -> Option<String> {
        *self.thread.lock().unwrap() = Some(std::thread::current().id());
        Some("rust 100%".to_string())
    }
}

#[tokio::test]
async fn status_report_contains_workspace_model_and_checks() {
    let mut cfg = Config {
        model: Some("openai:test-model".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers
        .entry(BackendProtocol::OpenAi)
        .or_default()
        .base_url = Some("http://localhost:11434/v1".to_string());

    let text = format_status_report(
        &cfg,
        Some(&"openai:test-model".parse().unwrap()),
        7,
        Vec::new(),
        None,
        None,
    )
    .await;

    assert!(text.contains("## Workspace"));
    assert!(text.contains("| capabilities | 7 |"));
    assert!(text.contains("## Model"));
    assert!(text.contains("| provider | openai |"));
    assert!(text.contains("## Checks"));
}

#[tokio::test]
async fn unset_model_does_not_invent_an_anthropic_configuration() {
    let report = status_report(&Config::default(), None, 3, Vec::new(), None, None).await;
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
        None,
    )
    .await;
    assert!(with_rows.contains("## Capabilities"));
    assert!(with_rows.contains("| reasoning | high |"));
    let capabilities = with_rows.find("## Capabilities").unwrap();
    assert!(with_rows.find("## Model").unwrap() < capabilities);
    assert!(capabilities < with_rows.find("## Checks").unwrap());

    let without_rows =
        format_status_report(&Config::default(), None, 1, Vec::new(), None, None).await;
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
        None,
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
    let text = format_status_report(&cfg, Some(&model), 0, Vec::new(), None, None).await;
    assert!(
        text.contains("| Input limit | 13,000 tokens, learned from an out-of-memory refusal |"),
        "{text}"
    );
}
