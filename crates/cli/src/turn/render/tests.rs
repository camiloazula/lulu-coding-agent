use super::*;

#[test]
fn tool_elapsed_formats_ms_seconds_and_minutes() {
    assert_eq!(format_tool_elapsed(0), "0ms");
    assert_eq!(format_tool_elapsed(40), "40ms");
    assert_eq!(format_tool_elapsed(999), "999ms");
    assert_eq!(format_tool_elapsed(1000), "1.0s");
    assert_eq!(format_tool_elapsed(4100), "4.1s");
    assert_eq!(format_tool_elapsed(60_000), "1m0s");
    assert_eq!(format_tool_elapsed(65_000), "1m5s");
}

#[test]
fn status_glyphs_are_distinct_per_tool_state() {
    let args = serde_json::json!({ "path": "lib.rs" });
    // The status glyph is the second header span (after the 2-col gutter).
    let glyph = |status, elapsed| {
        render_tool_call_block("read", &args, &status, None, elapsed, 80)[0].spans[1]
            .content
            .to_string()
    };
    assert_eq!(glyph(ToolStatus::Done, Some(40)), "✓ ");
    assert_eq!(glyph(ToolStatus::Running, None), "● ");
    assert_eq!(glyph(ToolStatus::Error, Some(12)), "✗ ");
}

#[test]
fn done_row_ends_with_right_aligned_elapsed() {
    let args = serde_json::json!({ "path": "lib.rs" });
    let width = 80;
    let line =
        render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(40), width).remove(0);
    let last = line.spans.last().expect("header has spans");
    assert_eq!(last.content, "40ms");
    // The elapsed's last cell lands at `width - RIGHT_MARGIN`.
    let visual: usize = line.spans.iter().map(|s| s.content.chars().count()).sum();
    assert_eq!(visual, width - RIGHT_MARGIN as usize);
}

#[test]
fn long_header_drops_elapsed_instead_of_overflowing() {
    // A path long enough that the header alone reaches the right margin —
    // there is no room to right-align a duration within the target column.
    // (The header itself may exceed `width`; scrollback wraps it. The fix
    // is that we don't *add* a forced-padding duration on top of that.)
    let path = "a/very/deeply/nested/path/that/eats/the/whole/row/module.rs";
    let args = serde_json::json!({ "path": path });
    let line =
        render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(40), 40).remove(0);
    // The duration is dropped: the header still ends at its own closing
    // paren, with no padding + `ms` span pushed past the margin.
    assert_eq!(
        line.spans.last().unwrap().content,
        ")",
        "with no room, the header is left intact and the duration is omitted"
    );
}

#[test]
fn running_row_omits_elapsed() {
    let args = serde_json::json!({ "command": "cargo test" });
    let line =
        render_tool_call_block("bash", &args, &ToolStatus::Running, None, None, 80).remove(0);
    assert!(
        !line.spans.last().unwrap().content.ends_with("ms"),
        "a still-running row shows no duration"
    );
}
