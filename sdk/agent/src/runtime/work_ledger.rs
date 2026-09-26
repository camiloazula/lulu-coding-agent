use super::{WORK_LEDGER_MAX_ENTRIES, WORK_LEDGER_MAX_LINE};

/// A compact, bounded log of the ACTIONS a single run has already taken —
/// which tools were dispatched with which (digested) arguments and what each
/// returned, summarized. It exists so a weak model, on each iteration, can see
/// that re-reading a file or re-running a search it already ran would produce
/// nothing new (Fix D). It records only what the run-loop already knows from
/// dispatched tool calls and their result envelopes — it holds NO semantic
/// facts, only a manifest of work done.
///
/// Bounded by construction: at most [`WORK_LEDGER_MAX_ENTRIES`] lines, each at
/// most [`WORK_LEDGER_MAX_LINE`] chars, deduplicated on the normalized
/// (tool, arg-digest) key so trivially-varied arguments that returned the same
/// summary collapse to one line. Lives only for the duration of one
/// [`Runner::run_loop`]; it is injected into each request's transient tail
/// context and is never stored in `history`.
#[derive(Default)]
pub(super) struct WorkLedger {
    /// Insertion-ordered (key, line) pairs. `key` is the dedup signature
    /// (`name\0<arg-digest>`); `line` is the human-readable action summary the
    /// model sees. A `Vec` (not a map) keeps recency order for the cap and for
    /// rendering — the ledger is tiny, so linear lookup is fine.
    entries: Vec<(String, String)>,
}

impl WorkLedger {
    /// Record one completed tool call. `name` is the tool, `args_digest` is the
    /// raw args string (reused from the dispatch loop; `normalize_arg_digest`
    /// trims and canonicalizes it internally), and `result` is the tool's JSON
    /// envelope. Error envelopes are skipped (a
    /// failed call is not "work done" worth deduping against), as is
    /// `_return_output` (never a gather action). Re-recording the same
    /// normalized (name, digest) key is a no-op, so repeated/near-repeated
    /// calls don't grow the ledger.
    pub(super) fn record(&mut self, name: &str, args_digest: &str, result: &str) {
        // The structured-output finish tool is terminal (handled before tool
        // dispatch), so it never reaches here in practice; skip defensively.
        if name == "_return_output" {
            return;
        }
        // Skip error envelopes: a failed call is not work worth deduping.
        let Some(summary) = envelope_summary(result) else {
            return;
        };
        let digest = normalize_arg_digest(args_digest);
        let key = format!("{name}\u{0}{digest}");
        if self.entries.iter().any(|(k, _)| k == &key) {
            return;
        }
        let mut line = if digest.is_empty() {
            format!("{name} -> {summary}")
        } else {
            format!("{name}({digest}) -> {summary}")
        };
        if line.chars().count() > WORK_LEDGER_MAX_LINE {
            line = line.chars().take(WORK_LEDGER_MAX_LINE).collect::<String>() + "…";
        }
        self.entries.push((key, line));
        // Drop the oldest once over the cap so the injected reminder stays small.
        if self.entries.len() > WORK_LEDGER_MAX_ENTRIES {
            self.entries.remove(0);
        }
    }

    /// Forget everything: the world changed (a write, edit or shell command
    /// succeeded), so nothing recorded is guaranteed to still hold.
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    /// Render the ledger as a transient context fragment, or `None` when empty. The
    /// phrasing is deliberately blunt for a weak model: these actions are done,
    /// reuse the results rather than re-running.
    pub(super) fn render(&self) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        let mut out = String::from(
            "Already done this run (do NOT repeat these — the results will not change; \
             reuse them or take a different step):",
        );
        for (_, line) in &self.entries {
            out.push_str("\n- ");
            out.push_str(line);
        }
        Some(out)
    }
}

/// Compact a raw args string for the ledger: canonicalize and clamp so the
/// dedup key and the rendered line stay small. This is the arg-variation
/// defense — `repo_map(.)` and `repo_map( . )` differ only in JSON formatting,
/// so re-serializing the parsed value collapses them to the same digest and
/// they share one ledger line. Non-JSON args fall back to whitespace-collapse.
pub(super) fn normalize_arg_digest(args: &str) -> String {
    let trimmed = args.trim();
    // `{}` / empty object => no-arg call; show nothing.
    if trimmed.is_empty() || trimmed == "{}" {
        return String::new();
    }
    let canonical = serde_json::from_str::<serde_json::Value>(trimmed).map_or_else(
        |_| trimmed.split_whitespace().collect::<Vec<_>>().join(" "),
        |v| v.to_string(),
    );
    let max = 48;
    if canonical.chars().count() > max {
        canonical.chars().take(max).collect::<String>() + "…"
    } else {
        canonical
    }
}

/// Pull the short human summary from a tool-result envelope for the ledger.
/// Returns `None` for error envelopes (an `error` field present, or no
/// `summary`/`code` at all) so failed or non-envelope calls aren't logged as
/// completed work.
pub(super) fn envelope_summary(result: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(result).ok()?;
    if v.get("error").is_some() {
        return None;
    }
    if let Some(s) = v.get("summary").and_then(|s| s.as_str()) {
        return Some(s.to_string());
    }
    // No `summary` but a non-error envelope (e.g. a bare code/ok): record a
    // minimal marker so the action still shows as done.
    if v.get("code").is_some() {
        return Some("ok".to_string());
    }
    None
}
