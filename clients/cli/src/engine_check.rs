//! `lulu engine check`: point lulu at one server and
//! print what it found; with `--record <dir>`, save every answer as live
//! fixtures (`<dir>/<engine>/`) in the layout the adapters' tests read. This
//! is what the live checks on other machines run.

use std::path::{Path, PathBuf};

use agent::model::{Limit, ModelError, ModelRef};
use agent::providers::engine::check::{
    recording_files, CountCheck, EngineFound, EngineReport, OverflowCheck,
};
use agent::providers::engine::effort_sweep::{
    reasoning_reading, shows_off_switch_shape, sweep_recording_files, EffortOutcome, EffortSweep,
    ReasoningReading, SWEEP_LEVELS,
};
use anyhow::{anyhow, Context, Result};

/// Run the check for `model` (else the configured model), against
/// `base_url` when given (else the provider section's), and print the report
/// to stdout.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) async fn run(
    model: Option<ModelRef>,
    base_url: Option<String>,
    record: Option<PathBuf>,
    efforts: bool,
) -> Result<std::process::ExitCode> {
    let cfg = agent::config::load_config();
    // The user's own config alone: where a held key was given to go.
    let global = agent::config::load_global_config();
    // The provider's key is in the OS keyring (only providers the global file
    // marks are asked); fetch it off the async workers.
    let source = crate::key_source::from_env().selecting(model.clone());
    for warning in source.warnings() {
        eprintln!("{warning}");
    }
    let (mut cfg, global) = agent::boot_keys::hydrate_pair_off_thread(
        cfg,
        global,
        source,
        agent::boot_keys::HEADLESS_WAIT,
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
    for notice in agent::boot_keys::withheld_key_notices(&cfg, &global, None) {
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
    // Seven requests that spend tokens: only when asked.
    let sweep = if efforts {
        Some(
            agent::providers::sweep_model_efforts(&reference, &cfg, &report)
                .await
                .map_err(|error| anyhow!(error))?,
        )
    } else {
        None
    };
    if let Some(sweep) = &sweep {
        out.extend(sweep_lines(sweep));
    }
    if let Some(dir) = record {
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let mut files = recording_files(&report, &date);
        if let Some(sweep) = &sweep {
            files.extend(sweep_recording_files(sweep, &date));
        }
        write_recording(&dir, &files)?;
        // The answers saved (each also has its sidecar), as it always said.
        let written = report.recorded.len() + sweep.as_ref().map_or(0, |s| s.recorded.len());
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

/// The effort sweep, one line per level and then what it says. A refusal's
/// words come from the server (`printable` cleans them), cut to one line.
fn sweep_lines(sweep: &EffortSweep) -> Vec<String> {
    let mut lines = vec![
        "  efforts    one fixed prompt at every level, one model: repeat on a second model \
         (another template) before recording an engine-level answer"
            .to_string(),
        "  level      result    reasoning tokens  reasoning chars  answer chars  time".to_string(),
    ];
    let mut accepted = Vec::new();
    let mut refused = Vec::new();
    let mut silent = Vec::new();
    for probe in &sweep.probes {
        let seconds = probe.elapsed.as_secs_f32();
        let line = match &probe.outcome {
            EffortOutcome::Accepted(reading) => {
                accepted.push(probe.level);
                let tokens = reading
                    .reasoning_tokens
                    .map_or_else(|| "not reported".to_string(), |tokens| tokens.to_string());
                format!(
                    "  {:<10} accepted  {tokens:<17} {:<16} {:<13} {seconds:.1}s",
                    probe.level, reading.reasoning_chars, reading.answer_chars
                )
            }
            EffortOutcome::Rejected { status, body } => {
                refused.push(probe.level);
                let words: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
                let words: String = words.chars().take(160).collect();
                format!("  {:<10} refused   HTTP {status}: {words}", probe.level)
            }
            EffortOutcome::NoAnswer => {
                silent.push(probe.level);
                format!(
                    "  {:<10} no answer  no reply within the probe's time, or the connection failed \
                     ({seconds:.0}s)",
                    probe.level
                )
            }
        };
        lines.push(line);
    }
    let reading = match reasoning_reading(&sweep.probes) {
        ReasoningReading::TooFew => {
            "too few levels accepted to compare (it takes four: with fewer, noise alone often \
             looks like a trend)"
        }
        ReasoningReading::NoReasoning => {
            "no reasoning above a blank was seen at any accepted level (under 8 tokens or 32 \
             characters counts as none): the model may not think, or its thinking comes in a \
             field lulu does not read"
        }
        ReasoningReading::Unchanged => {
            "the reasoning did not change with the level: the engine may ignore the hint"
        }
        ReasoningReading::Changed => {
            "the reasoning rose or fell with the level, or stepped between its low and high \
             levels: the engine reads it"
        }
        ReasoningReading::Inconclusive if shows_off_switch_shape(&sweep.probes) => {
            "the lowest accepted level did less reasoning, and every level above it did the same: \
             that is the shape of an off switch, but one sample of the lowest level cannot tell \
             a switch from a model that sometimes thinks less; repeat the sweep"
        }
        ReasoningReading::Inconclusive => {
            "the reasoning differs between levels with no trend through them: one sample per \
             level cannot tell noise from a response; repeat the sweep or compare means"
        }
        ReasoningReading::ReplyChanged => {
            "no reasoning shows, but the length of the reply rose or fell with the level: the \
             engine reads it, and its thinking is not returned"
        }
    };
    lines.push(format!("  reading    {reading}"));
    lines.push(format!("  accepted   {}", or_none(&accepted)));
    lines.push(format!("  refused    {}", or_none(&refused)));
    if !silent.is_empty() {
        lines.push(format!("  no answer  {}", or_none(&silent)));
    }
    lines.push(format!(
        "  probed     {} (the engine's refusals name what it takes; \
         a level it accepts and ignores shows only in the reading)",
        SWEEP_LEVELS.join(", ")
    ));
    lines
}

fn or_none(levels: &[&str]) -> String {
    if levels.is_empty() {
        "none".to_string()
    } else {
        levels.join(", ")
    }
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

/// Write the recording `files` (path under `dir`, contents) under `dir`.
fn write_recording(dir: &Path, files: &[(String, String)]) -> Result<()> {
    for (relative, contents) in files {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        std::fs::write(&path, contents).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(())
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

    /// The sweep prints one line per level, the refusal's words on one line
    /// with no control byte, and a reading with the levels it split into.
    #[test]
    fn the_sweep_names_each_level_and_what_it_means() {
        let sweep = sweep_of(&[0, 100, 400, 1_500], true);
        let printed = printable(&sweep_lines(&sweep));
        for expected in [
            "none       accepted  0",
            "minimal    accepted  100",
            "low        accepted  400",
            "high       refused   HTTP 400: Unexpected reasoning effort high. Supported: [31mxhigh",
            "reading    the reasoning rose or fell with the level, or stepped between its low and \
             high levels: the engine reads it",
            "accepted   none, minimal, low, medium",
            "refused    high",
        ] {
            assert!(printed.contains(expected), "{expected:?} in\n{printed}");
        }
        assert!(!printed.contains('\x1b'), "{printed:?}");
    }

    /// The other readings: a spread with no trend says one sample cannot tell
    /// (never that the engine reads the level), a flat one that it may ignore
    /// it, and fewer than four accepted levels that there are too few.
    #[test]
    fn the_sweep_reading_never_calls_noise_a_response() {
        let reading = |amounts: &[u64]| {
            let printed = printable(&sweep_lines(&sweep_of(amounts, false)));
            printed
                .lines()
                .find(|line| line.starts_with("  reading"))
                .expect("a reading line")
                .to_string()
        };
        // The reasoning characters oMLX returned for an engine that ignores the level.
        let noisy = reading(&[2_276, 1_936, 3_233, 1_503, 2_008, 2_988, 2_497]);
        assert!(
            noisy.contains(
                "one sample per level cannot tell noise from a response; repeat the sweep or \
                 compare means"
            ),
            "{noisy}"
        );
        assert!(!noisy.contains("the engine reads it"), "{noisy}");
        let flat = reading(&[100, 110, 95, 105, 98, 102, 108]);
        assert!(flat.contains("the engine may ignore the hint"), "{flat}");
        let few = reading(&[100, 400, 1_500]);
        assert!(few.contains("too few levels accepted"), "{few}");
        // A token or two at the top levels is a blank, not a step: it says
        // nothing above a blank was seen, not that the engine reads the level.
        let blank = reading(&[0, 0, 0, 0, 0, 1, 1]);
        assert!(
            blank.contains("no reasoning above a blank was seen at any accepted level"),
            "{blank}"
        );
        assert!(!blank.contains("the engine reads it"), "{blank}");
    }

    /// A sweep over the levels of `SWEEP_LEVELS` in order, one accepted probe
    /// per amount of reasoning tokens; with `refuse_high`, `high` is refused
    /// and the amounts fill the other levels.
    fn sweep_of(amounts: &[u64], refuse_high: bool) -> EffortSweep {
        use agent::providers::engine::effort_sweep::{EffortProbe, Reading, SWEEP_LEVELS};
        use std::time::Duration;
        let mut amounts = amounts.iter();
        let mut probes = Vec::new();
        for level in SWEEP_LEVELS {
            if refuse_high && level == "high" {
                probes.push(EffortProbe {
                    level,
                    outcome: EffortOutcome::Rejected {
                        status: 400,
                        body: "Unexpected reasoning effort high.\n  Supported: \x1b[31mxhigh"
                            .into(),
                    },
                    elapsed: Duration::ZERO,
                });
            } else if let Some(&reasoning) = amounts.next() {
                probes.push(EffortProbe {
                    level,
                    outcome: EffortOutcome::Accepted(Reading {
                        completion_tokens: Some(reasoning + 4),
                        reasoning_tokens: Some(reasoning),
                        reasoning_chars: 0,
                        answer_chars: 2,
                    }),
                    elapsed: Duration::from_millis(1_500),
                });
            }
        }
        EffortSweep {
            endpoint: "http://h/v1".into(),
            model: "m".into(),
            engine: Engine::Vllm,
            version: None,
            probes,
            recorded: Vec::new(),
        }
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
