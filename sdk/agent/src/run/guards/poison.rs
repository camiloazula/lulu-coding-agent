//! Results that mislead a weak model if it reads them again: a `read` of a
//! file a later step changed (it copies an edit's `old_str` from lines that
//! are gone), and the full body of a failure it has already answered. And
//! the guard against the loop they feed: edit after edit of one file, each
//! failing, with no fresh read between. Every rule keys on the tool's
//! identity and the path it names, never on a frontend.
//! See `docs/design/weak-model-guards.md`, "Results a later step made wrong".

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use capabilities_core::budget::{is_stub, superseded_stub};
use capabilities_core::{error_essentials, is_error_result, ToolIdentity};
use model::{Message, Part, Role};

/// How a call's raw name (the model's, an alias included) resolves to the
/// tool that runs: the run loop's `resolve_tool_name`, then its identity.
pub(in crate::run) type Resolve<'a> = &'a dyn Fn(&str) -> Option<ToolIdentity>;

/// The path a `read`, `write` or `edit` call names: the key it is compared
/// by (`./src/../a.rs` is `a.rs`) and the spelling the model used.
pub(super) fn file_path(args: &serde_json::Value) -> Option<(String, String)> {
    let shown = args.get("path")?.as_str()?.trim();
    if shown.is_empty() {
        return None;
    }
    Some((
        folded(Path::new(shown)).to_string_lossy().into_owned(),
        shown.to_string(),
    ))
}

/// `path` with its `.` and `..` folded away, as far as it can be said without
/// the file system: `./src/../a.rs` is `a.rs`.
pub(super) fn folded(path: &Path) -> PathBuf {
    let mut key = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !key.pop() {
                    key.push("..");
                }
            }
            other => key.push(other),
        }
    }
    key
}

/// Whether `tool` is one the rules here look at: a read, or a change.
fn is_file_tool(tool: ToolIdentity) -> bool {
    matches!(
        tool,
        ToolIdentity::Read | ToolIdentity::Write | ToolIdentity::Edit
    )
}

/// One `read`, `write` or `edit` call in a conversation, and the step of its
/// turn it was made in (the turn's first call is step 1).
struct FileCall {
    tool: ToolIdentity,
    key: String,
    shown: String,
    step: u32,
}

/// Every file call in `messages`, by call id. A step is one assistant
/// message that made calls, counted within the run that appended it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn file_calls(messages: &[Message], resolve: Resolve<'_>) -> HashMap<String, FileCall> {
    let mut steps: HashMap<Option<Arc<str>>, u32> = HashMap::new();
    let mut calls = HashMap::new();
    for message in messages.iter().filter(|m| m.role == Role::Assistant) {
        if !message
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolCall { .. }))
        {
            continue;
        }
        let step = steps.entry(message.run_id.clone()).or_insert(0);
        *step += 1;
        for part in &message.parts {
            let Part::ToolCall { id, name, args } = part else {
                continue;
            };
            let Some(tool) = resolve(name).filter(|tool| is_file_tool(*tool)) else {
                continue;
            };
            if let Some((key, shown)) = file_path(args) {
                calls.insert(
                    id.clone(),
                    FileCall {
                        tool,
                        key,
                        shown,
                        step: *step,
                    },
                );
            }
        }
    }
    calls
}

/// Whether a change's result says it landed: an `ok` (or `truncated`)
/// envelope. A failure, a stub or anything else is no change, and neither is
/// a `write` of what the file already held: a read of it before stands.
fn landed(result: &str) -> bool {
    if capabilities_core::is_unchanged_result(result) {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(result)
        .ok()
        .and_then(|value| {
            value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .map(|code| matches!(code, "ok" | "truncated"))
        })
        .unwrap_or(false)
        && !is_error_result(result)
}

/// Stub every `read` result in `messages` whose path a later `write` or
/// `edit` changed, with [`superseded_stub`] naming the path and the step
/// that changed it. Only the body changes, so every call keeps its result.
/// A read made after the change is the file as it is, and stays. Returns
/// whether anything was stubbed.
pub(in crate::run) fn supersede_reads(messages: &mut [Message], resolve: Resolve<'_>) -> bool {
    let calls = file_calls(messages, resolve);
    let mut reads: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    let mut stubs: Vec<(usize, usize, String)> = Vec::new();
    for (mi, message) in messages.iter().enumerate() {
        for (pi, part) in message.parts.iter().enumerate() {
            let Part::ToolResult { call_id, content } = part else {
                continue;
            };
            let Some(call) = calls.get(call_id) else {
                continue;
            };
            match call.tool {
                ToolIdentity::Read => reads.entry(&call.key).or_default().push((mi, pi)),
                _ if landed(content) => {
                    for (rm, rp) in reads.remove(call.key.as_str()).unwrap_or_default() {
                        stubs.push((rm, rp, superseded_stub(&call.shown, call.step)));
                    }
                }
                _ => {}
            }
        }
    }
    let mut changed = false;
    for (mi, pi, stub) in stubs {
        if let Part::ToolResult { content, .. } = &mut messages[mi].parts[pi] {
            if !is_stub(content) {
                *content = stub.into();
                changed = true;
            }
        }
    }
    changed
}

/// Cut every failed result in `messages` to its `code` and `summary`
/// ([`error_essentials`]), except, with `keep_newest`, those of the newest
/// tool-results message: those the model has not answered yet, and it reads
/// each failure whole once. A failure that carries `data` is not cut: that
/// is output of something that ran (a build's or a test run's, from a
/// command that exited non-zero), which the model works from over several
/// steps, not only why the call failed. Returns whether anything was cut.
pub(in crate::run) fn cut_failures(messages: &mut [Message], keep_newest: bool) -> bool {
    let newest = keep_newest
        .then(|| {
            messages.iter().rposition(|message| {
                message
                    .parts
                    .iter()
                    .any(|part| matches!(part, Part::ToolResult { .. }))
            })
        })
        .flatten();
    let mut changed = false;
    for (mi, message) in messages.iter_mut().enumerate() {
        if Some(mi) == newest {
            continue;
        }
        for part in &mut message.parts {
            let Part::ToolResult { content, .. } = part else {
                continue;
            };
            // Every failure envelope names `error` (its code or its key); a
            // body without the word is not parsed to learn it is not one.
            if !content.contains("\"error\"") {
                continue;
            }
            if let Some(cut) = only_why(content).filter(|cut| cut != content.as_ref()) {
                *content = cut.into();
                changed = true;
            }
        }
    }
    changed
}

/// A failure's [`error_essentials`], when it is only why the call failed:
/// it carries no `data`.
fn only_why(content: &str) -> Option<String> {
    let cut = error_essentials(content)?;
    let value: serde_json::Value = serde_json::from_str(content).ok()?;
    value
        .get("data")
        .is_none_or(serde_json::Value::is_null)
        .then_some(cut)
}

/// The smallest result worth stubbing for being repeated: under it the stub
/// is not much smaller than what it replaces.
const REPEAT_MIN_BYTES: usize = 160;

/// The stub for a result the same exact call returned again, byte for byte,
/// later in the turn: what it says is in the later result, so this older copy
/// is not kept whole. It starts as a superseded stub does, so shedding and the
/// guards take it for one (`is_stub`).
fn repeated_stub(name: &str) -> String {
    format!(
        "[superseded: this `{name}` call returned the same result again later; the later \
         result of this call is the one to read]"
    )
}

/// Stub every result in `messages` that a later result of the same exact call
/// (name and arguments) repeats byte for byte, with [`repeated_stub`]: a model
/// that checks on a job eighty-six times does not keep eighty-six copies of
/// what it saw. The newest copy stays whole, and only the body changes, so
/// every call keeps its result. Returns whether anything was stubbed.
pub(in crate::run) fn supersede_repeats(messages: &mut [Message]) -> bool {
    // The latest assistant call of each id before the result that answers it:
    // a provider may reuse an id in every response.
    let mut calls: HashMap<String, (String, String)> = HashMap::new();
    // Per exact call: where its newest result sits, and the body it has.
    let mut newest: HashMap<String, (usize, usize, Arc<str>)> = HashMap::new();
    let mut stubs: Vec<(usize, usize, String)> = Vec::new();
    for (mi, message) in messages.iter().enumerate() {
        for (pi, part) in message.parts.iter().enumerate() {
            match part {
                Part::ToolCall { id, name, args } => {
                    let signature = format!(
                        "{name}\u{0}{}",
                        crate::run::tools::work_ledger::canonical_json(args)
                    );
                    calls.insert(id.clone(), (name.clone(), signature));
                }
                Part::ToolResult { call_id, content } => {
                    let Some((name, signature)) = calls.get(call_id) else {
                        continue;
                    };
                    // A refusal, or a failure with no output, is cut to its
                    // code and summary as it is answered (`cut_failures`).
                    let only_why_it_failed =
                        content.contains("\"error\"") && only_why(content).is_some();
                    if content.len() < REPEAT_MIN_BYTES || is_stub(content) || only_why_it_failed {
                        continue;
                    }
                    if let Some((om, op, body)) = newest.get(signature) {
                        if body == content {
                            stubs.push((*om, *op, repeated_stub(name)));
                        }
                    }
                    newest.insert(signature.clone(), (mi, pi, content.clone()));
                }
                _ => {}
            }
        }
    }
    let mut changed = false;
    for (mi, pi, stub) in stubs {
        if let Part::ToolResult { content, .. } = &mut messages[mi].parts[pi] {
            if !is_stub(content) {
                *content = stub.into();
                changed = true;
            }
        }
    }
    changed
}

/// What shedding takes first, before any body the model can still use:
/// every failure without output, cut to its code and summary (the newest
/// included), and
/// every read a later change superseded and every result a later result of
/// the same call repeats. Returns whether anything changed;
/// when nothing did, the caller sheds the oldest bodies as before.
pub(in crate::run) fn shed_poisoned(messages: &mut [Message], resolve: Resolve<'_>) -> bool {
    let superseded = supersede_reads(messages, resolve) | supersede_repeats(messages);
    cut_failures(messages, false) | superseded
}

/// The retry guard: per path, how many `edit` or `write` calls of it failed
/// in a row with no `read` of it between. At [`crate::run::FAILED_EDIT_LIMIT`]
/// the next one is refused: a model that keeps missing its `old_str` is
/// editing from lines it no longer has, and only a fresh read gives them
/// back. A read of the path lifts the refusal; a change that lands resets
/// the count.
#[derive(Default)]
pub(in crate::run) struct EditStreaks {
    failed: HashMap<String, u32>,
}

impl EditStreaks {
    /// The refusal for a call of `tool` with `args`, when it is an `edit` or
    /// `write` of a path whose last edits all failed.
    pub(super) fn refusal(
        &self,
        tool: Option<ToolIdentity>,
        args: &serde_json::Value,
    ) -> Option<String> {
        if !matches!(tool, Some(ToolIdentity::Write | ToolIdentity::Edit)) {
            return None;
        }
        let (key, shown) = file_path(args)?;
        (self.failed.get(&key).copied().unwrap_or(0) >= crate::run::FAILED_EDIT_LIMIT).then(|| {
            format!("read {shown} before editing it again: your last two edits of it failed")
        })
    }

    /// Whether a call of `tool` with `args` is the `read` the guard asks
    /// for: of a path whose last edits all failed. It runs even where the
    /// repeat, redundant-result or gathering guards would refuse it: those
    /// reason that the file has not changed, and its lines are what the
    /// model has lost.
    pub(in crate::run) fn awaits_read(
        &self,
        tool: Option<ToolIdentity>,
        args: &serde_json::Value,
    ) -> bool {
        tool == Some(ToolIdentity::Read)
            && file_path(args).is_some_and(|(key, _)| {
                self.failed.get(&key).copied().unwrap_or(0) >= crate::run::FAILED_EDIT_LIMIT
            })
    }

    /// Record a call that ran. A `read` of a path lifts its refusal, whatever
    /// it found (a missing file is news too); an `edit` or `write` that
    /// failed adds to its count, and one that landed resets it. A call the
    /// person denied is no failure of the model's.
    pub(in crate::run) fn record(
        &mut self,
        tool: Option<ToolIdentity>,
        args: &serde_json::Value,
        result: &str,
        denied: bool,
    ) {
        let Some(tool) = tool.filter(|tool| is_file_tool(*tool)) else {
            return;
        };
        let Some((key, _)) = file_path(args) else {
            return;
        };
        match tool {
            ToolIdentity::Read => {
                self.failed.remove(&key);
            }
            _ if denied => {}
            _ if is_error_result(result) => *self.failed.entry(key).or_insert(0) += 1,
            // A write of what the file held landed nothing (`landed`), and
            // failed nothing: the count of failed edits stands.
            ToolIdentity::Write if capabilities_core::is_unchanged_result(result) => {}
            _ => {
                self.failed.remove(&key);
            }
        }
    }
}

#[cfg(test)]
mod tests;
