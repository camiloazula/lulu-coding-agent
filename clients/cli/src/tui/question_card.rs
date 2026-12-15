//! The question card (design spec §9.11): an approval or a confirmation,
//! drawn above the input in a rounded `warn` border.
//!
//! ```text
//!   ╭──────────────────────────────────────────────────────────────╮
//!   │ ⊘ Run a command?            manual mode asks before commands │
//!   │   $ cargo test --workspace                                    │
//!   │   in ~/Development/lulu-coding-agent                          │
//!   │  › Allow once                                               y │
//!   │    Allow cargo test for this session                        a │
//!   │    Deny, and tell Lulu why                                  n │
//!   ╰──────────────────────────────────────────────────────────────╯
//!   ↑↓ move  ·  enter choose  ·  esc deny
//! ```
//!
//! A confirmation is the title (`⊘ Delete session 3fa2c1?` and what it
//! deletes, in `muted`) and its keys, `enter delete · esc keep`, inside the
//! card. The card owns one blank row above and one below.

use agent::present;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use crate::app::question::{
    action_of, ApprovalChoice, ApprovalPrompt, Confirmation, Preview, COMMAND_ROWS,
};
use crate::app::App;
use crate::glyph::Glyph;
use crate::runtime::terminal::Frame;
use crate::theme::theme;
use crate::ui_text::{display_width, fit_line_to_width, line_width};

/// Cells from the section's edge to the card's border: the content column.
const MARGIN: u16 = 2;
/// Cells between the border and the card's text.
const PADDING: u16 = 1;
/// The preview's indent under the title.
const INDENT: &str = "  ";

/// The rows the question section takes: the blank above, the card, the
/// approval's keys row, the blank below. Zero with no question open.
pub(crate) fn height(app: &App) -> u16 {
    let rows = if let Some(prompt) = &app.turn.approval_prompt {
        // Borders, title, preview, choices; then the keys row.
        2 + 1 + prompt.preview_rows() + prompt.choices().len() + 1
    } else if app.confirmation.is_some() {
        // Borders, question, keys.
        2 + 1 + 1
    } else {
        return 0;
    };
    u16::try_from(rows + 2).unwrap_or(u16::MAX)
}

/// The rows the question keeps on a short screen (§7): the card's borders,
/// its title and its choices (an approval), or its question and keys (a
/// confirmation). Zero with no question open.
pub(crate) fn least_height(app: &App) -> u16 {
    let rows = if let Some(prompt) = &app.turn.approval_prompt {
        2 + 1 + prompt.choices().len()
    } else if app.confirmation.is_some() {
        2 + 1 + 1
    } else {
        0
    };
    u16::try_from(rows).unwrap_or(u16::MAX)
}

/// What a question drawn in fewer rows than it asks for keeps: short of
/// rows, the blank rows go first, then an approval's keys row under the card
/// (each choice still shows its letter), then its preview from the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeptQuestionRows {
    above: u16,
    below: u16,
    keys: u16,
    preview: usize,
}

impl KeptQuestionRows {
    fn within(app: &App, rows: u16) -> Self {
        let mut short = height(app).saturating_sub(rows);
        let mut keep = |wanted: u16| {
            let cut = short.min(wanted);
            short -= cut;
            wanted - cut
        };
        let above = keep(1);
        let below = keep(1);
        let (keys, preview) = match &app.turn.approval_prompt {
            Some(prompt) => {
                let keys = keep(1);
                let preview = u16::try_from(prompt.preview_rows()).unwrap_or(u16::MAX);
                (keys, usize::from(keep(preview)))
            }
            None => (0, 0),
        };
        Self {
            above,
            below,
            keys,
            preview,
        }
    }
}

/// Draw the open question into `area` (its section).
pub(crate) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let keymap = crate::events::key_events::keymap(app);
    let kept = KeptQuestionRows::within(app, area.height);
    let keys_below = kept.keys > 0;
    let card_rows = area
        .height
        .saturating_sub(kept.above + kept.below + kept.keys);
    let card = Rect::new(
        area.x + MARGIN,
        area.y + kept.above,
        area.width.saturating_sub(2 * MARGIN),
        card_rows,
    );
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme().warn)),
        card,
    );
    let inner = Rect::new(
        card.x + 1 + PADDING,
        card.y + 1,
        card.width.saturating_sub(2 + 2 * PADDING),
        card.height.saturating_sub(2),
    );
    let width = inner.width as usize;
    let lines = match (&app.turn.approval_prompt, &app.confirmation) {
        (Some(prompt), _) => approval_lines(app, prompt, &keymap, width, kept.preview),
        (None, Some(confirmation)) => {
            confirmation_lines(confirmation, keymap.hint_line(width), width)
        }
        (None, None) => return,
    };
    for (at, line) in lines.into_iter().enumerate() {
        let Ok(offset) = u16::try_from(at) else { break };
        if offset >= inner.height {
            break;
        }
        let row = Rect::new(inner.x, inner.y + offset, inner.width, 1);
        frame.render_widget(Paragraph::new(line), row);
    }
    if keys_below {
        let row = Rect::new(
            card.x,
            card.bottom(),
            card.width,
            u16::from(card.bottom() < area.bottom()),
        );
        frame.render_widget(Paragraph::new(keymap.hint_line(row.width as usize)), row);
    }
}

/// An approval's rows inside the card: the title, the first `preview` rows
/// of the preview, the choices.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn approval_lines(
    app: &App,
    prompt: &ApprovalPrompt,
    keymap: &crate::keymap::Keymap,
    width: usize,
    preview: usize,
) -> Vec<Line<'static>> {
    let t = theme();
    let reason = prompt.reason(app.permission_mode());
    let mut lines = vec![spread(
        title(&prompt.title()),
        reason
            .map(|reason| vec![Span::styled(reason, Style::default().fg(t.hint))])
            .unwrap_or_default(),
        width,
    )];
    lines.extend(preview_lines(prompt, width).into_iter().take(preview));
    let focused = prompt.focused();
    for choice in prompt.choices() {
        let letter = keymap
            .choices()
            .iter()
            .find(|binding| binding.action == action_of(choice))
            .map(|binding| binding.label())
            .unwrap_or_default();
        lines.push(choice_line(
            prompt,
            choice,
            choice == focused,
            &letter,
            width,
        ));
    }
    lines
}

/// `⊘ Title?` in `warn` bold.
fn title(text: &str) -> Vec<Span<'static>> {
    vec![
        Glyph::Halted.span(),
        Span::styled(
            text.to_string(),
            Style::default()
                .fg(theme().warn)
                .add_modifier(Modifier::BOLD),
        ),
    ]
}

/// What the call would do: the command and its folder, the diff of an edit,
/// or one line summing it up.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn preview_lines(prompt: &ApprovalPrompt, width: usize) -> Vec<Line<'static>> {
    let t = theme();
    let indented = |spans: Vec<Span<'static>>| {
        let mut line = vec![Span::raw(INDENT)];
        line.extend(spans);
        fit_line_to_width(Line::from(line), width)
    };
    match &prompt.preview {
        Preview::Command { lines, dir } => {
            let mut rows: Vec<Line<'static>> = lines
                .iter()
                .take(COMMAND_ROWS)
                .enumerate()
                .map(|(at, text)| {
                    let lead = if at == 0 { "$ " } else { "  " };
                    indented(vec![
                        Span::styled(lead, Style::default().fg(t.muted)),
                        Span::styled(
                            text.clone(),
                            Style::default().fg(t.text).add_modifier(Modifier::BOLD),
                        ),
                    ])
                })
                .collect();
            if rows.is_empty() {
                rows.push(indented(vec![Span::styled(
                    "$ ",
                    Style::default().fg(t.muted),
                )]));
            }
            if lines.len() > COMMAND_ROWS {
                rows.push(indented(vec![Span::styled(
                    format!("  … {} more lines", lines.len() - COMMAND_ROWS),
                    Style::default().fg(t.hint),
                )]));
            }
            // The folder is shortened from the left, as every path is (§8).
            let budget = width.saturating_sub(display_width(INDENT) + display_width("in "));
            rows.push(indented(vec![Span::styled(
                format!("in {}", crate::format::path(dir, None, budget)),
                Style::default().fg(t.hint),
            )]));
            // What made the gate judge the line risky, one row each.
            rows.extend(
                prompt
                    .risk_rows()
                    .into_iter()
                    .map(|row| indented(vec![Span::styled(row, Style::default().fg(t.warn))])),
            );
            rows
        }
        Preview::File { path, .. } => {
            let Some(diff) = prompt.diff(width) else {
                return Vec::new();
            };
            let counts = crate::turn::render::diff_counts(&diff);
            let budget = width.saturating_sub(
                display_width(INDENT) + 1 + line_width(&Line::from(counts.clone())),
            );
            let shown =
                crate::format::path(path, Some(crate::turn::step::workspace_root()), budget);
            let mut rows = vec![spread(
                vec![
                    Span::raw(INDENT),
                    Span::styled(shown, Style::default().fg(t.muted)),
                ],
                counts,
                width,
            )];
            rows.extend(diff.rows);
            rows
        }
        Preview::Summary(summary) => vec![indented(vec![Span::styled(
            summary.clone(),
            Style::default().fg(t.muted),
        )])],
    }
}

/// One choice: the focus lead, the label (bold when focused), its letter on
/// the right; the focused row on `raised`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn choice_line(
    prompt: &ApprovalPrompt,
    choice: ApprovalChoice,
    focused: bool,
    letter: &str,
    width: usize,
) -> Line<'static> {
    let t = theme();
    let mut label_style = Style::default().fg(t.text);
    if focused {
        label_style = label_style.add_modifier(Modifier::BOLD);
    }
    let mut left = vec![if focused {
        Span::styled(
            format!(" {}", Glyph::Focus.marker()),
            Style::default().fg(t.accent),
        )
    } else {
        Span::raw("   ")
    }];
    match choice {
        ApprovalChoice::AllowOnce => left.push(Span::styled(present::ALLOW_ONCE, label_style)),
        ApprovalChoice::AllowForSession => {
            let rule = prompt.session_rule.clone().unwrap_or_default();
            let [before, after] = present::ALLOW_FOR_SESSION;
            left.extend([
                Span::styled(before, label_style),
                Span::styled(rule, label_style.fg(t.accent).bg(t.accent_soft)),
                Span::styled(after, label_style),
            ]);
        }
        ApprovalChoice::Deny => left.push(Span::styled(present::DENY_AND_SAY_WHY, label_style)),
    }
    let right = vec![
        Span::styled(
            letter.to_string(),
            Style::default().fg(t.text).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    let mut line = spread(left, right, width);
    if focused {
        line = line.style(Style::default().bg(t.raised));
    }
    line
}

/// A confirmation's rows: the question with what it deletes, then its keys.
fn confirmation_lines(
    confirmation: &Confirmation,
    keys: Line<'static>,
    width: usize,
) -> Vec<Line<'static>> {
    let mut question = title(&format!("{}?", confirmation.question));
    question.push(Span::styled(
        format!("  {}", confirmation.detail),
        Style::default().fg(theme().muted),
    ));
    vec![fit_line_to_width(Line::from(question), width), keys]
}

/// `left`, then `right` flush with the right edge. Short of room the right
/// goes first, then the left loses its end.
fn spread(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let left_width = line_width(&Line::from(left.clone()));
    let right_width = line_width(&Line::from(right.clone()));
    if right.is_empty() || left_width + 1 + right_width > width {
        return fit_line_to_width(Line::from(left), width);
    }
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(width - left_width - right_width)));
    spans.extend(right);
    Line::from(spans)
}
