//! The baseline file: one `rule<TAB>key<TAB>count` row per key, sorted, and
//! what to tell a contributor when the code no longer matches it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The ratchet's rows: `(rule, key)` to the count today.
pub(crate) type Rows = BTreeMap<(String, String), usize>;

/// The files behind a package-wide row (`foreign-impl`, `duplicate-*`).
pub(crate) type Files = BTreeMap<(String, String), Vec<String>>;

/// The environment variable that, set to `1`, rewrites the baseline.
pub(crate) const BLESS: &str = "UPDATE_CODE_STANDARD";

/// The rules held at zero, every rule but `word-collision` (the glossary's
/// record, which only shrinks): the baseline keeps no row of theirs but the
/// ones [`KEPT`] names, and neither a bless nor a hand can add one back.
pub(crate) const LIMITS: &[&str] = &[
    "audit-tag",
    "bool-literals",
    "char-boundary",
    "duplicate-file-name",
    "duplicate-type-name",
    "expect-fn_params_excessive_bools",
    "expect-many_single_char_names",
    "expect-min_ident_chars",
    "expect-too_many_arguments",
    "expect-too_many_lines",
    "expect-wildcard_imports",
    "foreign-impl",
    "glossary-type",
    "inline-tests",
    "inner-allow",
    "long-file",
    "mutable-draw",
    "opaque-error",
    "param-name",
    "poison-recovery",
    "prose-match",
    "raw-key",
    "root-type",
    "rule-number",
    "short-name",
    "sibling-names",
    "string-error",
    "stringified-error",
    "ticket-number",
    "vague-name",
    "wide-module",
    "wide-struct",
];

/// The one rule that is a ratchet and not a limit: the glossary's record of
/// words used twice, which only shrinks.
pub(crate) const RATCHET: &str = "word-collision";

/// Rows of a limit kept on purpose, each `(rule, key, count)`, by a decision
/// the comment beside it names: every other key of the rule is held at zero,
/// and this one at its count. A kept row stays in the baseline at exactly its
/// count (`every_kept_row_is_in_the_baseline`): one that shrinks lowers its
/// entry, and one that grows fails before a bless can write it; the only way
/// one is added or raised is a review of this list.
pub(crate) const KEPT: &[(&str, &str, usize)] = &[
    // `foundations.md` §4: each field is the design's token by its name.
    ("wide-struct", "clients/app/src/theme.rs:Tokens", 29),
    // GUIDELINES, "A lint exception": `linker_messages` fires on some builds
    // and not under clippy, so an `expect` would fail where it is quiet.
    ("inner-allow", "clients/app/src/main.rs", 1),
    ("inner-allow", "clients/app/tests/screenshots.rs", 1),
    // The same rule: `dead_code` in a module several test crates share, used
    // by some of them and not others.
    ("inner-allow", "clients/cli/tests/common/mod.rs", 1),
    // `ToolFault::Words`, a tool's words for the model, and
    // `ToolFault::Unknown`, the run loop's sentence that lists what the
    // request advertised (architecture.md, "Errors").
    ("opaque-error", "sdk/model/src/error.rs", 2),
    // `Denied`: the person's or the policy's words.
    ("opaque-error", "capabilities/skills/src/error.rs", 1),
    // `Refused`: a `/plugins` form's refusal, whole.
    (
        "opaque-error",
        "capabilities/plugins/src/install/error.rs",
        1,
    ),
    // `ServerName`: the sentence that says why a server's name is refused,
    // until that reason is a type of its own.
    ("opaque-error", "capabilities/plugins/src/mcp.rs", 1),
    // The compaction capability's sentence, across the `HistoryMaintainer`
    // seam, whose crate cannot name the compactor's errors.
    ("opaque-error", "sdk/agent/src/bundle/errors.rs", 2),
    // `Restore`: the store's words on a session that could not be restored,
    // until the store's error is held instead.
    (
        "opaque-error",
        "sdk/agent/src/sessions/session_errors.rs",
        1,
    ),
    // Grounding reads `read`'s not-found result as the model does: the
    // envelope's words are the one contract between two capabilities.
    (
        "prose-match",
        "capabilities/grounding/src/rules/missing_file.rs",
        5,
    ),
    // The OS's words inside `nono`'s error, which has no type for them.
    ("prose-match", "capabilities/io/src/sandbox/platform.rs", 1),
    // The listing's word, read in the one place that reads it: a stored
    // result keeps its summary and not its data.
    ("prose-match", "sdk/tool-types/src/read_summary.rs", 1),
    // The entry points deprecated since 0.1.0, which go with the release
    // after it.
    ("vague-name", "sdk/agent/src/run/api.rs", 2),
];

/// Whether [`KEPT`] keeps the row `(rule, key)` at `count`: it names the
/// row, and `count` is at most the count it keeps.
fn is_kept(rule: &str, key: &str, count: usize) -> bool {
    KEPT.iter().any(|&(kept_rule, kept_key, ceiling)| {
        kept_rule == rule && kept_key == key && count <= ceiling
    })
}

/// What to tell a contributor when `rows` holds a row of a rule that is
/// neither in [`LIMITS`] nor [`RATCHET`], or `None` when it holds none: a
/// rule the scan counts is named there, so a new or misspelt one cannot pass
/// as a ratchet a bless would write.
pub(crate) fn unnamed_rules(rows: &Rows) -> Option<String> {
    let mut unnamed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for ((rule, key), count) in rows {
        if rule != RATCHET && !LIMITS.contains(&rule.as_str()) {
            unnamed
                .entry(rule)
                .or_default()
                .push(format!("{key}\t{count}"));
        }
    }
    if unnamed.is_empty() {
        return None;
    }
    let mut message = String::new();
    section(
        &mut message,
        "This rule is neither in `ratchet::LIMITS` nor `ratchet::RATCHET`: name it in \
         `LIMITS`.",
        &unnamed,
    );
    Some(message)
}

/// What to tell a contributor when `rows` (observed, or a baseline) holds a
/// row of a rule in [`LIMITS`] that [`KEPT`] does not keep at its count, or
/// `None` when it holds none.
pub(crate) fn over_limits(rows: &Rows) -> Option<String> {
    let mut over: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for ((rule, key), count) in rows {
        if LIMITS.contains(&rule.as_str()) && !is_kept(rule, key, *count) {
            over.entry(rule)
                .or_default()
                .push(format!("{key}\t{count}"));
        }
    }
    if over.is_empty() {
        return None;
    }
    let mut message = String::new();
    section(
        &mut message,
        "This rule is a limit: fix the code. The baseline takes no row of it but \
         those `ratchet::KEPT` names.",
        &over,
    );
    Some(message)
}

/// The rows of a baseline file, or the line that is not a row.
pub(crate) fn parse(text: &str) -> Result<Rows, String> {
    let mut rows = Rows::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [rule, key, count] = fields[..] else {
            return Err(format!("not `rule<TAB>key<TAB>count`: {line:?}"));
        };
        let count = count
            .parse()
            .map_err(|_| format!("not a count: {line:?}"))?;
        rows.insert((rule.to_string(), key.to_string()), count);
    }
    Ok(rows)
}

/// The baseline file for `rows`.
pub(crate) fn render(rows: &Rows) -> String {
    rows.iter()
        .fold(String::new(), |mut text, ((rule, key), count)| {
            let _ = writeln!(text, "{rule}\t{key}\t{count}");
            text
        })
}

/// What changed between `baseline` and `observed`, per rule, or `None` when
/// they are the same. A grown row lists its `files`, where the rule has them.
pub(crate) fn mismatch(baseline: &Rows, observed: &Rows, files: &Files) -> Option<String> {
    let mut grew: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut shrank: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (row, &now) in observed {
        let line = match baseline.get(row) {
            None => format!("{}\t{now}\t(new)", row.1),
            Some(&was) if now != was => format!("{}\t{now}\t(baseline {was})", row.1),
            Some(_) => continue,
        };
        if baseline.get(row).is_some_and(|&was| now < was) {
            shrank.entry(&row.0).or_default().push(line);
            continue;
        }
        let involved = files.get(row).into_iter().flatten();
        let lines = grew.entry(&row.0).or_default();
        lines.push(line);
        lines.extend(involved.map(|file| format!("  {file}")));
    }
    for (row, &was) in baseline {
        if !observed.contains_key(row) {
            shrank
                .entry(&row.0)
                .or_default()
                .push(format!("{}\t0\t(baseline {was}: remove the row)", row.1));
        }
    }
    if grew.is_empty() && shrank.is_empty() {
        return None;
    }
    let mut message = String::new();
    section(
        &mut message,
        "New or grown: fix the code. Only if that is truly unavoidable, add or raise \
         the row by hand, with the reason in the pull request.",
        &grew,
    );
    section(
        &mut message,
        &format!(
            "Shrunk or gone: well done; lower or remove the row in the baseline \
             (`{BLESS}=1 cargo test -p lulu --test code_standard` writes today's counts)."
        ),
        &shrank,
    );
    Some(message)
}

fn section(message: &mut String, heading: &str, rows: &BTreeMap<&str, Vec<String>>) {
    if rows.is_empty() {
        return;
    }
    let _ = writeln!(message, "{heading}");
    for (rule, lines) in rows {
        let _ = writeln!(message, "  {rule}:");
        for line in lines {
            let _ = writeln!(message, "    {line}");
        }
    }
}
