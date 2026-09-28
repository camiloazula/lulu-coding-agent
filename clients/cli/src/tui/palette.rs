//! Slash-command palette rendered directly below the input row.
//!
//! Layout: one entry per row, two columns, `/name` in `accent` on the left
//! padded to align all descriptions, description in `hint` on the
//! right. The currently-selected row carries a `→` prefix and bold name;
//! non-selected rows carry a two-space gutter.
//!
//! Height: `min(matches, PALETTE_MAX)` rows when open, 0 otherwise.
//! The layout in `tui::mod` reserves exactly that height so the input
//! stays one row above the palette and the status row stays below.

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::app::App;
use crate::slash::{cmd_matches, Cmd};
use crate::theme::theme;

/// Maximum number of palette entries shown at once.
pub(crate) const PALETTE_MAX: usize = 8;
const MIN_DESCRIPTION_WIDTH: usize = 16;
const MIN_NAME_WIDTH: usize = 10;

/// Number of rows the palette needs given the current `app.composer.input_buf`.
/// Returns 0 when there's nothing to show (no `/`, no matches). Stays
/// open during streaming too — the user can compose a slash command for
/// the next turn while the current one is still running.
pub(crate) fn palette_height(app: &App) -> u16 {
    let matches = cmd_matches(app);
    matches.len().min(PALETTE_MAX) as u16
}

pub(crate) fn render_palette(app: &App, frame: &mut crate::runtime::terminal::Frame, area: Rect) {
    if area.height == 0 {
        return;
    }
    let matches: Vec<Cmd> = cmd_matches(app);
    if matches.is_empty() {
        return;
    }

    let total = matches.len();
    let page = total.min(PALETTE_MAX);
    let clamp = (app.composer.palette_idx.max(0) as usize).min(total.saturating_sub(1));
    // Scroll the visible window so the selected row stays in view — without
    // this the palette always showed the first PALETTE_MAX rows and the
    // cursor vanished once the selection scrolled past them.
    let offset = crate::panels::scroll_offset(total, page, clamp);
    // The typed verb (mirrors `cmd_matches`' own extraction) — the characters
    // that prefix each command name are highlighted as the live match.
    let match_query = app
        .composer
        .input_buf
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or("")
        .to_lowercase();
    let name_col = palette_name_width(&matches, &match_query, area.width as usize);

    let lines: Vec<Line<'static>> = matches
        .iter()
        .skip(offset)
        .take(page)
        .enumerate()
        .map(|(i, cmd)| {
            let selected = offset + i == clamp;
            let indicator = if selected {
                crate::panels::SELECTION_MARK
            } else {
                crate::panels::SELECTION_GUTTER
            };
            let mut spans = vec![Span::styled(
                indicator.to_string(),
                Style::default().fg(if selected {
                    theme().accent
                } else {
                    theme().hint
                }),
            )];
            let mut label = palette_label(cmd, &match_query, selected, name_col);
            let label_width = crate::ui_text::line_width(&label);
            spans.append(&mut label.spans);
            spans.push(Span::raw(" ".repeat(name_col.saturating_sub(label_width))));
            spans.push(Span::styled(
                cmd.description_with_aliases(),
                Style::default().fg(theme().hint),
            ));
            crate::ui_text::fit_line_to_width(Line::from(spans), area.width as usize)
        })
        .collect();

    frame.render_widget(Paragraph::new(lines), area);
}

fn matching_alias<'a>(cmd: &'a Cmd, query: &str) -> Option<&'a str> {
    (!query.is_empty())
        .then(|| {
            cmd.aliases
                .iter()
                .find(|alias| alias.starts_with(query))
                .map(String::as_str)
        })
        .flatten()
}

fn label_text(cmd: &Cmd, query: &str) -> String {
    let alias = if cmd.name.starts_with(query) {
        None
    } else {
        matching_alias(cmd, query)
    };
    let Some(alias) = alias else {
        return cmd.syntax();
    };
    let alias = format!(" · /{alias}");
    let usage = if cmd.usage.is_empty() {
        String::new()
    } else {
        format!(" [{}]", cmd.usage)
    };
    format!("/{}{alias}{usage}", cmd.name)
}

fn palette_name_width(matches: &[Cmd], query: &str, area_width: usize) -> usize {
    let desired = matches
        .iter()
        .map(|cmd| crate::ui_text::display_width(&label_text(cmd, query)))
        .max()
        .unwrap_or(MIN_NAME_WIDTH)
        + 3;
    let available = area_width.saturating_sub(2); // selection indicator
    let description_reserve = if available >= MIN_NAME_WIDTH + MIN_DESCRIPTION_WIDTH {
        MIN_DESCRIPTION_WIDTH
    } else {
        0
    };
    desired.min(available.saturating_sub(description_reserve))
}

fn palette_label(cmd: &Cmd, query: &str, selected: bool, width: usize) -> Line<'static> {
    let name_style = if selected {
        Style::default()
            .fg(theme().accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme().accent)
    };
    let mut highlight = Style::default()
        .fg(theme().text)
        .add_modifier(Modifier::UNDERLINED);
    if selected {
        highlight = highlight.add_modifier(Modifier::BOLD);
    }

    let mut spans = vec![Span::styled("/", name_style)];
    if cmd.name.starts_with(query) && !query.is_empty() {
        let hit = query.chars().count().min(cmd.name.chars().count());
        spans.push(Span::styled(
            cmd.name.chars().take(hit).collect::<String>(),
            highlight,
        ));
        spans.push(Span::styled(
            cmd.name.chars().skip(hit).collect::<String>(),
            name_style,
        ));
    } else {
        spans.push(Span::styled(cmd.name.clone(), name_style));
        if let Some(alias) = matching_alias(cmd, query) {
            let hit = query.chars().count().min(alias.chars().count());
            spans.push(Span::styled(" · /", Style::default().fg(theme().hint)));
            spans.push(Span::styled(
                alias.chars().take(hit).collect::<String>(),
                highlight,
            ));
            spans.push(Span::styled(
                alias.chars().skip(hit).collect::<String>(),
                name_style,
            ));
        }
    }
    if !cmd.usage.is_empty() {
        spans.push(Span::styled(format!(" [{}]", cmd.usage), name_style));
    }
    crate::ui_text::fit_line_to_width(Line::from(spans), width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str, aliases: &[&str]) -> Cmd {
        Cmd {
            name: name.to_string(),
            desc: "A useful command description".to_string(),
            usage: String::new(),
            aliases: aliases.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn alias_match_is_visible_and_highlighted() {
        let cmd = command("ddg", &["duckduckgo"]);
        let line = palette_label(&cmd, "duck", false, 30);
        let text = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert_eq!(text, "/ddg · /duckduckgo");
        let matched = line
            .spans
            .iter()
            .find(|span| span.content == "duck")
            .expect("matching alias prefix has its own span");
        assert!(matched.style.add_modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn long_names_are_capped_to_preserve_description_space() {
        let commands = vec![command(
            "a-project-command-with-an-extremely-long-name",
            &[],
        )];
        let column = palette_name_width(&commands, "a", 50);
        assert_eq!(column, 32);
        assert!(column + 2 + MIN_DESCRIPTION_WIDTH <= 50);
        assert!(
            crate::ui_text::line_width(&palette_label(&commands[0], "a", true, column)) <= column
        );
    }
}
