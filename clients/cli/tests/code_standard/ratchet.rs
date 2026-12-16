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
    "duplicate-file-name",
    "duplicate-type-name",
    "expect-fn_params_excessive_bools",
    "expect-many_single_char_names",
    "expect-min_ident_chars",
    "expect-wildcard_imports",
    "glossary-type",
    "inline-tests",
    "param-name",
    "rule-number",
    "short-name",
    "sibling-names",
    "string-error",
    "ticket-number",
];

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
