//! Reads the per-request lines lulu writes to its daily log
//! (`target: model::request`, one per completed model request), from a run's
//! throwaway home.

use std::path::Path;

/// One model request, as the log recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestLine {
    pub(crate) input_tokens: u64,
    pub(crate) cached_tokens: u64,
    pub(crate) output_tokens: u64,
    /// Absent when the response was not streamed.
    pub(crate) first_token_ms: Option<u64>,
    pub(crate) total_ms: u64,
}

/// The request line in one log line (JSON), if it is one.
pub(crate) fn parse_line(line: &str) -> Option<RequestLine> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value.get("target")?.as_str()? != "model::request" {
        return None;
    }
    let fields = value.get("fields")?;
    let count = |name: &str| fields.get(name).and_then(serde_json::Value::as_u64);
    Some(RequestLine {
        input_tokens: count("input_tokens")?,
        cached_tokens: count("cached_tokens")?,
        output_tokens: count("output_tokens")?,
        first_token_ms: count("first_token_ms"),
        total_ms: count("total_ms")?,
    })
}

/// Every request line in the daily logs under `<home>/.lulu/logs`, oldest first.
pub(crate) fn read_requests(home: &Path) -> Vec<RequestLine> {
    let logs = home.join(".lulu").join("logs");
    let Ok(entries) = std::fs::read_dir(logs) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("lulu.log"))
        })
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .flat_map(|text| text.lines().filter_map(parse_line).collect::<Vec<_>>())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = r#"{"timestamp":"2026-10-03T10:00:00.1Z","level":"INFO","fields":{"message":"model request finished","model":"m","input_tokens":3024,"cached_tokens":3018,"output_tokens":8,"first_token_ms":110,"total_ms":190},"target":"model::request"}"#;

    #[test]
    fn a_request_line_is_read_with_its_numbers() {
        assert_eq!(
            parse_line(LINE),
            Some(RequestLine {
                input_tokens: 3024,
                cached_tokens: 3018,
                output_tokens: 8,
                first_token_ms: Some(110),
                total_ms: 190,
            })
        );
    }

    #[test]
    fn a_response_that_was_not_streamed_has_no_first_token() {
        let line = LINE.replace(r#""first_token_ms":110,"#, "");
        assert_eq!(parse_line(&line).expect("a request").first_token_ms, None);
    }

    #[test]
    fn other_lines_are_not_requests() {
        let other = LINE.replace("model::request", "agent::runtime");
        assert_eq!(parse_line(&other), None);
        assert_eq!(parse_line("not json"), None);
        assert_eq!(
            parse_line(r#"{"level":"WARN","fields":{"message":"x"},"target":"capa"}"#),
            None
        );
    }

    #[test]
    fn the_daily_logs_of_a_home_are_read_in_order() {
        let home = tempfile::tempdir().expect("a home");
        let logs = home.path().join(".lulu").join("logs");
        std::fs::create_dir_all(&logs).expect("logs");
        let second = LINE.replace("3024", "5");
        std::fs::write(
            logs.join("lulu.log.2026-10-04"),
            format!("{second}\nnoise\n"),
        )
        .expect("write");
        std::fs::write(logs.join("lulu.log.2026-10-03"), format!("{LINE}\n")).expect("write");
        std::fs::write(logs.join("lulu.raw.2026-10-03"), format!("{LINE}\n")).expect("write");

        let inputs: Vec<u64> = read_requests(home.path())
            .iter()
            .map(|request| request.input_tokens)
            .collect();
        assert_eq!(inputs, [3024, 5], "raw captures are not request logs");
        assert!(read_requests(&home.path().join("elsewhere")).is_empty());
    }
}
