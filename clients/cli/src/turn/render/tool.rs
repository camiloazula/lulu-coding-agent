use agent::capabilities_core::ToolIdentity;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;

use super::RIGHT_MARGIN;
use crate::format;
use crate::glyph::Glyph;
use crate::theme::theme;
use crate::turn::ToolStatus;

// ── tool arg summary ──────────────────────────────────────────────────────────

/// One-line argument summary that fills the parens in the tool header.
/// Unquoted so the tool call reads as a natural function-call expression
/// — `bash(ls -R)`, `read(Cargo.toml)` — rather than the JSON-y
/// `bash("ls -R")` shape.
/// A path argument is shown relative to the workspace and shortened from
/// the left to `path_width` cells.
fn tool_summary(name: &str, args: &Value, path_width: usize) -> String {
    match ToolIdentity::parse(name) {
        Some(ToolIdentity::Bash) => {
            let cmd = args["command"].as_str().unwrap_or("");
            let t: String = cmd.chars().take(80).collect();
            t.lines().next().unwrap_or("").to_string()
        }
        Some(identity) if identity.uses_path_arg() => {
            let path = args["path"].as_str().unwrap_or("");
            let workspace = std::env::current_dir().ok();
            format::path(path, workspace.as_deref(), path_width)
        }
        _ => {
            if let Some(value) = args.get("value").and_then(Value::as_str) {
                return value.to_string();
            }
            if let Some(p) = args["path"].as_str() {
                return p.to_string();
            }
            if let Value::Object(m) = args {
                if let Some((k, v)) = m.iter().next() {
                    let vs = match v {
                        Value::String(s) => s.chars().take(40).collect::<String>(),
                        other => other.to_string(),
                    };
                    return format!("{k}={vs}");
                }
            }
            String::new()
        }
    }
}

/// Short, human-readable summary of a tool call's arguments for the
/// interactive approval prompt (`Allow bash("rm -rf …")?`). This is the CLI's
/// own presentation of a call — the agent forwards raw `args` and knows no
/// capability's argument schema, so the schema knowledge (which key names carry
/// the human-meaningful value) lives here, in the frontend. Quotes values so
/// the prompt reads as a distinct thing being authorized, and special-cases
/// `use_skill` so the user sees the skill being trusted rather than its hash.
pub(crate) fn approval_summary(name: &str, args: &Value) -> String {
    match ToolIdentity::parse(name) {
        Some(ToolIdentity::Bash) => {
            let cmd = args.get("command").and_then(Value::as_str).unwrap_or("");
            let one_line: String = cmd.lines().next().unwrap_or("").chars().take(120).collect();
            format!("\"{one_line}\"")
        }
        Some(identity) if identity.uses_path_arg() => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            format!("\"{path}\"")
        }
        None if name == "use_skill" => {
            // Name the skill being trusted, not its hash — the generic
            // object summary below would render the alphabetically-first key
            // (`content_hash`), leaving the user approving blind.
            let skill = args.get("skill").and_then(Value::as_str).unwrap_or("");
            let root = args.get("root").and_then(Value::as_str).unwrap_or("");
            let dir = args.get("directory").and_then(Value::as_str).unwrap_or("");
            format!("{root} skill \"{skill}\" ({dir})")
        }
        _ => {
            if let Some(p) = args.get("path").and_then(Value::as_str) {
                return format!("\"{p}\"");
            }
            if let Value::Object(m) = args {
                if let Some((k, v)) = m.iter().next() {
                    let vs = match v {
                        Value::String(s) => {
                            let t: String = s.chars().take(60).collect();
                            format!("\"{t}\"")
                        }
                        other => other.to_string(),
                    };
                    return format!("{k}: {vs}");
                }
            }
            String::new()
        }
    }
}

/// Pull a human-readable line out of a tool result.
///
/// lulu tools wrap their output in a small envelope:
/// `{"code": "ok"|"error"|"truncated", "summary": "…", "data": {…}, "error": "…"?}`.
/// The renderer wants ONLY the summary (for ok/truncated) or the error
/// message (for error). Rendering the raw JSON — which was the prior
/// behavior — leaks model-facing structure into the user's view.
///
/// Falls back to a truncated `first_line` of the raw string when the
/// payload isn't JSON (external tools / legacy responses) so we never
/// silently swallow output.
fn tool_result_summary(json_str: &str, status: &ToolStatus) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(json_str) {
        if matches!(status, ToolStatus::Error) {
            if let Some(e) = v.get("error").and_then(Value::as_str) {
                return e.to_string();
            }
        }
        if let Some(s) = v.get("summary").and_then(Value::as_str) {
            return s.to_string();
        }
    }
    first_line(json_str, 200)
}

fn first_line(s: &str, max: usize) -> String {
    let flat = s.replace('\n', "↵ ");
    crate::ui_text::truncate_to_width(&flat, max)
}

/// Render a tool-call block as a compact header plus indented result:
///
/// ```text
///   ✓ bash (ls -R)
///     └ exit=0: Cargo.lock + 41 more entries
/// ```
///
/// Header: 2-space gutter, status icon, bold tool name, dim args in
/// parens. Body (when a result is available): a child row prefixed by
/// `└` that quotes the tool's own `summary` (or `error`) field — NOT
/// the raw JSON envelope, which is model-facing plumbing the user
/// shouldn't see. Errors switch the icon AND the body color to red so
/// failures are visible at a glance.
///
/// Long summaries are pre-wrapped with `subsequent_indent` aligned
/// under the text (past the `└`), so continuation rows read as a
/// single attached thought, not a new event.
pub(super) fn render_tool_call_block(
    name: &str,
    args: &Value,
    status: &ToolStatus,
    result: Option<&str>,
    elapsed_ms: Option<u64>,
    width: usize,
) -> Vec<Line<'static>> {
    // Polished diff rendering for edit/write tools. Falls back to the
    // generic envelope render below when the call failed, the sandbox
    // returned a `truncated` capture, or this isn't an edit/write
    // tool.
    if let Some(result_json) = result {
        if let Some(lines) =
            crate::turn::diff_render::render_diff_block(name, args, status, result_json, width)
        {
            return lines;
        }
    }

    // A path argument is shortened so the header fits the row: gutter,
    // glyph, name, the parens and the right margin come off the width.
    let path_width = width
        .saturating_sub(2 + 2 + 3 + RIGHT_MARGIN as usize)
        .saturating_sub(crate::ui_text::display_width(name))
        .max(12);
    let summary = tool_summary(name, args, path_width);
    // Per-status glyph: completed work shows ✓, a live call the spinner's
    // first frame, local informational/warning results show i/!, and
    // failures show ✗. The match is exhaustive over `ToolStatus`, so there is
    // no generic fallback marker.
    let (icon, icon_color, body_color) = match status {
        ToolStatus::Done => (Glyph::Done.as_str(), theme().ok, theme().hint),
        ToolStatus::Running => (Glyph::Running.as_str(), theme().accent, theme().hint),
        ToolStatus::Info => ("i", theme().info, theme().hint),
        ToolStatus::Warning => ("!", theme().warn, theme().warn),
        ToolStatus::Error => (Glyph::Failed.as_str(), theme().err, theme().err),
    };

    // Header shape: `✓ name (args)` — bold name, dim args wrapped in
    // dim parens. Single space between name and the opening paren.
    // No-arg tools (empty `summary`) emit just `✓ name`.
    let mut header_spans = vec![
        Span::raw("  "),
        Span::styled(format!("{icon} "), Style::default().fg(icon_color)),
        Span::styled(
            name.to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ];
    if !summary.is_empty() {
        header_spans.push(Span::styled(" (", Style::default().fg(theme().hint)));
        header_spans.push(Span::styled(summary, Style::default().fg(theme().hint)));
        header_spans.push(Span::styled(")", Style::default().fg(theme().hint)));
    }
    // Right-aligned dim elapsed (e.g. `40ms`, `4.1s`): pad so the duration's
    // last cell lands at `width - RIGHT_MARGIN`. Omitted while the call is
    // still running (`None`) — the live Working bar carries elapsed then.
    // When the header already fills the row (a long path/command), the
    // duration is dropped rather than forced past the margin or wrapped onto
    // a second line: it's supplementary, and a clean header wins.
    if let Some(ms) = elapsed_ms {
        let meta = format::duration(ms);
        let used: usize = header_spans
            .iter()
            .map(|span| crate::ui_text::display_width(span.content.as_ref()))
            .sum();
        let target = width.saturating_sub(RIGHT_MARGIN as usize);
        // Require room for the duration plus at least one separating space
        // within the target column; otherwise omit it (no overflow, no wrap).
        if let Some(pad) = target.checked_sub(used + crate::ui_text::display_width(meta.as_str())) {
            if pad >= 1 {
                header_spans.push(Span::raw(" ".repeat(pad)));
                header_spans.push(Span::styled(meta, Style::default().fg(theme().hint)));
            }
        }
    }
    let mut out = vec![Line::from(header_spans)];

    if let Some(raw) = result {
        let body = tool_result_summary(raw, status);
        // Indent layout for the child row:
        //   "    └ "  →  2-col gutter + 2-col tool indent + glyph + space
        //   "      "  →  same 6-col offset for wrap continuations so the
        //                text stays in a single visual column.
        let body_width = width.saturating_sub(RIGHT_MARGIN as usize).max(8);
        let body_style = Style::default().fg(body_color);
        push_wrapped_tool_body(&mut out, &body, body_width, body_style);
    }
    out
}

fn push_wrapped_tool_body(
    out: &mut Vec<Line<'static>>,
    body: &str,
    body_width: usize,
    body_style: Style,
) {
    let first_indent = format!("    {}", Glyph::Output.marker());
    for (idx, raw_line) in body.lines().enumerate() {
        let initial_indent = if idx == 0 {
            first_indent.as_str()
        } else {
            "      "
        };
        if raw_line.is_empty() {
            out.push(Line::from(Span::styled(
                initial_indent.to_string(),
                body_style,
            )));
            continue;
        }
        let opts = textwrap::Options::new(body_width)
            .initial_indent(initial_indent)
            .subsequent_indent("      ");
        for piece in textwrap::wrap(raw_line, &opts) {
            out.push(Line::from(Span::styled(piece.to_string(), body_style)));
        }
    }
}
