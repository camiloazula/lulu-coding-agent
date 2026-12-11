//! The bench's result: what each run did, and the table that sums it up.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::log::RequestLine;

/// One run of one task.
pub(crate) struct RunResult {
    pub(crate) task: &'static str,
    /// `None` when the run passed; otherwise why it did not.
    pub(crate) failure: Option<String>,
    pub(crate) requests: Vec<RequestLine>,
    /// `edit` calls that failed, from the session journal.
    pub(crate) failed_edits: usize,
    pub(crate) wall_ms: u64,
}

fn mean(total: u64, count: usize) -> u64 {
    total / u64::try_from(count.max(1)).unwrap_or(1)
}

/// `total / count` with one decimal, so a change of under one request a run
/// still shows.
fn mean_tenths(total: u64, count: usize) -> String {
    let tenths = total * 10 / u64::try_from(count.max(1)).unwrap_or(1);
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn sum(requests: &[RequestLine], field: fn(&RequestLine) -> u64) -> u64 {
    requests.iter().map(field).sum()
}

/// One table row for `runs` (all of the same task, or all of them).
fn row(label: &str, runs: &[&RunResult]) -> String {
    let passed = runs.iter().filter(|run| run.failure.is_none()).count();
    let requests: Vec<RequestLine> = runs
        .iter()
        .flat_map(|run| run.requests.iter().cloned())
        .collect();
    let input = sum(&requests, |r| r.input_tokens);
    let cached = sum(&requests, |r| r.cached_tokens);
    let first: Vec<u64> = requests.iter().filter_map(|r| r.first_token_ms).collect();
    let share = (cached * 100).checked_div(input).unwrap_or(0);
    // No timed request (nothing streamed, or no request at all) is "-", not 0.
    let first_token = if first.is_empty() {
        "-".to_string()
    } else {
        mean(first.iter().sum(), first.len()).to_string()
    };
    let failed_edits: usize = runs.iter().map(|run| run.failed_edits).sum();
    format!(
        "| {label} | {passed}/{} | {} | {} | {} | {} | {share}% | {first_token} | {} |",
        runs.len(),
        mean_tenths(u64::try_from(failed_edits).unwrap_or(0), runs.len()),
        mean_tenths(u64::try_from(requests.len()).unwrap_or(0), runs.len()),
        mean(input, runs.len()),
        mean(cached, runs.len()),
        mean(runs.iter().map(|run| run.wall_ms).sum(), runs.len()) / 1000,
    )
}

/// The Markdown table: one row per task and a total. Means are per run.
pub(crate) fn table(results: &[RunResult]) -> String {
    let mut names: Vec<&'static str> = Vec::new();
    for result in results {
        if !names.contains(&result.task) {
            names.push(result.task);
        }
    }
    let mut lines = vec![
        "| task | passed | failed edits | requests | input tokens | cached tokens | cached share | first token ms | wall s |".to_string(),
        "|---|---|---|---|---|---|---|---|---|".to_string(),
    ];
    for name in names {
        let runs: Vec<&RunResult> = results.iter().filter(|run| run.task == name).collect();
        lines.push(row(name, &runs));
    }
    let all: Vec<&RunResult> = results.iter().collect();
    lines.push(row("**all**", &all));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(input: u64, cached: u64, first: Option<u64>) -> RequestLine {
        RequestLine {
            input_tokens: input,
            cached_tokens: cached,
            output_tokens: 10,
            first_token_ms: first,
            total_ms: 500,
        }
    }

    fn run(task: &'static str, failure: Option<&str>, requests: Vec<RequestLine>) -> RunResult {
        RunResult {
            task,
            failure: failure.map(str::to_string),
            requests,
            failed_edits: 0,
            wall_ms: 10_000,
        }
    }

    #[test]
    fn the_table_sums_each_task_and_all() {
        let results = vec![
            run(
                "edit",
                None,
                vec![request(1000, 0, Some(400)), request(1100, 1000, Some(100))],
            ),
            run(
                "edit",
                Some("a 30 is left"),
                vec![request(1000, 500, Some(200))],
            ),
            run("fix", None, vec![request(2000, 1000, None)]),
        ];
        let table = table(&results);
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 5, "{table}");
        // edit: 2 runs, 3 requests (mean 1.5), input 3100 (mean 1550),
        // cached 1500 (mean 750), 48% cached, first tokens mean 233 ms.
        assert_eq!(
            lines[2],
            "| edit | 1/2 | 0.0 | 1.5 | 1550 | 750 | 48% | 233 | 10 |"
        );
        // fix: no first token timed, so "-" and not an instant 0.
        assert_eq!(
            lines[3],
            "| fix | 1/1 | 0.0 | 1.0 | 2000 | 1000 | 50% | - | 10 |"
        );
        assert!(lines[4].starts_with("| **all** | 2/3 | "), "{}", lines[4]);
    }

    #[test]
    fn failed_edits_are_a_mean_a_run_with_a_tenth_of_resolution() {
        let mut worse = run("edit", None, vec![request(1000, 0, Some(1))]);
        worse.failed_edits = 3;
        let mut better = run("edit", None, vec![request(1000, 0, Some(1))]);
        better.failed_edits = 0;
        let mut other = run("rename", None, vec![request(1000, 0, Some(1))]);
        other.failed_edits = 1;
        let table = table(&[worse, better, other]);
        let lines: Vec<&str> = table.lines().collect();
        assert!(
            lines[0].starts_with("| task | passed | failed edits | requests |"),
            "{table}"
        );
        assert!(lines[2].starts_with("| edit | 2/2 | 1.5 | "), "{table}");
        assert!(lines[3].starts_with("| rename | 1/1 | 1.0 | "), "{table}");
        assert!(lines[4].starts_with("| **all** | 3/3 | 1.3 | "), "{table}");
    }

    #[test]
    fn a_run_with_no_requests_does_not_divide_by_zero() {
        let table = table(&[run("edit", Some("no answer"), Vec::new())]);
        assert!(
            table.contains("| edit | 0/1 | 0.0 | 0.0 | 0 | 0 | 0% | - | 10 |"),
            "{table}"
        );
    }
}
