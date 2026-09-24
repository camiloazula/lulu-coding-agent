//! Shared `/status` report for terminal and headless frontends.
//!
//! ACP/headless clients get Markdown because they collapse single newlines in
//! plain text. The TUI uses the structured rows below for native panels.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::CodeIntelligence;
pub use capabilities_core::StatusRow;
use config::Config;
use model::{ModelRef, Provider};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub workspace: Vec<StatusRow>,
    pub model: Vec<StatusRow>,
    pub openai: Vec<StatusRow>,
    /// Rows the loaded capabilities contribute through
    /// `Capability::status_rows`, in registration order (for example the
    /// thinking capability's `reasoning` level).
    pub capabilities: Vec<StatusRow>,
    pub checks: Vec<StatusRow>,
    pub warnings: Vec<String>,
}

pub async fn format_status_report(
    cfg: &Config,
    selected: Option<&ModelRef>,
    loaded_capabilities: usize,
    capability_rows: Vec<StatusRow>,
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace: Option<PathBuf>,
) -> String {
    status_report(
        cfg,
        selected,
        loaded_capabilities,
        capability_rows,
        code_intelligence,
        workspace,
    )
    .await
    .to_markdown()
}

pub async fn status_report(
    cfg: &Config,
    selected: Option<&ModelRef>,
    loaded_capabilities: usize,
    capability_rows: Vec<StatusRow>,
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace: Option<PathBuf>,
) -> StatusReport {
    // The live selection wins; fall back to config when the engine has none.
    let selected = selected.or(cfg.model.as_ref());
    let provider = selected.map(|reference| reference.provider);

    let base_url = provider.and_then(|provider| cfg.provider_base_url(provider));
    let is_local = base_url.is_some();
    let has_key = provider.is_some_and(|provider| cfg.api_key(provider).is_some());
    let settings = selected
        .map(|reference| cfg.model_settings(reference))
        .unwrap_or_default();
    let grounding_on = cfg.capability_enabled("grounding");
    let temp = settings
        .temperature
        .unwrap_or(config::AGENT_DEFAULT_TEMPERATURE);
    let workspace = detect_workspace_status(code_intelligence, workspace).await;
    let git_label = workspace.git_label();
    let caps_label = loaded_capabilities.to_string();
    let endpoint_label = base_url
        .as_deref()
        .map(str::to_string)
        .or_else(|| provider.map(default_endpoint))
        .unwrap_or_else(|| "n/a".to_string());
    let temp_label = temp.to_string();
    let max_tokens = max_tokens_label(settings.max_tokens, provider, is_local);
    let profile_label = if cfg.profile().is_empty() {
        "agents"
    } else {
        cfg.profile()
    };

    let workspace_rows = vec![
        StatusRow::new(
            "cwd",
            workspace.cwd_name.unwrap_or_else(|| "unknown".to_string()),
        ),
        StatusRow::new("git", git_label),
        StatusRow::new(
            "language",
            workspace.language.unwrap_or_else(|| "unknown".to_string()),
        ),
        StatusRow::new("capabilities", caps_label),
    ];

    // `ModelRef` cannot carry an unsupported provider or an empty id, so the
    // former "unsupported" / "invalid" / "unset" rows describe states that no
    // longer exist. Either there is a selection or there is not.
    let model_rows = if let Some(reference) = selected {
        vec![
            StatusRow::new("id", reference.to_string()),
            StatusRow::new("provider", reference.provider.as_str()),
            StatusRow::new("model", reference.id.as_str()),
            StatusRow::new("endpoint", endpoint_label),
            StatusRow::new(
                "api key",
                provider.map_or("n/a", |_| if has_key { "set" } else { "not set" }),
            ),
            StatusRow::new("temperature", temp_label),
            StatusRow::new("max tokens", max_tokens),
        ]
    } else {
        vec![
            StatusRow::new("id", "unset"),
            StatusRow::new("provider", "n/a"),
            StatusRow::new("model", "unset"),
            StatusRow::new("endpoint", "n/a"),
            StatusRow::new("api key", "n/a"),
            StatusRow::new("temperature", "n/a"),
            StatusRow::new("max tokens", "n/a"),
        ]
    };

    let openai_rows = if provider == Some(Provider::OpenAi) {
        let strict = cfg.constrain_tools(Provider::OpenAi).unwrap_or(!is_local);
        let guided = cfg.provider_extra_body(Provider::OpenAi).is_some();
        vec![
            StatusRow::new("strict tools", if strict { "on" } else { "off" }),
            StatusRow::new(
                "guided decoding",
                if guided { "configured" } else { "none" },
            ),
        ]
    } else {
        Vec::new()
    };

    let checks_rows = vec![
        StatusRow::new("grounding", if grounding_on { "on" } else { "off" }),
        StatusRow::new("profile", profile_label),
    ];

    let warnings = warnings(cfg, provider, is_local, has_key, temp, grounding_on);

    StatusReport {
        workspace: workspace_rows,
        model: model_rows,
        openai: openai_rows,
        capabilities: capability_rows,
        checks: checks_rows,
        warnings,
    }
}

impl StatusReport {
    pub(crate) fn to_markdown(&self) -> String {
        let mut lines = vec![
            "## Workspace".to_string(),
            String::new(),
            markdown_rows(&["Field", "Value"], &self.workspace),
            String::new(),
            "## Model".to_string(),
            String::new(),
            markdown_rows(&["Field", "Value"], &self.model),
        ];

        if !self.openai.is_empty() {
            lines.extend([
                String::new(),
                markdown_rows(&["OpenAI setting", "Value"], &self.openai),
            ]);
        }

        if !self.capabilities.is_empty() {
            lines.extend([
                String::new(),
                "## Capabilities".to_string(),
                String::new(),
                markdown_rows(&["Field", "Value"], &self.capabilities),
            ]);
        }

        lines.extend([
            String::new(),
            "## Checks".to_string(),
            String::new(),
            markdown_rows(&["Check", "State"], &self.checks),
            String::new(),
        ]);

        if self.warnings.is_empty() {
            lines.push("No warnings - setup looks sound for this model.".to_string());
        } else {
            lines.push("## Warnings".to_string());
            lines.push(String::new());
            for warn in &self.warnings {
                lines.push(format!("- {warn}"));
            }
        }

        lines.join("\n")
    }
}

fn markdown_rows(headers: &[&str; 2], rows: &[StatusRow]) -> String {
    let mut lines = vec![
        format!("| {} |", headers.join(" | ")),
        "| --- | --- |".to_string(),
    ];
    for row in rows {
        lines.push(format!(
            "| {} | {} |",
            markdown_cell(&row.field),
            markdown_cell(&row.value)
        ));
    }
    lines.join("\n")
}

fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', "<br>")
}

fn max_tokens_label(max_tokens: Option<u32>, provider: Option<Provider>, is_local: bool) -> String {
    match max_tokens {
        Some(m) => m.to_string(),
        None if provider == Some(Provider::OpenAi) && is_local => "8192 (local floor)".to_string(),
        None => "provider default".to_string(),
    }
}

// There is no `ModelProvider` enum any more. It existed to distinguish "no
// model" from "a model whose provider string did not parse"; the second state
// cannot occur once a selection is a `ModelRef`, so `Option<Provider>` says
// everything there is to say.

fn warnings(
    cfg: &Config,
    provider: Option<Provider>,
    is_local: bool,
    has_key: bool,
    temp: f64,
    grounding_on: bool,
) -> Vec<String> {
    let mut warns = Vec::new();
    if provider.is_none() {
        warns.push(
            "No model configured; choose one with /model before starting a turn.".to_string(),
        );
    }
    let Some(provider) = provider else {
        if !grounding_on {
            warns.push(
                "Grounding is off; read-before-claim and execution-feedback guards are inactive."
                    .to_string(),
            );
        }
        return warns;
    };
    let provider_id = provider.as_str();

    if !has_key && !is_local {
        warns.push(format!(
            "No API key for `{provider_id}`; cloud calls will fail. Set it in /model."
        ));
    }
    if provider == Provider::OpenAi && is_local {
        if cfg.constrain_tools(Provider::OpenAi).unwrap_or(false) {
            warns.push(
                "Local OpenAI endpoint has strict tools on; some servers reject strict schema mode."
                    .to_string(),
            );
        }
        if cfg.provider_extra_body(Provider::OpenAi).is_none() {
            warns.push(
                "No grammar or guided decoding is configured for the local endpoint; weak models may emit malformed tool calls."
                    .to_string(),
            );
        }
    }
    if temp > 0.5 {
        warns.push(format!(
            "Temperature {temp} is high for tool/code work; weak models are more reliable around 0.2-0.3."
        ));
    }
    if !grounding_on {
        warns.push(
            "Grounding is off; read-before-claim and execution-feedback guards are inactive."
                .to_string(),
        );
    }
    warns
}

#[derive(Default)]
struct WorkspaceStatus {
    cwd_name: Option<String>,
    branch: Option<String>,
    clean: Option<bool>,
    language: Option<String>,
}

impl WorkspaceStatus {
    fn detect(workspace: Option<PathBuf>, language: Option<String>) -> Self {
        let cwd_name = workspace
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .map(str::to_string);
        let (branch, clean) = workspace
            .as_deref()
            .and_then(git_status)
            .map_or((None, None), |(branch, clean)| (Some(branch), Some(clean)));

        Self {
            cwd_name,
            branch,
            clean,
            language,
        }
    }

    fn git_label(&self) -> String {
        match (&self.branch, self.clean) {
            (Some(branch), Some(true)) => format!("{branch} (clean)"),
            (Some(branch), Some(false)) => format!("{branch} (changes)"),
            (Some(branch), None) => branch.clone(),
            (None, _) => "not a git worktree".to_string(),
        }
    }
}

async fn detect_workspace_status(
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace: Option<PathBuf>,
) -> WorkspaceStatus {
    tokio::task::spawn_blocking(move || {
        let language = code_intelligence.and_then(|backend| backend.primary_language());
        WorkspaceStatus::detect(workspace, language)
    })
    .await
    .unwrap_or_default()
}

fn default_endpoint(provider: Provider) -> String {
    format!("{provider} cloud (default)")
}

/// Best-effort git branch and cleanliness for the active workspace. Using git
/// itself handles linked worktrees and workspace roots below the repository
/// root without hand-walking `.git` internals.
fn git_status(dir: &Path) -> Option<(String, bool)> {
    let branch = std::process::Command::new("git")
        .current_dir(dir)
        .args(["branch", "--show-current"])
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    let branch = String::from_utf8(branch.stdout).ok()?;
    let branch = match branch.trim() {
        "" => "detached HEAD".to_string(),
        branch => branch.to_string(),
    };
    let clean = std::process::Command::new("git")
        .current_dir(dir)
        .args(["status", "--porcelain"])
        .output()
        .ok()
        .filter(|out| out.status.success())?
        .stdout
        .is_empty();
    Some((branch, clean))
}

#[cfg(test)]
mod tests {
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

        async fn ast_search(
            &self,
            _request: AstSearchRequest,
        ) -> Result<serde_json::Value, String> {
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
        cfg.providers.entry(Provider::OpenAi).or_default().base_url =
            Some("http://localhost:11434/v1".to_string());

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
            "reasoning is the thinking capability's row"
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
}
