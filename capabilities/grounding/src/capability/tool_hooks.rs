//! The grounding capability's tool gates, and what it records of each call
//! that ran.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use capabilities_core::{
    budget::WindowPlan, shell_cwd_now, CapabilityContext, ShellLineKind, ToolGate, ToolGates,
    ToolIdentity, ToolResultHooks,
};
use serde_json::Value;

use crate::claims::verify_hints;
use crate::ledger::extract_target;
use crate::ledger::reads::{Fingerprint, ShellView};
use crate::ledger::{Observation, SearchHits, ShellEffect};
use crate::limits::{truncate, MAX_TARGET_LEN};
use crate::prose::is_prose;
use crate::result_parse::{
    a_stage_failed, envelope_ok, is_running_job, job_end_command, parse_bash, parse_bash_output,
    parse_read_coverage, parse_search_files, parse_search_hits,
};
use crate::rules::missing_file::{listed_folders, parse_not_found, read_path, NotFound};
use crate::rules::unread_spill::norm_at;
use crate::shell_line::{shell_effect, shell_kind, writes_own_text};
use crate::shell_search::shell_search_counts;
use crate::spill_evidence::{read_excerpt_evidence, shell_output_evidence};

use super::GroundingCapability;

#[async_trait]
impl ToolGates for GroundingCapability {
    /// The read-before-edit gate (edit/write read-before-edit + read-only-test
    /// ACL). Abstains (`Proceed`) otherwise — and NEVER returns `Allow` (that
    /// would usurp the permission capability's authorization of writable
    /// tools); first-Deny-wins composition means a grounding `Deny` still
    /// stacks correctly with the permission gate.
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        self.snapshot_prose(ctx, name, args).await;
        match ToolIdentity::parse(name) {
            Some(tool) if tool.writes_file() => self.gate_write(
                tool,
                args,
                ctx.session
                    .workspace_dirs
                    .first()
                    .map_or(Path::new(""), PathBuf::as_path),
            ),
            _ => ToolGate::Proceed,
        }
    }

    /// The install gate (bash install slopsquat check). This can hit package
    /// registries, so it runs in the egress phase after deterministic gates and
    /// writable-tool approval have already succeeded.
    async fn before_tool_egress(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        match ToolIdentity::parse(name) {
            Some(ToolIdentity::Bash) => self.gate_install(ctx, args).await,
            _ => ToolGate::Proceed,
        }
    }
}

#[async_trait]
impl ToolResultHooks for GroundingCapability {
    /// Record the call's effective args + outcome into the ledger.
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        let tool = ToolIdentity::parse(name);
        let ShellCall {
            ended_job,
            shell,
            command,
        } = shell_line_of(tool, args, result);
        let (exit, diagnostic) = if shell {
            parse_bash(result)
        } else {
            (None, None)
        };
        let hits = tool
            .is_some_and(ToolIdentity::is_search)
            .then(|| parse_search_hits(result))
            .flatten();
        let LineEffect { effect, hints } = effect_and_hints(ctx, shell, command.as_deref(), exit);
        let ok = envelope_ok(result);
        let shell_hits = shell_hits_of(shell, ok, command.as_deref(), result);
        let coverage = (tool == Some(ToolIdentity::Read) && ok)
            .then(|| parse_read_coverage(result))
            .flatten();
        let wrote_shell = effect == ShellEffect::Wrote;
        let workspace = ctx
            .session
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_default();
        let CallTarget { target, missed } = target_and_miss(tool, args, ok, result, &workspace);
        // The end of a job is a `bash` call of the command it ran.
        let (name, target) = match &ended_job {
            Some(command) => (
                ToolIdentity::Bash.as_str(),
                Some(truncate(command, MAX_TARGET_LEN)),
            ),
            None => (name, target),
        };
        let obs = Observation {
            tool: name.to_string(),
            target,
            ok,
            unchanged: tool == Some(ToolIdentity::Write)
                && capabilities_core::is_unchanged_result(result),
            effect,
            hints,
            exit,
            diagnostic,
            hits,
            shell_hits,
        };
        let read_evidence = read_evidence_of(tool, &obs, result, &workspace);
        let shell_view = shell_view_of(ctx, tool, ended_job.is_some(), command.as_deref(), result);
        let read_path = (tool == Some(ToolIdentity::Read) && obs.ok)
            .then(|| obs.target.clone())
            .flatten();
        let landed_prose =
            (obs.ok && !obs.unchanged && tool.is_some_and(ToolIdentity::writes_file))
                .then(|| obs.target.clone())
                .flatten()
                .filter(|path| is_prose(path));
        let searched = (obs.ok && tool.is_some_and(ToolIdentity::is_search))
            .then(|| args.get("path").and_then(Value::as_str).map(str::to_string));
        let listed = (obs.ok && obs.exit == Some(0) && shell)
            .then(|| command.clone())
            .flatten();
        let read_key = {
            let mut ledger = self.lock();
            ledger.record(obs);
            if let (Some(coverage), Some(path)) = (coverage, &read_path) {
                ledger.note_read_span(path, coverage);
            }
            // What the model looked at after a miss: a search of the folder
            // or one that hit in it, a listing of it.
            if ledger.reads.has_unlooked_misses() {
                if let Some(path) = &searched {
                    ledger.note_search(path.as_deref(), &parse_search_files(result));
                }
                if let Some(command) = &listed {
                    let cwd = shell_cwd_now(ctx).unwrap_or_else(|| ledger.workspace.clone());
                    ledger.reads.note_listing(&listed_folders(command, &cwd));
                }
            }
            if let Some((not_found, asked)) = &missed {
                ledger.note_miss(asked, &not_found.suggested, not_found.folder.as_deref());
            }
            if let Some(view) = shell_view {
                ledger.reads.shell_views.push(view);
            }
            if let Some(ReadEvidence { path, excerpts }) = read_evidence {
                ledger
                    .reads
                    .read_excerpts
                    .entry(path)
                    .or_default()
                    .extend(excerpts);
            }
            // The prose this call wrote: a `write` or `edit` that landed, or
            // a shell line that only writes the model's own text to files.
            if let Some(command) = command.as_deref().filter(|_| shell) {
                let own_text = wrote_shell && writes_own_text(command);
                for file in ledger.writes.take_shell_prose(command) {
                    if own_text {
                        ledger.writes.note_prose_written(&file);
                    }
                }
            }
            if let Some(path) = landed_prose {
                let normalized = ledger.normalize(&path);
                ledger.writes.note_prose_written(&normalized);
            }
            read_path.map(|path| ledger.normalize(&path))
        };
        self.note_claims_evidence(ctx, tool, command.as_deref(), shell, result);
        // What the file looks like as it was read: examined off the async
        // worker and outside the ledger's lock.
        if let Some(key) = read_key {
            let fingerprint = Fingerprint::of_blocking(key.clone()).await;
            self.lock().reads.set_fingerprint(key, fingerprint);
        }
    }
}

/// The shell line a call ran.
struct ShellCall {
    /// The command of a job whose end this call saw.
    ended_job: Option<String>,
    /// Whether the call ran a shell line that has ended.
    shell: bool,
    /// The line.
    command: Option<String>,
}

/// The shell line a call ran ([`ShellCall`]).
fn shell_line_of(tool: Option<ToolIdentity>, args: &Value, result: &str) -> ShellCall {
    // A command that carried on as the session's job has not ended: the
    // call that started it checked nothing, and the `wait` that sees it
    // end is the end of that command (its exit, its output), recorded as
    // the `bash` call it is the end of.
    let running = tool == Some(ToolIdentity::Bash)
        && is_running_job(result, args.get("command").and_then(Value::as_str));
    let ended_job = matches!(tool, Some(ToolIdentity::Wait | ToolIdentity::Stop))
        .then(|| job_end_command(result))
        .flatten();
    let shell = (tool == Some(ToolIdentity::Bash) && !running) || ended_job.is_some();
    let command = ended_job.clone().or_else(|| {
        args.get("command")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    ShellCall {
        ended_job,
        shell,
        command,
    }
}

/// What a shell line did to the workspace, and the checks it ran.
struct LineEffect {
    effect: ShellEffect,
    /// The runner phrases of the line ([`verify_hints`]).
    hints: Vec<&'static str>,
}

/// What a shell line did to the workspace, and the checks it ran
/// ([`verify_hints`]); nothing for a call that ran none.
fn effect_and_hints(
    ctx: &CapabilityContext,
    shell: bool,
    command: Option<&str>,
    exit: Option<i32>,
) -> LineEffect {
    match (shell, command) {
        (true, Some(command)) => {
            let kind = shell_kind(ctx, command);
            // A line that only reads mentions a runner (`grep -rn pytest
            // src`, `cat Makefile`) and runs none.
            let hints = if kind == ShellLineKind::Reads {
                Vec::new()
            } else {
                verify_hints(command)
            };
            LineEffect {
                effect: shell_effect(kind, command, exit),
                hints,
            }
        }
        _ => LineEffect {
            effect: ShellEffect::Nothing,
            hints: Vec::new(),
        },
    }
}

/// The counts a shell line's searches found, by pattern.
fn shell_hits_of(
    shell: bool,
    ok: bool,
    command: Option<&str>,
    result: &str,
) -> Vec<(String, SearchHits)> {
    // A stage that failed (exit 2 or more: a search that could not read
    // a path) makes no count complete, whatever the output shows.
    match (shell, ok, command) {
        (true, true, Some(command)) if !a_stage_failed(result) => parse_bash_output(result)
            .map(|(output, clamped)| shell_search_counts(command, &output, clamped))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The path a call worked on, and, for a read that found no file, what the
/// read said of it with the path asked.
struct CallTarget {
    target: Option<String>,
    missed: Option<(NotFound, String)>,
}

/// The path a call worked on, and what a read that found no file said
/// ([`CallTarget`]).
fn target_and_miss(
    tool: Option<ToolIdentity>,
    args: &Value,
    ok: bool,
    result: &str,
    workspace: &Path,
) -> CallTarget {
    let asked = extract_target(tool, args);
    // A read that landed on another file (a missing module's twin) read
    // that file, not the one asked.
    let target = match (tool, ok, read_path(result)) {
        (Some(ToolIdentity::Read), true, Some(read))
            if asked
                .as_deref()
                .is_none_or(|asked| norm_at(asked, workspace) != norm_at(&read, workspace)) =>
        {
            Some(read)
        }
        _ => asked.clone(),
    };
    let missed = (tool == Some(ToolIdentity::Read) && !ok)
        .then(|| parse_not_found(result))
        .flatten()
        .zip(asked);
    CallTarget { target, missed }
}

/// The excerpts a read that landed showed, under the path it read.
struct ReadEvidence {
    /// The path read, as the ledger keys it.
    path: String,
    excerpts: Vec<String>,
}

/// The excerpts a read that landed showed, under the path it read
/// ([`ReadEvidence`]).
fn read_evidence_of(
    tool: Option<ToolIdentity>,
    obs: &Observation,
    result: &str,
    workspace: &Path,
) -> Option<ReadEvidence> {
    (tool == Some(ToolIdentity::Read) && obs.ok)
        .then(|| read_excerpt_evidence(result))
        .flatten()
        .filter(|excerpts| !excerpts.is_empty())
        .and_then(|excerpts| {
            obs.target.as_deref().map(|path| ReadEvidence {
                path: norm_at(path, workspace),
                excerpts,
            })
        })
}

/// What a shell line's output showed, for a `bash` call or the end of a
/// job.
fn shell_view_of(
    ctx: &CapabilityContext,
    tool: Option<ToolIdentity>,
    job_ended: bool,
    command: Option<&str>,
    result: &str,
) -> Option<ShellView> {
    (tool == Some(ToolIdentity::Bash) || job_ended)
        .then(|| {
            let command = command?;
            let budget =
                WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile).offload_chars;
            shell_output_evidence(result, budget).map(|evidence| ShellView {
                command: command.to_string(),
                evidence,
            })
        })
        .flatten()
}
