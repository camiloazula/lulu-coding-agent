#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use ratatui::style::Modifier;

/// A step's rows for a call of `name(args)`, labelled as the agent labels it.
fn step_rows(
    name: &str,
    args: &serde_json::Value,
    status: ToolStatus,
    result: Option<&str>,
    elapsed_ms: Option<u64>,
    width: usize,
) -> Vec<Line<'static>> {
    let label = crate::registration::label_of(name, args);
    render_tool_call_block(name, &label, status, result, elapsed_ms, width)
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

mod gutters;
mod headers;
mod steps;
mod tables;
