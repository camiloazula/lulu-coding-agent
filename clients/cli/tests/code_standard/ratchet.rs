//! The baseline file: one `rule<TAB>key<TAB>count` row per key, sorted, and
//! what to tell a contributor when the code no longer matches it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The ratchet's rows: `(rule, key)` to the count today.
pub(crate) type Rows = BTreeMap<(String, String), usize>;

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
/// they are the same.
pub(crate) fn mismatch(baseline: &Rows, observed: &Rows) -> Option<String> {
    let mut grew: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut shrank: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (row, &now) in observed {
        match baseline.get(row) {
            None => grew
                .entry(&row.0)
                .or_default()
                .push(format!("{}\t{now}\t(new)", row.1)),
            Some(&was) if now > was => grew
                .entry(&row.0)
                .or_default()
                .push(format!("{}\t{now}\t(baseline {was})", row.1)),
            Some(&was) if now < was => shrank
                .entry(&row.0)
                .or_default()
                .push(format!("{}\t{now}\t(baseline {was})", row.1)),
            Some(_) => {}
        }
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
        "New or grown: fix the code; only if truly unavoidable add or raise the row, \
         with the reason in the pull request.",
        &grew,
    );
    section(
        &mut message,
        "Shrunk or gone: well done; lower or remove the row in the baseline.",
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
