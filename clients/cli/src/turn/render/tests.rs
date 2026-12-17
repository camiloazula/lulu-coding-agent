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

/// The reasoning's tail starts where a character begins, at or after the
/// bytes it keeps: at width 20 a row holds 14 columns and the tail keeps the
/// last 224 bytes of a line. The line is eight `a`s, a character and `count`
/// `b`s; each entry is the bytes of the three rows drawn.
#[test]
fn the_reasoning_tail_starts_where_a_character_begins() {
    let rows = ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let rows: Vec<String> = (220..=224)
                .map(|count| {
                    let line = format!("aaaaaaaa{character}{}", "b".repeat(count));
                    reasoning_tail(&line, 20)
                        .iter()
                        .map(|row| line_text(row).trim_start().len().to_string())
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .collect();
            format!("{character} {}", rows.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        rows,
        "é 14/14/13 14/14/13 14/14/13 14/14/13 14/14/14, \
         € 14/14/12 14/14/12 14/14/12 14/14/13 14/14/14, \
         😀 14/14/10 14/14/11 14/14/12 14/14/13 14/14/14"
    );
}
