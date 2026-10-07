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
    let cfg = agent::config::load_config();
    // The user's own config alone: where a held key was given to go.
    let global = agent::config::load_global_config();
    // The provider's key is in the OS keyring (only providers the global file
    // marks are asked); fetch it off the async workers.
    let source = crate::boot_keys::KeySource::from_env().selecting(model.clone());
    if let Some(warning) = source.warning() {
        eprintln!("{warning}");
    }
    let (mut cfg, global) = crate::boot_keys::hydrate_pair_off_thread(
        cfg,
        global,
        source,
        crate::boot_keys::HEADLESS_WAIT,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    let reference = model.or_else(|| cfg.model.clone()).ok_or_else(|| {
        anyhow!("no model to check: pass -m provider:model or set `model` in config")
    })?;
    // `--base-url` is the same rule as a project config's address: the held key
    // goes only to the address it was given for.
    let withheld = base_url
        .as_deref()
        .is_some_and(|url| cfg.override_base_url(&reference.provider, &global, url));
    // A key a project config took away is said here too (after the flag, which
    // may have put its address back): without it the check would end in a
    // refusal nobody can explain.
    for notice in crate::boot_keys::withheld_key_notices(&cfg, &global, None) {
        eprintln!("{notice}");
    }
    if let (true, Some(url)) = (withheld, &base_url) {
        eprintln!("{}", key_not_sent_notice(&reference, &global, url));
    }
    let endpoint = agent::providers::resolver::resolved_base_url(&reference.provider, &cfg);
    let protocol = cfg
        .protocol_of(&reference.provider)
        .map_or("unknown", |protocol| protocol.as_str());
    let report = agent::providers::check_model_engine(&reference, &cfg)
        .await
        .map_err(|error| anyhow!(error))?;
    let mut out = report_lines(&reference, protocol, &endpoint, &report);
    if let Some(dir) = record {
        let written = write_recording(&dir, &report)?;
        out.push(format!(
            "  recorded   {written} files in {}",
            dir.join(report.engine.as_str()).display()
        ));
    }
    println!("{}", printable(&out));
    Ok(std::process::ExitCode::SUCCESS)
}

/// What `--base-url` says when it is not the address a held key was given for:
/// the key is not sent there (the rule of a project config, `Config::key_for_route`).
/// The address is the user's, the saved one comes from a file: both pass through
/// the sanitiser.
fn key_not_sent_notice(reference: &ModelRef, global: &agent::Config, url: &str) -> String {
    let provider = &reference.provider;
    let notice = match global.provider_base_url(provider) {
        Some(saved) => format!(
            "The key held for {provider} was given for {saved}, so it is not sent to {url}. \
             Run the check with --base-url {saved} to send it, or save {provider} with the \
             address in /provider."
        ),
        // No address is saved: the provider's own cloud, which no `--base-url`
        // value names.
        None => format!(
            "The key held for {provider} was given for its own cloud endpoint, so it is not \
             sent to {url}. Run the check without --base-url to send it, or save {provider} \
             with the address in /provider."
        ),
    };
    crate::sanitize::sanitize_text(&notice).into_owned()
}

/// The report, one line per finding; `protocol` is the one the provider speaks.
fn report_lines(
    reference: &ModelRef,
    protocol: &str,
    endpoint: &str,
    report: &EngineReport,
) -> Vec<String> {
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
        format!("  server     {endpoint} ({protocol} protocol)"),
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

/// The report as it is printed: the endpoint, the server's version and the
/// words of its refusal come from the network or a file, so no terminal control
/// byte of theirs reaches stdout.
fn printable(lines: &[String]) -> String {
    crate::sanitize::sanitize_text(&lines.join("\n")).into_owned()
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
    fn the_printed_report_carries_no_control_byte() {
        let reference = ModelRef {
            provider: agent::ProviderName::openai(),
            id: "m".to_string(),
        };
        let report = EngineReport {
            endpoint: String::new(),
            model: "m".to_string(),
            engine: Engine::Ollama,
            how: EngineFound::Detected,
            version: Some("0.1\x1b]0;pwned\x07".to_string()),
            limits: None,
            count: CountCheck::NoEndpoint,
            overflow: OverflowCheck::NoAnswer,
            recorded: Vec::new(),
        };
        let lines = report_lines(&reference, "openai", "http://h/\x1b[2J", &report);
        let printed = printable(&lines);
        assert!(printed.contains("http://h/[2J"), "{printed}");
        assert!(printed.contains("version 0.1]0;pwned"), "{printed}");
        assert!(!printed.contains(['\x1b', '\x07']), "{printed:?}");
    }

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
        let lines =
            report_lines(&reference, "openai", "http://127.0.0.1:11434/v1", &report).join("\n");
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

    /// The notice names both addresses and never passes a control byte on: the
    /// address is typed by the user, the saved one comes from a file.
    #[test]
    fn the_key_notice_names_both_addresses_and_is_sanitised() {
        let reference = ModelRef {
            provider: agent::ProviderName::new("Groq").unwrap(),
            id: "x".to_string(),
        };
        let mut global = agent::Config::default();
        global.providers.insert(
            reference.provider.clone(),
            agent::ProviderConfig {
                base_url: Some("http://saved.example/v1\u{1b}[31m".to_string()),
                ..Default::default()
            },
        );
        let notice = key_not_sent_notice(&reference, &global, "http://other.example/v1\u{7}");
        assert!(notice.starts_with("The key held for Groq was given for http://saved.example/v1"));
        assert!(notice.contains("is not sent to http://other.example/v1"));
        assert!(
            !notice.contains('\u{1b}') && !notice.contains('\u{7}'),
            "{notice:?}"
        );
    }

    /// A provider with no saved address (`openai` on its own cloud) has no value of
    /// `--base-url` that keeps the key: the notice says to run without the flag.
    #[test]
    fn the_key_notice_for_a_provider_on_its_own_cloud_says_to_drop_the_flag() {
        let reference = ModelRef {
            provider: agent::ProviderName::openai(),
            id: "x".to_string(),
        };
        let notice = key_not_sent_notice(
            &reference,
            &agent::Config::default(),
            "http://127.0.0.1:8080/v1",
        );
        assert!(notice.contains("its own cloud endpoint"), "{notice}");
        assert!(notice.contains("without --base-url"), "{notice}");
        assert!(!notice.contains("--base-url its own"), "{notice}");
    }
}
