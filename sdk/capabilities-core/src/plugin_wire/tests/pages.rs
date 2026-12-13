//! The two documentation pages, `docs/design/plugins.md` and `docs/plugins.md`:
//! their example lines are what the types write, and their timeouts are the
//! code's.

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::Value;

use super::parse;
use crate::plugin_wire::hook_points::to_value;
use crate::plugin_wire::*;

/// The request and response lines of the spec page, as (request,
/// response) pairs. Every line that opens with `{"jsonrpc"` must parse as
/// a request or a response, so an example with a typo cannot drop out of
/// the check, and every request is followed by its response.
fn page_examples(page: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = page
        .lines()
        .filter(|line| line.starts_with(r#"{"jsonrpc""#))
        .collect();
    let mut pairs = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if parse::<HookRequest>(line).is_ok() {
            let response = lines.get(index + 1).copied().unwrap_or_default();
            assert!(
                parse::<HookResponse>(response).is_ok(),
                "the page's request {line} is not followed by a response line"
            );
            pairs.push(((*line).to_owned(), response.to_owned()));
        } else {
            assert!(
                parse::<HookResponse>(line).is_ok(),
                "the page's line {line} is neither a request nor a response"
            );
        }
    }
    pairs
}

/// Parse a reply `result` for the method it answers.
fn parse_reply(method: HookMethod, result: &Value) -> Result<(), serde_json::Error> {
    let result = result.clone();
    match method {
        HookMethod::BeforeTurn => serde_json::from_value::<BeforeTurnReply>(result).map(drop),
        HookMethod::BeforeRequest => serde_json::from_value::<BeforeRequestReply>(result).map(drop),
        HookMethod::BeforeTool => parse_gate_reply(ToolPhase::BeforeTool, result).map(drop),
        HookMethod::BeforeToolEgress => {
            parse_gate_reply(ToolPhase::BeforeToolEgress, result).map(drop)
        }
        HookMethod::AfterTool => serde_json::from_value::<AfterToolReply>(result).map(drop),
        HookMethod::BeforeFinish => serde_json::from_value::<BeforeFinishReply>(result).map(drop),
        HookMethod::AfterFinish => serde_json::from_value::<AfterFinishReply>(result).map(drop),
        HookMethod::AfterTurn | HookMethod::SessionStart | HookMethod::SessionEnd => {
            serde_json::from_value::<AckReply>(result).map(drop)
        }
        HookMethod::Describe => serde_json::from_value::<DescribeReply>(result).map(drop),
    }
}

#[test]
fn the_spec_pages_examples_parse_and_the_fixtures_are_among_them() {
    check_page(include_str!("../../../../../docs/design/plugins.md"));
}

/// `docs/plugins.md`, the page for plugin authors, is held to the same
/// rule: its example lines are what the types write, and it shows each
/// hook's fixture, so the page cannot drift from the goldens.
#[test]
fn the_authors_pages_examples_parse_and_the_fixtures_are_among_them() {
    check_page(include_str!("../../../../../docs/plugins.md"));
}

fn check_page(page: &str) {
    let examples = page_examples(page);
    let mut fixture_shown = BTreeSet::new();
    for (request_line, response_line) in &examples {
        let request: HookRequest = parse(request_line).unwrap();
        let response: HookResponse = parse(response_line).unwrap();
        assert_eq!(response.id(), request.id);
        // The request line is what the types write, byte for byte.
        assert_eq!(&request.to_line(), request_line, "the page's request line");
        if let HookResponse::Success(success) = &response {
            parse_reply(request.method, &success.result).unwrap_or_else(|error| {
                panic!("{response_line}: {error}");
            });
        }
        let fixture = match request.method.hook_point() {
            Some(point) => point.fixture_params(),
            None => to_value(&DescribeIn::fixture()),
        };
        if request.params == fixture {
            fixture_shown.insert(request.method);
        }
    }
    for point in HookPoint::ALL {
        assert!(
            fixture_shown.contains(&point.method()),
            "the page shows no example line equal to the {} fixture",
            point.as_str()
        );
    }
    assert!(fixture_shown.contains(&HookMethod::Describe));
}

/// Each `Default timeout` row of the page's hook sections equals
/// [`HookPoint::default_timeout`] for the points its heading names.
#[test]
fn default_timeouts_match_the_page() {
    let page = include_str!("../../../../../docs/design/plugins.md");
    let mut points: Vec<HookPoint> = Vec::new();
    let mut seen = BTreeSet::new();
    for line in page.lines() {
        if let Some(heading) = line.strip_prefix("### ") {
            points = heading
                .split(" and ")
                .filter_map(HookPoint::parse)
                .collect();
        } else if let Some(row) = line.strip_prefix("| Default timeout | ") {
            let seconds: u64 = row
                .trim_end_matches(" |")
                .trim_end_matches(" s")
                .parse()
                .unwrap();
            assert!(!points.is_empty(), "a timeout row outside a hook section");
            for point in &points {
                assert_eq!(
                    point.default_timeout(),
                    Duration::from_secs(seconds),
                    "{}",
                    point.as_str()
                );
                seen.insert(*point);
            }
        }
    }
    assert_eq!(seen, HookPoint::ALL.into_iter().collect::<BTreeSet<_>>());
}
