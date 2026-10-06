//! `lulu engine check`: point lulu at one server and
//! print what it found; with `--record <dir>`, save every answer as live
//! fixtures (`<dir>/<engine>/`) in the layout the adapters' tests read. This
//! is what the live checks on other machines run.

use std::path::{Path, PathBuf};

use agent::model::{Limit, ModelError, ModelRef};
use agent::providers::engine::check::{
    recording_files, CountCheck, EngineFound, EngineReport, OverflowCheck,
};
use anyhow::{anyhow, Context, Result};

/// Run the check for `model` (else the configured model), against
/// `base_url` when given (else the provider section's), and print the report
/// to stdout.
pub(crate) async fn run(
    model: Option<ModelRef>,
    base_url: Option<String>,
    record: Option<PathBuf>,
) -> Result<std::process::ExitCode> {
    let mut cfg = agent::config::load_config();
    // The provider's key is in the OS keyring (only providers the global file
    // marks are asked); fetch it off the async workers.
    cfg = tokio::task::spawn_blocking(move || {
        let source = crate::boot_keys::KeySource::from_env();
        if let Some(warning) = source.warning() {
            eprintln!("{warning}");
        }
        agent::credentials::hydrate_keys(&mut cfg, source.store.as_ref());
        cfg
    })
    .await
    .map_err(|error| anyhow!("fetching provider keys failed unexpectedly: {error}"))?;
    let reference = model.or_else(|| cfg.model.clone()).ok_or_else(|| {
        anyhow!("no model to check: pass -m provider:model or set `model` in config")
    })?;
    if let Some(url) = base_url {
        cfg.providers
            .entry(reference.provider.clone())
            .or_default()
            .base_url = Some(url);
    }
    let endpoint = agent::providers::resolver::resolved_base_url(&reference.provider, &cfg);
    let report = agent::providers::check_model_engine(&reference, &cfg)
        .await
        .map_err(|error| anyhow!(error))?;
    let mut out = report_lines(&reference, &endpoint, &report);
    if let Some(dir) = record {
        let written = write_recording(&dir, &report)?;
        out.push(format!(
            "  recorded   {written} files in {}",
            dir.join(report.engine.as_str()).display()
        ));
    }
    println!("{}", out.join("\n"));
    Ok(std::process::ExitCode::SUCCESS)
}

/// The report, one line per finding.
fn report_lines(reference: &ModelRef, endpoint: &str, report: &EngineReport) -> Vec<String> {
    let how = match report.how {
        EngineFound::Detected => "detected",
        EngineFound::Configured => "named in config",
        EngineFound::OfficialCloud => "the official endpoint",
    };
    let version = report.version.as_deref().unwrap_or("unknown");
    let limit = |limit: Option<Limit>| {
        limit.map_or_else(
            || "unknown".to_string(),
            |limit| format!("{} tokens ({})", limit.tokens, limit.source.as_str()),
        )
    };
    let limits = report.limits.unwrap_or(agent::model::ModelLimits::UNKNOWN);
    let count = match &report.count {
        CountCheck::NoEndpoint => "no count endpoint for this protocol".to_string(),
        CountCheck::Counted { path, tokens } => {
            format!("{tokens} tokens for a one-line request (POST /{path})")
        }
        CountCheck::Failed {
            path,
            status: Some(status),
        } => format!("POST /{path} answered HTTP {status}, with no count"),
        CountCheck::Failed { path, status: None } => {
            format!("no answer from POST /{path} in time")
        }
    };
    let overflow = match &report.overflow {
        OverflowCheck::Skipped(reason) => format!("not sent: {reason}"),
        OverflowCheck::Rejected {
            words,
            status,
            error,
        } => format!(
            "{words} words refused (HTTP {status}): {}",
            refusal(error)
        ),
        OverflowCheck::Accepted {
            words,
            status,
            prompt_tokens,
        } => match prompt_tokens {
            Some(tokens) => format!(
                "{words} words accepted (HTTP {status}), read as {tokens} tokens: it may cut a prompt silently"
            ),
            None => format!(
                "{words} words accepted (HTTP {status}): it may cut a prompt silently"
            ),
        },
        OverflowCheck::NoAnswer => "no answer".to_string(),
    };
    vec![
        format!(
            "  server     {endpoint} ({} protocol)",
            reference.provider.as_str()
        ),
        format!(
            "  engine     {} ({how}), version {version}",
            report.engine.label()
        ),
        format!("  model      {}", reference.id),
        format!("  window     {}", limit(limits.window)),
        format!("  input      {}", limit(limits.input)),
        format!("  output cap {}", limit(limits.output_cap)),
        format!("  count      {count}"),
        format!("  overflow   {overflow}"),
    ]
}

/// How lulu reads a refusal of the oversized request.
fn refusal(error: &ModelError) -> String {
    match error {
        ModelError::ContextOverflow {
            window: Some(window),
        } => format!("read as a context overflow, naming a window of {window} tokens"),
        ModelError::ContextOverflow { window: None } => {
            "read as a context overflow, naming no window".to_string()
        }
        ModelError::ServerOutOfMemory { .. } => "read as the server out of memory".to_string(),
        other => format!("not read as an overflow: {other}"),
    }
}

/// Write the recording under `dir`; the number of answers saved.
fn write_recording(dir: &Path, report: &EngineReport) -> Result<usize> {
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    for (relative, contents) in recording_files(report, &date) {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        std::fs::write(&path, contents).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(report.recorded.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent::model::{Engine, LimitSource, ModelLimits};

    #[test]
    fn the_report_names_each_finding_and_its_source() {
        let reference = ModelRef {
            provider: agent::ProviderName::openai(),
            id: "qwen3-coder:30b".to_string(),
        };
        let report = EngineReport {
            endpoint: "http://127.0.0.1:11434/v1".to_string(),
            model: "qwen3-coder:30b".to_string(),
            engine: Engine::Ollama,
            how: EngineFound::Detected,
            version: Some("0.35.0".to_string()),
            limits: Some(ModelLimits::with_window(32_768, LimitSource::Engine)),
            count: CountCheck::NoEndpoint,
            overflow: OverflowCheck::Accepted {
                words: 32_769,
                status: 200,
                prompt_tokens: Some(32_768),
            },
            recorded: Vec::new(),
        };
        let lines = report_lines(&reference, "http://127.0.0.1:11434/v1", &report).join("\n");
        for expected in [
            "server     http://127.0.0.1:11434/v1 (openai protocol)",
            "engine     Ollama (detected), version 0.35.0",
            "window     32768 tokens (engine)",
            "input      unknown",
            "count      no count endpoint for this protocol",
            "32769 words accepted (HTTP 200), read as 32768 tokens",
        ] {
            assert!(lines.contains(expected), "{expected:?} in\n{lines}");
        }
        assert_eq!(
            refusal(&ModelError::ContextOverflow {
                window: Some(8_192)
            }),
            "read as a context overflow, naming a window of 8192 tokens"
        );
    }
}
