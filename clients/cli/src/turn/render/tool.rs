//! Step rows (design spec §9.6): `✓ Read    path   112 lines · 12ms`, the
//! folded `✓ Read    3 files  ▸   31ms`, the `└` rows a failure adds, and
//! the `✓ Edit … +2 −1 · 22ms` row over a diff (§9.7).

use agent::capabilities_core::ToolIdentity;
use agent::ToolLabel;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;

use super::RIGHT_MARGIN;
use crate::format;
use crate::glyph::Glyph;
use crate::theme::theme;
use crate::tui::WidthTier;
use crate::turn::step;
use crate::turn::{ToolStatus, TurnBlock};
use crate::ui_text::display_width;

/// The verb column: a verb is padded to this many cells (§9.6).
const VERB_CELLS: usize = 8;
/// A target narrower than this gives up the meta instead.
const MIN_TARGET: usize = 12;

/// The one summary line of the question card's preview (design spec §9.11)
/// for a call that is neither a command nor a file change it can preview
/// (those preview as `$ command` and a diff). The agent forwards raw `args` and knows no
/// capability's argument schema, so which key carries the meaningful value
/// is the frontend's knowledge. Values are quoted so the line reads as the
/// thing being allowed; a skill's trust prompt names the skill rather than
/// its hash.
pub(crate) fn approval_summary(name: &str, args: &Value) -> String {
    match ToolIdentity::parse(name) {
        Some(identity) if identity.uses_path_arg() => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            format!("\"{path}\"")
        }
        Some(ToolIdentity::UseSkill) => {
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

/// Render a step: its row, then the `└` rows a failure (or the user's own
/// `!cmd`) adds. An edit or write that succeeded is drawn as its diff.
///
/// ```text
///   ✓ Read    clients/cli/src/slash/status.rs          112 lines · 12ms
///   ✗ Run     cargo test                                  exit 101 · 6.2s
///     └ test result: FAILED. 11 passed; 1 failed
/// ```
///
/// On a running step `elapsed_ms` is how long it has run so far: the row
/// says `running 4s`.
pub(super) fn render_tool_call_block(
    name: &str,
    label: &ToolLabel,
    status: ToolStatus,
    result: Option<&str>,
    elapsed_ms: Option<u64>,
    width: usize,
) -> Vec<Line<'static>> {
    if let Some(diff) =
        result.and_then(|result| crate::turn::diff_render::diff(name, status, result, width))
    {
        return render_diff_step(name, label, diff, elapsed_ms, width);
    }
    let glyph = match status {
        ToolStatus::Done => Glyph::Done.span(),
        ToolStatus::Running => Glyph::StepRunning.span(),
        ToolStatus::Error => Glyph::Failed.span(),
    };
    let meta = if matches!(status, ToolStatus::Running) {
        elapsed_ms
            .map(|ms| format!("running {}", format::whole_seconds(ms / 1000)))
            .unwrap_or_default()
    } else {
        step::meta(name, status, result, elapsed_ms)
    };
    let mut out = vec![step_line(
        glyph,
        &label.verb,
        |budget| {
            vec![Span::styled(
                step::target(label, budget, WidthTier::of(width)),
                Style::default().fg(theme().muted),
            )]
        },
        &hint_meta(&meta),
        width,
    )];
    // `    └ ` (gutter, indent, glyph) comes off the row's width.
    let body_width = width.saturating_sub(RIGHT_MARGIN as usize + 6).max(8);
    for (at, (text, error)) in step::output(name, status, result).into_iter().enumerate() {
        let style = Style::default().fg(if error { theme().err } else { theme().hint });
        for (row, piece) in textwrap::wrap(&text, body_width).into_iter().enumerate() {
            let lead = if at == 0 && row == 0 {
                Glyph::Output.span()
            } else {
                Span::raw("  ")
            };
            out.push(Line::from(vec![
                Span::raw("    "),
                lead,
                Span::styled(piece.into_owned(), style),
            ]));
        }
    }
    out
}

/// The call the model is writing, while its arguments stream (§9.6): the
/// verb its tool declares, `…` where the target will be, and how long it has
/// been written (`writing 4s`). Short of room the meta goes, as a step's does.
pub(super) fn render_pending_call(verb: &str, elapsed_ms: u64, width: usize) -> Line<'static> {
    let meta = format!("writing {}", format::whole_seconds(elapsed_ms / 1000));
    step_line(
        Glyph::StepRunning.span(),
        verb,
        |_| vec![Span::styled("…", Style::default().fg(theme().muted))],
        &hint_meta(&meta),
        width,
    )
}

/// Three or more reads or searches in a row as one row:
/// `✓ Read    3 files  ▸   31ms`, with the time their calls took together.
/// The verb is the first step's own (they fold by kind, so they share it).
pub(super) fn render_folded_steps(steps: &[TurnBlock], width: usize) -> Vec<Line<'static>> {
    let Some((verb, (one, many))) = steps.first().and_then(|first| {
        let noun = agent::turn::steps::fold_verb(first)?.fold_noun()?;
        match first {
            TurnBlock::ToolCall { label, .. } => Some((label.verb.as_str(), noun)),
            _ => None,
        }
    }) else {
        return Vec::new();
    };
    let noun = if steps.len() == 1 { one } else { many };
    let elapsed: u64 = steps
        .iter()
        .filter_map(|block| match block {
            TurnBlock::ToolCall { elapsed_ms, .. } => *elapsed_ms,
            _ => None,
        })
        .sum();
    let count = format!("{} {noun}", steps.len());
    vec![step_line(
        Glyph::Done.span(),
        verb,
        |_| {
            vec![
                Span::styled(count, Style::default().fg(theme().muted)),
                Span::raw("  "),
                Span::styled(
                    Glyph::fold(false).as_str(),
                    Style::default().fg(theme().hint),
                ),
            ]
        },
        &hint_meta(&format::duration(elapsed)),
        width,
    )]
}

/// An edit or write drawn as its diff (§9.7): the step row in the tool's own
/// words (its `ToolStart` label) with the `+N −M` counts in `ok` and `err`
/// before the time, then the diff's rows. A `write` that replaced a file
/// reads `Edit`, as `edit` declares it, so the row says what the card asked
/// (`Edit a file?`).
fn render_diff_step(
    name: &str,
    label: &ToolLabel,
    diff: crate::turn::diff_render::Diff,
    elapsed_ms: Option<u64>,
    width: usize,
) -> Vec<Line<'static>> {
    let mut meta = diff_counts(&diff);
    if let Some(ms) = elapsed_ms {
        meta.extend(hint_meta(&format!(
            "{}{}",
            format::FACT_SEPARATOR,
            format::duration(ms)
        )));
    }
    let replaced =
        step::Verb::of(name) == Some(step::Verb::Create) && diff.verb == step::Verb::Edit;
    let verb = if replaced {
        ToolIdentity::Edit.display().verb.into_owned()
    } else {
        label.verb.clone()
    };
    let mut out = vec![step_line(
        Glyph::Done.span(),
        &verb,
        |budget| {
            vec![Span::styled(
                step::target(label, budget, WidthTier::of(width)),
                Style::default().fg(theme().muted),
            )]
        },
        &meta,
        width,
    )];
    out.extend(diff.rows);
    out
}

/// A diff's `+N −M` counts in `ok` and `err` (a new file has no `−`).
pub(crate) fn diff_counts(diff: &crate::turn::diff_render::Diff) -> Vec<Span<'static>> {
    let mut counts = vec![Span::styled(
        format!("+{}", diff.added),
        Style::default().fg(theme().ok),
    )];
    if diff.verb == step::Verb::Edit {
        counts.push(Span::raw(" "));
        counts.push(Span::styled(
            format!("−{}", diff.removed),
            Style::default().fg(theme().err),
        ));
    }
    counts
}

/// A step's meta in `hint`; nothing for an empty one.
fn hint_meta(meta: &str) -> Vec<Span<'static>> {
    if meta.is_empty() {
        return Vec::new();
    }
    vec![Span::styled(
        meta.to_string(),
        Style::default().fg(theme().hint),
    )]
}

/// One step row: gutter, `glyph`, the verb padded to 8 cells in bold, the
/// target in `muted`, and `meta` (styled spans) ending two cells before the
/// edge.
/// `target` is given the cells it may fill; when fewer than [`MIN_TARGET`]
/// are left beside the meta, the meta goes.
fn step_line(
    glyph: Span<'static>,
    label: &str,
    target: impl FnOnce(usize) -> Vec<Span<'static>>,
    meta: &[Span<'static>],
    width: usize,
) -> Line<'static> {
    let verb = if display_width(label) < VERB_CELLS {
        format!("{label}{}", " ".repeat(VERB_CELLS - display_width(label)))
    } else {
        format!("{label} ")
    };
    let edge = width.saturating_sub(RIGHT_MARGIN as usize);
    let used = 2 + display_width(glyph.content.as_ref()) + display_width(&verb);
    let meta_width: usize = meta
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum();
    let beside_meta = edge.saturating_sub(used + meta_width + 2);
    let (budget, meta, meta_width) = if meta.is_empty() || beside_meta < MIN_TARGET {
        (edge.saturating_sub(used), &[][..], 0)
    } else {
        (beside_meta, meta, meta_width)
    };
    let mut spans = vec![
        Span::raw("  "),
        glyph,
        Span::styled(
            verb,
            Style::default()
                .fg(theme().text)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    spans.extend(target(budget));
    if !meta.is_empty() {
        let filled: usize = spans
            .iter()
            .map(|span| display_width(span.content.as_ref()))
            .sum();
        let pad = edge.saturating_sub(filled + meta_width).max(1);
        spans.push(Span::raw(" ".repeat(pad)));
        spans.extend_from_slice(meta);
    }
    Line::from(spans)
}
