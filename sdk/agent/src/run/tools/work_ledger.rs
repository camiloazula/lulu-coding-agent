use crate::run::{WORK_LEDGER_MAX_ENTRIES, WORK_LEDGER_MAX_LINE};

/// The line above the ledger's lines.
pub(super) const HEADER: &str = "Already done this run (a repeat returns the same result):";

/// A compact, bounded log of the ACTIONS a single run has already taken —
/// which tools were dispatched with which (digested) arguments and what each
/// returned, summarized. It exists so a weak model, on each iteration, can see
/// that re-reading a file or re-running a search it already ran would produce
/// nothing new. It records only what the run-loop already knows from
/// dispatched tool calls and their result envelopes — it holds NO semantic
/// facts, only a manifest of work done.
///
/// Bounded by construction: at most [`WORK_LEDGER_MAX_ENTRIES`] lines, each at
/// most [`WORK_LEDGER_MAX_LINE`] chars, deduplicated on the canonical
/// (tool, arguments) key so trivially-varied arguments that returned the same
/// summary collapse to one line. Lives only for the duration of one run
/// ([`crate::run::driver::drive`]); it is injected into each request's
/// transient tail context and is never stored in `history`.
#[derive(Default)]
pub(in crate::run) struct WorkLedger {
    /// Insertion-ordered (key, line) pairs. `key` is the dedup signature
    /// (`name\0<canonical arguments>`, whole); `line` is the human-readable action summary the
    /// model sees. A `Vec` (not a map) keeps recency order for the cap and for
    /// rendering — the ledger is tiny, so linear lookup is fine.
    entries: Vec<(String, String)>,
}

impl WorkLedger {
    /// Record one completed tool call. `name` is the tool, `args_digest` is the
    /// raw args string (reused from the dispatch loop; `canonical_args`
    /// trims and canonicalizes it internally), and `result` is the tool's JSON
    /// envelope. Error envelopes are skipped (a
    /// failed call is not "work done" worth deduping against), as is
    /// `_return_output` (never a gather action). Re-recording the same
    /// normalized (name, digest) key is a no-op, so repeated/near-repeated
    /// calls don't grow the ledger.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(in crate::run) fn record(&mut self, name: &str, args_digest: &str, result: &str) {
        // The structured-output finish tool is terminal (handled before tool
        // dispatch), so it never reaches here in practice; skip defensively.
        if name == "_return_output" {
            return;
        }
        // Skip error envelopes: a failed call is not work worth deduping.
        let Some(summary) = envelope_summary(result) else {
            return;
        };
        let (signature, digest) = canonical_args(args_digest);
        let key = format!("{name}\u{0}{signature}");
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

    /// Drop the line of the call `name(args_digest)`, if it has one: its
    /// result was shed from the request, so it is no longer something the
    /// model has, and the line must not say a repeat returns it. Keyed like
    /// [`Self::record`].
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(in crate::run) fn remove(&mut self, name: &str, args_digest: &str) {
        let key = format!("{name}\u{0}{}", canonical_args(args_digest).0);
        self.entries.retain(|(k, _)| k != &key);
    }

    /// Render the ledger as a transient context fragment, or `None` when
    /// empty. Each line is true: the repeat guard answers a repeat of a call
    /// with the same result (or refuses it, naming the result).
    pub(in crate::run) fn render(&self) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        let mut out = String::from(HEADER);
        for (_, line) in &self.entries {
            out.push_str("\n- ");
            out.push_str(line);
        }
        Some(out)
    }
}

/// `value` as JSON text with the keys of every object in sorted order: the one
/// spelling of a call's arguments. `{"path":"a","start_line":1}` and
/// `{"start_line":1,"path":"a"}` are the same call, so they are one signature
/// for the repeat guard, one key for the counts of `SeenCalls` and the work
/// ledger, with one count and one free re-run between them (`serde_json` keeps
/// the order a model wrote the keys in).
pub(in crate::run) fn canonical_json(value: &serde_json::Value) -> String {
    fn sorted(value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                keys.into_iter()
                    .map(|key| (key.clone(), sorted(&map[key.as_str()])))
                    .collect::<serde_json::Map<_, _>>()
                    .into()
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(sorted).collect())
            }
            other => other.clone(),
        }
    }
    sorted(value).to_string()
}

/// The most characters of the arguments a ledger line shows.
const DIGEST_MAX: usize = 48;

/// The arguments that identify a call, in the order the digest prefers one:
/// the file, the command, the pattern, the query, the address, the name.
const IDENTIFYING_ARGS: [&str; 6] = ["path", "command", "pattern", "query", "url", "name"];

/// The most characters of the identifying argument a cut digest keeps (its
/// end: a file's name, not the folders above it).
const IDENTIFYING_KEPT: usize = 24;

/// A call's raw arguments as the ledger holds them: the whole canonical
/// signature, which is the dedup key (`repo_map(.)` and `repo_map( . )`
/// differ only in JSON formatting, so re-serializing the parsed value gives
/// them one key and one line, and no cut of a long argument ever makes two
/// calls one), and the digest a line shows, at most [`DIGEST_MAX`]
/// characters. Both are empty for a call with no arguments (`{}`). Non-JSON
/// arguments fall back to whitespace-collapse.
fn canonical_args(args: &str) -> (String, String) {
    let trimmed = args.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return (String::new(), String::new());
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        let flat = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        let shown = clamp(&flat);
        return (flat, shown);
    };
    let signature = canonical_json(&value);
    let shown = digest_of(&value, &signature);
    (signature, shown)
}

/// What a line shows of arguments `value` (whose canonical text is
/// `signature`): the identifying argument first ([`IDENTIFYING_ARGS`]), then
/// the others in key order, so a line cut at [`DIGEST_MAX`] has lost a range
/// and not the file. An identifying argument too long for the line is cut at
/// its start, since the end names the file. Arguments with none of those
/// show as they are.
fn digest_of(value: &serde_json::Value, signature: &str) -> String {
    let Some(map) = value.as_object() else {
        return clamp(signature);
    };
    let Some((key, lead)) = IDENTIFYING_ARGS
        .iter()
        .find_map(|key| Some((*key, map.get(*key)?.as_str()?)))
    else {
        return clamp(signature);
    };
    let mut others: Vec<&String> = map.keys().filter(|other| *other != key).collect();
    others.sort();
    let render = |lead: &str| {
        let pairs = std::iter::once(format!("{}:{}", json_text(key), json_text(lead))).chain(
            others.iter().map(|other| {
                format!(
                    "{}:{}",
                    json_text(other),
                    canonical_json(&map[other.as_str()])
                )
            }),
        );
        format!("{{{}}}", pairs.collect::<Vec<_>>().join(","))
    };
    let whole = render(lead);
    if whole.chars().count() <= DIGEST_MAX {
        return whole;
    }
    let kept = lead.chars().count().saturating_sub(IDENTIFYING_KEPT);
    let lead = if kept == 0 {
        lead.to_string()
    } else {
        format!("…{}", lead.chars().skip(kept + 1).collect::<String>())
    };
    clamp(&render(&lead))
}

/// `text` as a JSON string.
fn json_text(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

/// `text` cut to [`DIGEST_MAX`] characters, with `…` when cut.
fn clamp(text: &str) -> String {
    if text.chars().count() > DIGEST_MAX {
        text.chars().take(DIGEST_MAX).collect::<String>() + "…"
    } else {
        text.to_string()
    }
}

/// What a ledger line shows of a call's raw arguments: [`canonical_args`]'s
/// digest.
pub(in crate::run) fn normalize_arg_digest(args: &str) -> String {
    canonical_args(args).1
}

/// Pull the short human summary from a tool-result envelope for the ledger.
/// Returns `None` for error envelopes (an `error` field present, or no
/// `summary`/`code` at all) so failed or non-envelope calls aren't logged as
/// completed work.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
