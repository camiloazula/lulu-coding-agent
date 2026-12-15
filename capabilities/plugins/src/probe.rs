//! `lulu plugin check`: validate a plugin against the failure ladder, then
//! probe its hooks with the contract's golden inputs.
//!
//! The schema half is the loader's own work (it validates `plugin.json` and
//! `mcp.json` against the rules of the vendored 1.0.0 schemas and reports every
//! ignored field and namespace), so [`Report`] only reads what discovery found.
//! The probe half runs the plugin's code: `plugin/describe` on every distinct
//! hook command, which must name the hook points the manifest gives that
//! command, then each declared hook's fixture input through the runner, one
//! line per hook. The result is kept in lulu's own storage
//! ([`CheckRecord`]) with the hash of the folder it was taken over, so a plugin
//! changed afterwards reads as `not checked`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::time::Instant;

use capabilities_core::plugin_wire::{
    AckReply, AfterFinishReply, AfterToolReply, BeforeFinishReply, BeforeRequestReply,
    BeforeTurnReply, EgressGateReply, HookPoint, ToolGateReply,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::check::{CheckRecord, HookCheck};
use crate::discovery::Roots;
use crate::hooks::HookSpec;
use crate::plugin::{Component, Discovered, Finding, Found, Plugin, Rung};
use crate::runner::{self, HookOutcome, Reason, RunContext};
use crate::status::{state_of, PluginState};
use crate::trust::content_hash;

/// What a check found about one plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The plugin's name.
    pub name: String,
    /// Why the loader refused the plugin whole; nothing else is known then.
    pub rejected: Option<String>,
    /// Every report, skip and refusal of the loader, in the order it met them.
    pub findings: Vec<Finding>,
    /// Whether the hooks were probed (the plugin's code ran).
    pub probed: bool,
    /// The result for each hook that was probed, in the order of a turn.
    pub hooks: Vec<(HookPoint, HookCheck)>,
    /// A hook that was declared and does not run, with why.
    pub not_run: Vec<(HookPoint, String)>,
    /// A problem keeping the result, or hashing the folder.
    pub notes: Vec<String>,
}

impl Report {
    /// Whether a hook failed its probe.
    #[must_use]
    pub fn hook_failed(&self) -> bool {
        self.hooks
            .iter()
            .any(|(_, check)| matches!(check, HookCheck::Failed { .. }))
    }

    /// Whether the check found something an author must fix: the plugin is
    /// refused, a component type or a gate was refused, or a hook failed its
    /// probe. An ignored field or a skipped skill is only reported.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.rejected.is_some()
            || self.hook_failed()
            || self
                .findings
                .iter()
                .any(|finding| matches!(finding.rung, Rung::TypeInvalid | Rung::GateClosed))
    }

    /// The report as lines for a terminal.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(reason) = &self.rejected {
            lines.push(format!("{}: refused: {reason}", self.name));
            return lines;
        }
        if self.findings.is_empty() {
            lines.push(format!("{}: plugin.json and mcp.json are valid", self.name));
        } else {
            lines.push(format!("{}: valid, with these findings", self.name));
            for finding in &self.findings {
                lines.push(format!(
                    "  {} · {}: {}",
                    finding.rung.as_str(),
                    component_word(finding.component),
                    finding.message
                ));
            }
        }
        for (point, why) in &self.not_run {
            lines.push(format!("  {}: not run: {why}", point.as_str()));
        }
        for (point, check) in &self.hooks {
            lines.push(format!("  {}", hook_line(*point, check)));
        }
        if self.probed && self.hooks.is_empty() && self.not_run.is_empty() {
            lines.push("  no hooks to probe".to_owned());
        }
        for note in &self.notes {
            lines.push(format!("  note: {note}"));
        }
        lines
    }
}

fn component_word(component: Component) -> &'static str {
    match component {
        Component::Manifest => "plugin.json",
        Component::Skills => "skills",
        Component::Mcp => "mcp.json",
        Component::Hooks => "hooks",
        Component::Namespace => "namespace",
    }
}

/// `before_tool: passed in 4 ms` or `before_tool: Protocol(IdMismatch)`.
#[must_use]
pub fn hook_line(point: HookPoint, check: &HookCheck) -> String {
    match check {
        HookCheck::Passed { millis } => format!("{}: passed in {millis} ms", point.as_str()),
        HookCheck::Failed { step, message } if message.is_empty() || step.contains(message) => {
            format!("{}: {step}", point.as_str())
        }
        HookCheck::Failed { step, message } => {
            format!("{}: {step} · {message}", point.as_str())
        }
    }
}

/// The schema half of a check: what the loader made of the plugin.
#[must_use]
pub fn schema_report(found: &Found) -> Report {
    let mut report = Report {
        name: found.name.clone(),
        ..Report::default()
    };
    match &found.discovered {
        Discovered::Rejected(rejection) => report.rejected = Some(rejection.reason.clone()),
        Discovered::Shadowed => {
            report.rejected =
                Some("a global plugin has this name, so this one does nothing".into());
        }
        Discovered::Loaded(plugin) => report.findings.clone_from(&plugin.findings),
    }
    report
}

/// Whether probing `found` needs the user's word first: a project plugin that
/// is not pinned. Its code must not run on sight; `found` must have been
/// through [`crate::hash_pinned`] with these `pins`.
#[expect(
    clippy::implicit_hasher,
    reason = "the config hands the pins over as a std map; no caller has another hasher"
)]
#[must_use]
pub fn needs_trust(found: &Found, pins: &HashMap<String, String>) -> bool {
    state_of(found, &HashSet::new(), pins) == PluginState::Untrusted
}

/// Check `found`: the schema half, and when `run_hooks` the probe, whose
/// result is kept in `roots.checks_root` for the sheet. The hooks run in the
/// OS sandbox under `sandbox`, as they run in a session; `None` runs them as
/// they are (a test binary, which cannot be the sandbox's launcher).
pub async fn check(
    found: &Found,
    roots: &Roots,
    run_hooks: bool,
    secret_env: &[String],
    sandbox: Option<&capabilities_core::sandbox::Settings>,
) -> Report {
    let mut report = schema_report(found);
    let Discovered::Loaded(plugin) = &found.discovered else {
        return report;
    };
    if !run_hooks {
        return report;
    }
    // The hash comes before the code runs: a plugin that changes itself while
    // it is probed reads as changed the next time.
    let hash = content_hash(&found.dir);
    if hash.is_none() {
        report
            .notes
            .push("the folder cannot be hashed, so the result cannot be kept".to_owned());
    }
    // Any older record is of a folder that hashed; this one does not, so the
    // sheet reads it as not checked whatever that record says.
    probe(&mut report, plugin, secret_env, sandbox).await;
    if let Some(hash) = hash {
        let record = CheckRecord {
            plugin: found.switch_key(),
            checked_at: now_seconds(),
            hooks: report
                .hooks
                .iter()
                .map(|(point, check)| (point.as_str().to_owned(), check.clone()))
                .collect(),
            content_hash: hash,
        };
        if let Err(error) = record.write(&roots.checks_root) {
            report
                .notes
                .push(format!("the result could not be kept: {error}"));
        }
    }
    report
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Run the probe half over `plugin` into `report`.
async fn probe(
    report: &mut Report,
    plugin: &Plugin,
    secret_env: &[String],
    sandbox: Option<&capabilities_core::sandbox::Settings>,
) {
    report.probed = true;
    let ctx = RunContext {
        plugin: plugin.name.clone(),
        dir: plugin.plugin_root().to_path_buf(),
        data_dir: plugin.plugin_data().to_path_buf(),
        session: "check".to_owned(),
        secret_env: plugin.secret_env(secret_env),
        sandbox: sandbox.cloned(),
    };
    let mut by_command: BTreeMap<&[String], Vec<HookPoint>> = BTreeMap::new();
    for (point, spec) in &plugin.hooks.entries {
        if spec.runs() {
            by_command
                .entry(spec.command.as_slice())
                .or_default()
                .push(*point);
        } else {
            report
                .not_run
                .push((*point, "mode server is not supported yet".to_owned()));
        }
    }
    let mut results: BTreeMap<HookPoint, HookCheck> = BTreeMap::new();
    for points in by_command.values() {
        let Some(first) = points
            .first()
            .and_then(|point| plugin.hooks.entries.get(point))
        else {
            continue;
        };
        if let Err(failed) = describe_agrees(&ctx, first, points).await {
            for point in points {
                results.insert(*point, failed.clone());
            }
            continue;
        }
        for point in points {
            let Some(spec) = plugin.hooks.entries.get(point) else {
                continue;
            };
            results.insert(*point, probe_hook(&ctx, *point, spec).await);
        }
    }
    report.hooks = results.into_iter().collect();
}

/// `plugin/describe` must answer protocol 1 and name exactly `points`.
async fn describe_agrees(
    ctx: &RunContext,
    spec: &HookSpec,
    points: &[HookPoint],
) -> Result<(), HookCheck> {
    let failed = |step: String, message: String| HookCheck::Failed { step, message };
    let reply = match runner::describe(ctx, spec).await {
        HookOutcome::Reply(reply) => reply,
        HookOutcome::Failed(reason) => {
            return Err(failed(
                format!("describe: {}", step_of(&reason)),
                reason.to_string(),
            ));
        }
    };
    let named: HashSet<HookPoint> = reply.hooks.iter().copied().collect();
    let declared: HashSet<HookPoint> = points.iter().copied().collect();
    let words = |set: &HashSet<HookPoint>, among: &[HookPoint]| -> String {
        among
            .iter()
            .filter(|point| set.contains(point))
            .map(|point| point.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let missing = words(
        &declared.difference(&named).copied().collect(),
        &HookPoint::ALL,
    );
    let extra = words(
        &named.difference(&declared).copied().collect(),
        &HookPoint::ALL,
    );
    if missing.is_empty() && extra.is_empty() {
        return Ok(());
    }
    let mut message = String::from("plugin/describe and the manifest disagree:");
    if !missing.is_empty() {
        let _ = write!(
            message,
            " the manifest declares {missing}, which the command does not name;"
        );
    }
    if !extra.is_empty() {
        let _ = write!(
            message,
            " the command names {extra}, which the manifest does not declare for it;"
        );
    }
    Err(failed(
        "describe".to_owned(),
        message.trim_end_matches(';').to_owned(),
    ))
}

/// Send the fixture input of `point` to its hook and judge the answer.
async fn probe_hook(ctx: &RunContext, point: HookPoint, spec: &HookSpec) -> HookCheck {
    let mut params = point.fixture_params();
    if let Some(object) = params.as_object_mut() {
        if object.contains_key("plugin") {
            object.insert("plugin".to_owned(), Value::String(ctx.plugin.clone()));
        }
    }
    let started = Instant::now();
    let failure = match point {
        HookPoint::BeforeTurn => typed::<BeforeTurnReply>(ctx, point, spec, params).await,
        HookPoint::BeforeRequest => typed::<BeforeRequestReply>(ctx, point, spec, params).await,
        HookPoint::BeforeTool => typed::<ToolGateReply>(ctx, point, spec, params).await,
        HookPoint::BeforeToolEgress => typed::<EgressGateReply>(ctx, point, spec, params).await,
        HookPoint::AfterTool => typed::<AfterToolReply>(ctx, point, spec, params).await,
        HookPoint::BeforeFinish => typed::<BeforeFinishReply>(ctx, point, spec, params).await,
        HookPoint::AfterFinish => typed::<AfterFinishReply>(ctx, point, spec, params).await,
        HookPoint::AfterTurn | HookPoint::SessionStart | HookPoint::SessionEnd => {
            typed::<AckReply>(ctx, point, spec, params).await
        }
    };
    match failure {
        None => HookCheck::Passed {
            millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        },
        Some(reason) => HookCheck::Failed {
            step: step_of(&reason),
            message: reason.to_string(),
        },
    }
}

async fn typed<R: DeserializeOwned>(
    ctx: &RunContext,
    point: HookPoint,
    spec: &HookSpec,
    params: Value,
) -> Option<Reason> {
    match runner::run_hook::<R>(ctx, point, spec, params).await {
        HookOutcome::Reply(_) => None,
        HookOutcome::Failed(reason) => Some(reason),
    }
}

/// The step a failure came to, as the line names it: `Protocol(IdMismatch)`,
/// `BadJson(unknown field `alow`)`.
fn step_of(reason: &Reason) -> String {
    match reason {
        Reason::BadJson(message) => format!("BadJson({message})"),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_step_is_named_as_the_contract_names_it() {
        assert_eq!(
            step_of(&Reason::Protocol(runner::ProtocolError::IdMismatch)),
            "Protocol(IdMismatch)"
        );
        assert_eq!(
            step_of(&Reason::BadJson("unknown field `alow`".into())),
            "BadJson(unknown field `alow`)"
        );
        assert_eq!(step_of(&Reason::Timeout), "Timeout");
        assert_eq!(step_of(&Reason::Exit(3)), "Exit(3)");
    }

    #[test]
    fn a_hook_line_says_passed_or_the_step() {
        assert_eq!(
            hook_line(HookPoint::BeforeTool, &HookCheck::Passed { millis: 7 }),
            "before_tool: passed in 7 ms"
        );
        let id = HookCheck::Failed {
            step: "Protocol(IdMismatch)".into(),
            message: "the reply's id is not the request's".into(),
        };
        assert_eq!(
            hook_line(HookPoint::BeforeTool, &id),
            "before_tool: Protocol(IdMismatch) · the reply's id is not the request's"
        );
        let bad = HookCheck::Failed {
            step: "BadJson(unknown field `alow`)".into(),
            message: "the reply is not valid: unknown field `alow`".into(),
        };
        assert_eq!(
            hook_line(HookPoint::AfterTool, &bad),
            "after_tool: BadJson(unknown field `alow`) · the reply is not valid: unknown field `alow`"
        );
    }
}
