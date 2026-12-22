//! Shared `/status` report for terminal and headless frontends.
//!
//! ACP/headless clients get Markdown because they collapse single newlines in
//! plain text. The TUI uses the structured rows below for native panels.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::program_path::no_window;
use capabilities_core::CodeIntelligence;
pub use capabilities_core::StatusRow;
use capabilities_core::{shell_program, ShellProgramError};
use config::Config;
use model::{BackendProtocol, ModelRef, ProviderName};

/// The sheet's note when the report has no warning.
pub const NO_WARNINGS_NOTE: &str = "No warnings: the setup looks sound for this model.";
/// The sheet's note when it has some.
pub const WARNINGS_NOTE: &str = "Warnings: fix these for the model to work as it should.";
/// What a sheet says when the agent is not there to ask for the report.
pub const AGENT_STOPPED: &str = "Status is unavailable because the agent stopped.";
/// What a sheet says when the agent took the ask and never answered.
pub const AGENT_NOT_ANSWERING: &str = "Status is unavailable because the agent stopped responding.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub workspace: Vec<StatusRow>,
    pub model: Vec<StatusRow>,
    /// The model's engine and limits, each with its source
    /// ([`crate::present::model_fact_rows`]); empty with no model.
    pub limits: Vec<StatusRow>,
    pub openai: Vec<StatusRow>,
    /// Rows the loaded capabilities contribute through
    /// `Capability::status_rows`, in registration order, after the SDK's
    /// own rows for the session: `reasoning` (its effort) and `profile`.
    pub capabilities: Vec<StatusRow>,
    pub checks: Vec<StatusRow>,
    pub warnings: Vec<String>,
}

pub async fn format_status_report(
    cfg: &Config,
    selected_model: Option<&ModelRef>,
    loaded_capabilities: usize,
    capability_rows: Vec<StatusRow>,
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace_dirs: &[PathBuf],
) -> String {
    status_report(
        cfg,
        selected_model,
        loaded_capabilities,
        capability_rows,
        code_intelligence,
        workspace_dirs,
    )
    .await
    .to_markdown()
}

/// The `api key` row: whether the provider has one, and the variable it comes
/// from when that is its `api_key_env` (never the value). A variable that is
/// named but not set says so when there is no key at all.
fn api_key_label(cfg: &Config, provider: Option<&ProviderName>, has_key: bool) -> String {
    let Some(provider) = provider else {
        return "n/a".to_string();
    };
    // A key lulu holds or the keyring has and will not use (a project config moved
    // where it goes, the entry is for another address) says so in the words every
    // frontend shares (`present::KeyNotUsed`), before anything about a variable
    // ("is not set" would be untrue). A key that IS in use (a set variable) wins.
    if !has_key {
        if let Some(why) = crate::present::KeyNotUsed::of(cfg, provider) {
            return why.fact().to_string();
        }
    }
    api_key_words(
        cfg.key_from_variable(provider),
        cfg.key_variable(provider),
        has_key,
    )
}

/// The words of the `api key` row: `from_variable` is the variable the key comes
/// from now, `named` the one `api_key_env` names (valid), `has_key` whether any
/// source gave one.
fn api_key_words(from_variable: Option<&str>, named: Option<&str>, has_key: bool) -> String {
    if let Some(variable) = from_variable {
        return format!("set from ${variable}");
    }
    match (has_key, named) {
        (true, _) => "set".to_string(),
        (false, Some(variable)) => format!("not set (${variable} is not set)"),
        (false, None) => "not set".to_string(),
    }
}

/// The `keyring` row: whether provider keys can be kept in the OS keyring, or
/// that it is off by the person's choice (`key_store: env`, or
/// `LULU_KEYRING=memory`), which is not the same as a machine that has none
/// (`LULU_KEYRING=unavailable` stands in for one and says `unavailable`).
pub(crate) fn keyring_label(cfg: &Config) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    if let Some(why) = cfg.keyring_off_words() {
        Cow::Owned(format!("off ({why}; keys come from the environment)"))
    } else if cfg.keyring_unavailable() {
        Cow::Borrowed("unavailable (keys come from the environment)")
    } else {
        Cow::Borrowed("available")
    }
}

/// The `shell` row: the program commands run with, or why none can.
fn shell_row(shell: Result<String, ShellProgramError>) -> StatusRow {
    StatusRow::new("shell", shell.unwrap_or_else(|error| error.to_string()))
}

/// The `keyring service` row: where provider keys are kept, for a client that
/// uses the OS keyring (every home has a service of its own).
pub(crate) fn keyring_service_label(cfg: &Config) -> String {
    cfg.held_keys
        .keyring_service
        .clone()
        .unwrap_or_else(|| "none (keys are not kept in the OS keyring)".to_string())
}

pub async fn status_report(
    cfg: &Config,
    selected_model: Option<&ModelRef>,
    loaded_capabilities: usize,
    capability_rows: Vec<StatusRow>,
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace_dirs: &[PathBuf],
) -> StatusReport {
    // The live selection wins; fall back to config when the agent has none.
    let selected_model = selected_model.or(cfg.model.as_ref());
    let provider = selected_model.map(|reference| &reference.provider);
    let protocol = provider.and_then(|provider| cfg.protocol_of(provider));

    let base_url = provider.and_then(|provider| cfg.provider_base_url(provider));
    let is_local = base_url.is_some();
    let has_key = provider.is_some_and(|provider| cfg.api_key(provider).is_some());
    let settings = selected_model
        .map(|reference| cfg.model_settings(reference))
        .unwrap_or_default();
    let grounding_on = cfg.capability_enabled("grounding");
    let temp = settings
        .temperature
        .unwrap_or(config::AGENT_DEFAULT_TEMPERATURE);
    let workspace =
        detect_workspace_status(code_intelligence, workspace_dirs.first().cloned()).await;
    let git_label = workspace.git_label();
    let caps_label = loaded_capabilities.to_string();
    let endpoint_label = base_url
        .as_deref()
        .map(str::to_string)
        .or_else(|| protocol.map(default_endpoint))
        .unwrap_or_else(|| "n/a".to_string());
    let temp_label = temp.to_string();
    let max_tokens = max_tokens_label(settings.max_tokens);

    let mut workspace_rows = vec![StatusRow::new(
        "cwd",
        workspace.cwd_name.unwrap_or_else(|| "unknown".to_string()),
    )];
    workspace_rows.extend(project_rows(cfg, workspace_dirs));
    workspace_rows.extend([
        StatusRow::new("git", git_label),
        StatusRow::new(
            "language",
            workspace.language.unwrap_or_else(|| "unknown".to_string()),
        ),
        StatusRow::new("capabilities", caps_label),
        // Where the config, sessions and logs live: a sandboxed run's user
        // must see it (`--home`, `LULU_HOME`).
        StatusRow::new(
            "home",
            crate::present::folder(
                config::StorageDirs::lulu_home().root(),
                std::env::home_dir().as_deref(),
            ),
        ),
    ]);

    // Windows runs commands with Git Bash, which may not be there.
    if cfg!(windows) {
        workspace_rows.push(shell_row(shell_program()));
    }

    // `ModelRef` cannot carry an empty id, so the former "invalid" / "unset"
    // rows describe a state that no longer exists. Either there is a selection
    // or there is not; its provider may still be one nothing configures, which
    // the provider row says.
    let model_rows = if let Some(reference) = selected_model {
        vec![
            StatusRow::new("id", reference.to_string()),
            StatusRow::new(
                "provider",
                provider_label(&reference.provider, protocol, cfg),
            ),
            StatusRow::new("model", reference.id.as_str()),
            StatusRow::new("endpoint", endpoint_label),
            StatusRow::new("api key", api_key_label(cfg, provider, has_key)),
            StatusRow::new("keyring", keyring_label(cfg).into_owned()),
            StatusRow::new("keyring service", keyring_service_label(cfg)),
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
            StatusRow::new("keyring", keyring_label(cfg).into_owned()),
            StatusRow::new("keyring service", keyring_service_label(cfg)),
            StatusRow::new("temperature", "n/a"),
            StatusRow::new("max tokens", "n/a"),
        ]
    };

    let openai_rows = if let (Some(provider), Some(BackendProtocol::OpenAi)) = (provider, protocol)
    {
        let strict = cfg
            .constrain_tools(provider)
            .unwrap_or_else(|| providers::strict_tools_default(is_local));
        let guided = cfg.provider_extra_body(provider).is_some();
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

    let limits_rows = selected_model.map_or_else(Vec::new, |reference| {
        crate::present::model_fact_rows(&crate::bundle::model_facts::ModelFacts::for_model(
            reference, cfg,
        ))
    });

    let checks_rows = vec![StatusRow::new(
        "grounding",
        if grounding_on { "on" } else { "off" },
    )];

    let selected = Selected {
        provider,
        protocol,
        is_local,
        has_key,
    };
    let warnings = warnings(cfg, &selected, temp, grounding_on);

    StatusReport {
        workspace: workspace_rows,
        model: model_rows,
        limits: limits_rows,
        openai: openai_rows,
        capabilities: capability_rows,
        checks: checks_rows,
        warnings,
    }
}

impl StatusReport {
    /// The report as a sheet shows it (the TUI's `/status`, the app's): each
    /// group's heading and its facts, in the order every frontend lists them.
    /// A group with no fact (the engine's limits with no model, `OpenAI`'s settings
    /// on another protocol) has no rows to show.
    #[must_use]
    pub fn groups(&self) -> [(&'static str, &[StatusRow]); 6] {
        [
            ("Project", &self.workspace),
            ("Model", &self.model),
            ("Limits", &self.limits),
            ("OpenAI", &self.openai),
            ("Capabilities", &self.capabilities),
            ("Checks", &self.checks),
        ]
    }

    /// The line under a sheet of the report: whether the setup has warnings.
    #[must_use]
    pub fn note(&self) -> &'static str {
        if self.warnings.is_empty() {
            NO_WARNINGS_NOTE
        } else {
            WARNINGS_NOTE
        }
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let mut lines = vec![
            "## Project".to_string(),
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

        if !self.limits.is_empty() {
            lines.extend([
                String::new(),
                "## Limits".to_string(),
                String::new(),
                markdown_rows(&["Field", "Value"], &self.limits),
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

/// The `project` and `sources` rows, when the session's folder (the first of
/// `workspace_dirs`) finds a project the user defined
/// ([`crate::commands::project::Project::find`]); none for an implicit one, so a
/// folder with no project shows what it always did. The sources are the
/// folders the session works in, as the io capability holds them.
fn project_rows(cfg: &Config, workspace_dirs: &[PathBuf]) -> Vec<StatusRow> {
    let Some(folder) = workspace_dirs.first() else {
        return Vec::new();
    };
    let project = crate::commands::project::Project::find(cfg, folder);
    if !project.defined {
        return Vec::new();
    }
    vec![
        StatusRow::new("project", project.name),
        StatusRow::new(
            "sources",
            crate::present::sources(workspace_dirs, std::env::home_dir().as_deref()),
        ),
    ]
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

pub(crate) fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', "<br>")
}

/// A configured `max_tokens`, or `auto`: each request asks for the reply the
/// window has room for (`capabilities_core::budget::WindowPlan`).
fn max_tokens_label(max_tokens: Option<u32>) -> String {
    max_tokens.map_or_else(
        || "auto (sized to the window)".to_string(),
        |model| model.to_string(),
    )
}

// There is no `ModelProvider` enum any more. It existed to distinguish "no
// model" from "a model whose provider string did not parse"; the second state
// cannot occur once a selection is a `ModelRef`, so `Option<&ProviderName>` says
// everything there is to say (its protocol may still be unresolved).

/// `Groq (openai-compatible)`: the provider's name and the protocol it speaks,
/// `(no protocol)` when its entry names none, or `(not configured)` when it
/// has no entry at all.
fn provider_label(
    provider: &ProviderName,
    protocol: Option<BackendProtocol>,
    cfg: &Config,
) -> String {
    match protocol {
        Some(protocol) => format!("{provider} ({protocol})"),
        None if cfg.providers.contains_key(provider) => format!("{provider} (no protocol)"),
        None => format!("{provider} (not configured)"),
    }
}

/// The provider the report is about, as it read it: its name (`None` with
/// no model chosen), the protocol it speaks, whether it is local and whether
/// it has a key.
struct Selected<'a> {
    provider: Option<&'a ProviderName>,
    protocol: Option<BackendProtocol>,
    is_local: bool,
    has_key: bool,
}

fn warnings(cfg: &Config, selected: &Selected<'_>, temp: f64, grounding_on: bool) -> Vec<String> {
    let Selected {
        provider,
        protocol,
        is_local,
        has_key,
    } = *selected;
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
    if let Err(why) = providers::resolver::protocol_for(provider, cfg) {
        warns.push(format!("Provider `{provider}` cannot be used: {why}."));
    }

    if !has_key && !is_local {
        let fix = if cfg.keyring_unavailable() {
            cfg.keyring_unavailable_note(provider)
        } else if let Some(why) = crate::present::KeyNotUsed::of(cfg, provider) {
            why.advice().to_string()
        } else {
            "Set it in /provider.".to_string()
        };
        warns.push(format!(
            "No API key for `{provider}`; cloud calls will fail. {fix}"
        ));
    }
    if protocol == Some(BackendProtocol::OpenAi) && is_local {
        if cfg
            .constrain_tools(provider)
            .unwrap_or_else(|| providers::strict_tools_default(is_local))
        {
            warns.push(
                "Local OpenAI endpoint has strict tools on; some servers reject strict schema mode."
                    .to_string(),
            );
        }
        if cfg.provider_extra_body(provider).is_none() {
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

fn default_endpoint(protocol: BackendProtocol) -> String {
    format!("{} cloud (default)", protocol.as_str())
}

/// Best-effort git branch and cleanliness for the active workspace. Using git
/// itself handles linked worktrees and workspace roots below the repository
/// root without hand-walking `.git` internals.
fn git_status(dir: &Path) -> Option<(String, bool)> {
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        command
            .current_dir(dir)
            .args(["-c", "core.fsmonitor=false"])
            .args(args);
        no_window(&mut command);
        command.output().ok().filter(|out| out.status.success())
    };
    let branch = git(&["branch", "--show-current"])?;
    let branch = String::from_utf8(branch.stdout).ok()?;
    let branch = match branch.trim() {
        "" => "detached HEAD".to_string(),
        branch => branch.to_string(),
    };
    let clean = git(&["status", "--porcelain"])?.stdout.is_empty();
    Some((branch, clean))
}

#[cfg(test)]
mod tests;
