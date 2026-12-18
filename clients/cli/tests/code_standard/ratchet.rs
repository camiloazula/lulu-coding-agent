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

/// The rules held at zero: no code is left that breaks them, so the baseline
/// keeps no row of theirs, and neither a bless nor a hand can add one back.
pub(crate) const LIMITS: &[&str] = &[
    "audit-tag",
    "char-boundary",
    "duplicate-file-name",
    "duplicate-type-name",
    "expect-fn_params_excessive_bools",
    "expect-many_single_char_names",
    "expect-min_ident_chars",
    "expect-wildcard_imports",
    "glossary-type",
    "inline-tests",
    "mutable-draw",
    "param-name",
    "poison-recovery",
    "raw-key",
    "root-type",
    "rule-number",
    "short-name",
    "sibling-names",
    "string-error",
    "ticket-number",
];

/// The rules of shape: how long a file or a function is, how many
/// parameters, fields or child modules, and where an `impl` lives.
const SHAPE: &[&str] = &[
    "expect-too_many_arguments",
    "expect-too_many_lines",
    "foreign-impl",
    "long-file",
    "wide-module",
    "wide-struct",
];

/// The rules of shape the turn's module (its folder and `turn.rs`) has
/// emptied. `foreign-impl` is keyed by type, and held for the trace's model
/// (`TraceTurn`, `Trace`, `NodeStatus`, `TurnStatus`) by type.
const TURN_SHAPE: &[&str] = &[
    "expect-too_many_arguments",
    "expect-too_many_lines",
    "long-file",
    "wide-struct",
];

/// The rules of shape the agent's folders outside the turn that hold no row
/// of them (`conversation`, `input`, `op_loop`, `panics`, `present`,
/// `sessions`) are held to, as the TUI's loop is: `foreign-impl` is keyed by
/// type.
const AGENT_FOLDER_SHAPE: &[&str] = &[
    "expect-too_many_arguments",
    "expect-too_many_lines",
    "long-file",
    "wide-struct",
];

/// The rules of shape the TUI's loop (the cli's `events`, `app`, `modes` and
/// `runtime` folders) has emptied: `foreign-impl` is keyed by type, and held
/// for `App`.
const LOOP_SHAPE: &[&str] = &[
    "expect-too_many_arguments",
    "expect-too_many_lines",
    "long-file",
    "wide-struct",
];

/// The rules of shape the desktop app has emptied, and its bare `true` and
/// `false`: the whole package, its folders, files and types. Its one row of
/// them left, `Tokens`'s width, is kept ([`KEPT`]).
const APP_SHAPE: &[&str] = &[
    "expect-too_many_arguments",
    "expect-too_many_lines",
    "foreign-impl",
    "long-file",
    "wide-module",
    "wide-struct",
    "bool-literals",
];

/// The places that have emptied a rule, each `(key prefix, rules)`: a row of
/// one of those rules whose key is the prefix, or continues it at a `/` or a
/// `:`, fails, observed or in the baseline, and a bless does not write it. A
/// prefix is a package, a folder or one key. When a rule has no row left
/// anywhere it moves to [`LIMITS`] and its entries go.
pub(crate) const HELD: &[(&str, &[&str])] = &[
    ("capabilities", SHAPE),
    ("examples/http-host", SHAPE),
    ("examples/plugins/redact-paths/dev.lulu/hook", SHAPE),
    ("examples/sdk-agent", SHAPE),
    ("sdk/capabilities-core", SHAPE),
    ("sdk/config", SHAPE),
    ("sdk/context-store", SHAPE),
    ("sdk/credential-store", SHAPE),
    ("sdk/integrations", SHAPE),
    ("sdk/keyed-http", SHAPE),
    ("sdk/lulu-sdk", SHAPE),
    ("sdk/model", SHAPE),
    ("sdk/poisoned-lock", SHAPE),
    ("sdk/providers", SHAPE),
    ("sdk/redaction", SHAPE),
    ("sdk/secure-storage", SHAPE),
    ("sdk/session-state", SHAPE),
    ("sdk/sessions", SHAPE),
    ("sdk/shell-jobs", SHAPE),
    ("sdk/shell-syntax", SHAPE),
    ("sdk/telemetry", SHAPE),
    ("sdk/tool-macro", SHAPE),
    ("sdk/tool-types", SHAPE),
    ("sdk/workspace-files", SHAPE),
    ("sdk/agent/src/conversation", AGENT_FOLDER_SHAPE),
    ("sdk/agent/src/input", AGENT_FOLDER_SHAPE),
    ("sdk/agent/src/op_loop", AGENT_FOLDER_SHAPE),
    ("sdk/agent/src/panics", AGENT_FOLDER_SHAPE),
    ("sdk/agent/src/present", AGENT_FOLDER_SHAPE),
    ("sdk/agent/src/sessions", AGENT_FOLDER_SHAPE),
    ("sdk/agent/src/turn", TURN_SHAPE),
    ("sdk/agent/src/turn.rs", TURN_SHAPE),
    ("sdk/agent::NodeStatus", &["foreign-impl"]),
    ("sdk/agent::Trace", &["foreign-impl"]),
    ("sdk/agent::TraceTurn", &["foreign-impl"]),
    ("sdk/agent::Transcript", &["foreign-impl"]),
    ("sdk/agent::TurnStatus", &["foreign-impl"]),
    (
        "clients/acp",
        &[
            "expect-too_many_arguments",
            "expect-too_many_lines",
            "foreign-impl",
            "long-file",
            "wide-module",
            "wide-struct",
        ],
    ),
    ("clients/cli/src/app", LOOP_SHAPE),
    ("clients/cli/src/events", LOOP_SHAPE),
    ("clients/cli/src/modes", LOOP_SHAPE),
    ("clients/cli/src/runtime", LOOP_SHAPE),
    ("clients/cli::App", &["foreign-impl"]),
    ("clients/app", APP_SHAPE),
];

/// Rows a held place keeps, each `(rule, key, ceiling)`: wide on purpose,
/// by a decision the design page states, so the place still holds the rule
/// at zero for every other key, and for this one past its ceiling. A kept
/// row stays in the baseline and cannot grow past its count: the held place
/// refuses a count over the ceiling, observed or in the baseline, before a
/// bless can write it; the only way one is added or raised is a review of
/// this list.
pub(crate) const KEPT: &[(&str, &str, usize)] = &[
    // `foundations.md` §4: each field is the design's token by its name.
    ("wide-struct", "clients/app/src/theme.rs:Tokens", 29),
];

/// Whether [`KEPT`] keeps the row `(rule, key)` at `count`: it names the
/// row, and `count` is within its ceiling.
fn is_kept(rule: &str, key: &str, count: usize) -> bool {
    KEPT.iter().any(|&(kept_rule, kept_key, ceiling)| {
        kept_rule == rule && kept_key == key && count <= ceiling
    })
}

/// Whether `key` is `prefix`, or continues it at a `/` or a `:`.
pub(crate) fn is_under(key: &str, prefix: &str) -> bool {
    key.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':']))
}

/// What to tell a contributor when `rows` (observed, or a baseline) holds a
/// row that [`HELD`] holds and [`KEPT`] does not keep at its count, or
/// `None` when it holds none.
pub(crate) fn over_held(rows: &Rows) -> Option<String> {
    let mut over: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for ((rule, key), count) in rows {
        if is_kept(rule, key, *count) {
            continue;
        }
        let held = HELD
            .iter()
            .any(|(prefix, rules)| rules.contains(&rule.as_str()) && is_under(key, prefix));
        if held {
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
        "This place has emptied this rule: fix the code. The baseline cannot take a \
         row of it back (`ratchet::HELD`).",
        &over,
    );
    Some(message)
}

/// What to tell a contributor when `rows` (observed, or a baseline) holds a
/// row of a rule in [`LIMITS`], or `None` when it holds none.
pub(crate) fn over_limits(rows: &Rows) -> Option<String> {
    let mut over: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for ((rule, key), count) in rows {
        if LIMITS.contains(&rule.as_str()) {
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
        "This rule has no rows: fix the code. The baseline cannot take a row of it \
         (`ratchet::LIMITS`).",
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
