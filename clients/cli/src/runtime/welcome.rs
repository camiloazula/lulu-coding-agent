//! The welcome block (§9.16), the first thing printed into scrollback: the
//! block logo with the details beside it. At 100 columns and up (`#` is a
//! filled cell):
//!
//! ```text
//! ##........  ##......##  ##........  ##......##    lulu  0.1.0  ·  coding agent for local LLMs
//! ##........  ##......##  ##........  ##......##    ~/Development/lulu-coding-agent  ·  main  ·  Rust
//! ##........  ##......##  ##........  ##......##
//! ..........  ..........  ..........  ..........    Model   openai · nemotron-3.5-lightning
//! ##........  ##......##  ##........  ##......##    Mode    ● default  Asks before anything that changes the …
//! ##........  ##......##  ##........  ##......##    Reason  effort: low
//! ##########  ##########  ##########  ##########    Guide   CLAUDE.md → GUIDELINES.md
//! ```
//!
//! From 60 to 99 columns the letters are 6 × 5 and the Guide row goes;
//! under 60 the prompt mark stands in for them, with the Model and Mode
//! rows under it. There is no border: the block is printed into
//! scrollback, where a box would break as soon as the terminal narrows and
//! its rows re-wrap.
//!
//! A filled cell is a space on an `accent` background, not a block glyph:
//! a space is a space in every terminal, where a `█`'s width and line
//! height are not. Under `NO_COLOR`, where no background shows, it is a `█`
//! in `text`.
//!
//! It is gathered once at start-up ([`Welcome::gather`]) and kept on the
//! App, so a reflow prints the same block again, for the new width.

use capability_permission::Mode;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::app::App;
use crate::format::{Unset, FACT_SEPARATOR, HINT_SEPARATOR};
use crate::glyph::Glyph;
use crate::theme::theme;
use crate::tui::WidthTier;

/// The content column, and the columns left free at the right edge (§7).
const GUTTER: usize = crate::format::GUTTER.len();
/// Between the logo and the details.
const GAP: usize = 4;
/// The label column of the Model / Mode / Effort / Guide rows.
const LABEL_WIDTH: usize = 8;
/// How many languages the workspace row names.
const LANGUAGES: usize = 3;

/// The word LULU in block letters: each letter's rows, `#` filled, and the
/// blank columns between letters.
pub(crate) struct Logo {
    l: &'static [&'static str],
    u: &'static [&'static str],
    between: usize,
}

/// The letters at 100 columns and up: 10 × 7 each, the 4th row blank so
/// each reads as two stacked bars and a foot.
pub(crate) const LARGE: Logo = Logo {
    l: &[
        "##........",
        "##........",
        "##........",
        "..........",
        "##........",
        "##........",
        "##########",
    ],
    u: &[
        "##......##",
        "##......##",
        "##......##",
        "..........",
        "##......##",
        "##......##",
        "##########",
    ],
    between: 2,
};

/// The same letters from 60 to 99 columns: 6 × 5 each.
pub(crate) const SMALL: Logo = Logo {
    l: &["##....", "##....", "......", "##....", "######"],
    u: &["##..##", "##..##", "......", "##..##", "######"],
    between: 1,
};

impl Logo {
    /// How many columns the word takes.
    pub(crate) fn width(&self) -> usize {
        let letter = self.l.first().map_or(0, |row| row.len());
        4 * letter + 3 * self.between
    }

    /// The word's rows, `#` and `.` for filled and empty cells.
    pub(crate) fn grid(&self) -> Vec<String> {
        let between = ".".repeat(self.between);
        self.l
            .iter()
            .zip(self.u)
            .map(|(l, u)| [*l, *u, *l, *u].join(&between))
            .collect()
    }

    /// The word's rows as cells: runs of filled and empty cells.
    fn rows(&self) -> Vec<Vec<Span<'static>>> {
        self.grid().iter().map(|row| cells(row)).collect()
    }
}

/// `row`'s runs of filled (`#`) and empty cells.
fn cells(row: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut rest = row;
    while let Some(first) = rest.chars().next() {
        let run = rest.find(|ch| ch != first).unwrap_or(rest.len());
        spans.push(if first == '#' {
            filled(run)
        } else {
            Span::raw(" ".repeat(run))
        });
        rest = &rest[run..];
    }
    spans
}

/// `count` filled cells: spaces on `accent`, or `█` in `text` when the
/// theme paints nothing (`NO_COLOR`).
fn filled(count: usize) -> Span<'static> {
    let t = theme();
    if t.paints() {
        Span::styled(" ".repeat(count), Style::default().bg(t.accent))
    } else {
        Span::styled("█".repeat(count), Style::default().fg(t.text))
    }
}

/// How many columns the prompt mark takes.
pub(crate) const MARK_WIDTH: usize = 10;

/// The prompt mark under 60 columns: a rounded box in `line` holding the
/// prompt, bold in `text`, and a two-cell cursor, filled.
fn mark() -> Vec<Vec<Span<'static>>> {
    let t = theme();
    let line = Style::default().fg(t.line);
    let side = || Span::styled("│", line);
    // Inside the borders: the prompt two cells in, the two-cell cursor five
    // cells in on the row below.
    let inner = MARK_WIDTH - 2;
    let (prompt_at, cursor_at, cursor) = (2, 5, 2);
    let rule = "─".repeat(inner);
    vec![
        vec![Span::styled(format!("╭{rule}╮"), line)],
        vec![
            side(),
            Span::raw(" ".repeat(prompt_at)),
            Span::styled(
                Glyph::Prompt.as_str(),
                Style::default().fg(t.text).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" ".repeat(inner - prompt_at - 1)),
            side(),
        ],
        vec![
            side(),
            Span::raw(" ".repeat(cursor_at)),
            filled(cursor),
            Span::raw(" ".repeat(inner - cursor_at - cursor)),
            side(),
        ],
        vec![Span::styled(format!("╰{rule}╯"), line)],
    ]
}

/// What the block shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Welcome {
    pub(crate) version: String,
    /// The name of the project the workspace is the primary of (or a
    /// worktree of), when the user defined one; `None` for a folder of its
    /// own, whose row is the path alone.
    pub(crate) project: Option<String>,
    /// The workspace, `~` for the home folder.
    pub(crate) workspace: String,
    pub(crate) branch: Option<String>,
    /// The workspace's languages, most files first.
    pub(crate) languages: Vec<String>,
    /// `openai · nemotron-3.5-lightning`; `None` without a model.
    pub(crate) model: Option<String>,
    /// The permission mode: its glyph and word in its own token, then what
    /// it does in `hint`.
    pub(crate) mode: Mode,
    pub(crate) reasoning: String,
    /// The profile's guide file, named in the prompt and shown here
    /// (`CLAUDE.md`). Empty when the workspace has none.
    pub(crate) guide: Vec<String>,
}

impl Welcome {
    /// The block for `app` as it starts: the session's model, mode, effort
    /// and profile's guide, the workspace's branch, and `languages` (the
    /// code intelligence's, found at start-up).
    pub(crate) fn gather(app: &App, languages: Vec<String>) -> Self {
        let workspace = app.settings.workspace_dirs.first().cloned();
        let home = std::env::home_dir();
        let guide =
            capability_workspace_context::guide_files(&app.settings.workspace_dirs, app.profile());
        // The name is from the user's config file: cleaned like any text
        // printed into scrollback.
        let project = workspace
            .as_deref()
            .map(|dir| agent::project::Project::find(&app.settings.global_config, dir))
            .filter(|project| project.defined)
            .map(|project| crate::sanitize::sanitize_text(&project.name).into_owned());
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            project,
            workspace: workspace
                .as_deref()
                .map(|dir| crate::format::home(dir, home.as_deref()))
                .unwrap_or_default(),
            branch: workspace
                .as_deref()
                .and_then(capability_workspace_context::branch_of),
            languages: languages
                .iter()
                .take(LANGUAGES)
                .map(|language| crate::format::label(language))
                .collect(),
            model: app
                .settings
                .model
                .as_ref()
                .map(|model| format!("{}{FACT_SEPARATOR}{}", model.provider.as_str(), model.id)),
            mode: app.permission_mode(),
            reasoning: app.reasoning_words(),
            guide,
        }
    }

    /// The block as the welcome mockup shows it.
    #[cfg(test)]
    pub(crate) fn sample() -> Self {
        Self {
            version: "0.1.0".to_string(),
            project: None,
            workspace: "~/Development/lulu-coding-agent".to_string(),
            branch: Some("main".to_string()),
            languages: vec!["Rust".to_string()],
            model: Some("openai · nemotron-3.5-lightning".to_string()),
            mode: Mode::Default,
            reasoning: "effort: low".to_string(),
            guide: vec!["CLAUDE.md".to_string()],
        }
    }

    /// The block's rows at `width` columns, a blank row before and after,
    /// each ending two columns before the edge (`…` where a row is cut).
    pub(crate) fn lines(&self, width: usize) -> Vec<Line<'static>> {
        let edge = width.saturating_sub(GUTTER);
        let rows = match WidthTier::of(width) {
            WidthTier::Full => {
                let room = room(edge, LARGE.width());
                let details = vec![
                    self.identity(true),
                    self.place(room, true),
                    Vec::new(),
                    self.model(),
                    self.mode(),
                    self.reasoning(),
                    self.guide(),
                ];
                beside(LARGE.rows(), details)
            }
            WidthTier::Compact => {
                let room = room(edge, SMALL.width());
                let details = vec![
                    self.identity(true),
                    self.place(room, true),
                    self.model(),
                    self.mode(),
                    self.reasoning(),
                ];
                beside(SMALL.rows(), details)
            }
            WidthTier::Minimal => {
                let room = room(edge, MARK_WIDTH);
                let details = vec![
                    Vec::new(),
                    self.identity(false),
                    self.place(room, false),
                    Vec::new(),
                ];
                let mut rows = beside(mark(), details);
                rows.push(Vec::new());
                for row in [self.model(), self.mode()] {
                    rows.push(std::iter::once(gutter()).chain(row).collect());
                }
                rows
            }
        };
        std::iter::once(Line::default())
            .chain(
                rows.into_iter()
                    .map(|row| crate::ui_text::fit_line_to_width(Line::from(row), edge)),
            )
            .chain(std::iter::once(Line::default()))
            .collect()
    }

    /// `lulu` in accent bold and the version, then (`tagline`) what it is.
    fn identity(&self, tagline: bool) -> Vec<Span<'static>> {
        let t = theme();
        let hint = Style::default().fg(t.hint);
        let mut spans = vec![
            Span::styled(
                "lulu",
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {}", self.version), hint),
        ];
        if tagline {
            spans.push(Span::styled(
                format!("{HINT_SEPARATOR}{}", agent::present::TAGLINE),
                hint,
            ));
        }
        spans
    }

    /// The workspace, then (`facts`) its branch and languages, in `room`
    /// columns: the path gives up its leading folders first.
    fn place(&self, room: usize, facts: bool) -> Vec<Span<'static>> {
        let t = theme();
        let facts: Vec<String> = if facts {
            self.branch
                .iter()
                .cloned()
                .chain((!self.languages.is_empty()).then(|| self.languages.join(", ")))
                .map(|fact| format!("{HINT_SEPARATOR}{fact}"))
                .collect()
        } else {
            Vec::new()
        };
        // A defined project's name leads, in `text`: `lulu · ~/Development/…`.
        // It takes at most half the row (cut with `…`), so a long name still
        // leaves the path its room.
        let project: Vec<Span<'static>> = self
            .project
            .iter()
            .flat_map(|name| {
                [
                    Span::styled(
                        crate::ui_text::truncate_to_width(name, room / 2),
                        Style::default().fg(t.text),
                    ),
                    Span::styled(FACT_SEPARATOR, Style::default().fg(t.hint)),
                ]
            })
            .collect();
        let taken: usize = facts
            .iter()
            .map(String::as_str)
            .chain(project.iter().map(|span| span.content.as_ref()))
            .map(crate::ui_text::display_width)
            .sum();
        let path = workspace_in(&self.workspace, room.saturating_sub(taken));
        project
            .into_iter()
            .chain(std::iter::once(Span::styled(
                path,
                Style::default().fg(t.muted),
            )))
            .chain(
                facts
                    .into_iter()
                    .map(|fact| Span::styled(fact, Style::default().fg(t.hint))),
            )
            .collect()
    }

    fn model(&self) -> Vec<Span<'static>> {
        setting("Model", self.model.clone())
    }

    /// `Mode    ● default  Asks before anything …`: the mode as the status line
    /// shows it (§9.3), then what it does.
    fn mode(&self) -> Vec<Span<'static>> {
        let hint = Style::default().fg(theme().hint);
        let mut spans = vec![Span::styled(crate::panels::pad("Mode", LABEL_WIDTH), hint)];
        spans.extend(Glyph::mode_spans(self.mode));
        let blurb = self.mode.blurb();
        spans.push(Span::styled(format!("  {blurb}"), hint));
        spans
    }

    fn reasoning(&self) -> Vec<Span<'static>> {
        setting(
            "Reason",
            Some(self.reasoning.clone()).filter(|words| !words.is_empty()),
        )
    }

    fn guide(&self) -> Vec<Span<'static>> {
        let guide = (!self.guide.is_empty()).then(|| self.guide.join(" → "));
        setting("Guide", guide)
    }
}

/// The columns the details get on a row ending at `edge`, after the gutter,
/// a logo `left` columns wide and the gap.
const fn room(edge: usize, left: usize) -> usize {
    edge.saturating_sub(GUTTER + left + GAP)
}

fn gutter() -> Span<'static> {
    Span::raw(" ".repeat(GUTTER))
}

/// Each of `left`'s rows in the gutter, then, after the gap, the details
/// row beside it (none on a blank one).
fn beside(
    left: Vec<Vec<Span<'static>>>,
    details: Vec<Vec<Span<'static>>>,
) -> Vec<Vec<Span<'static>>> {
    left.into_iter()
        .zip(details)
        .map(|(left, details)| {
            let mut row = vec![gutter()];
            row.extend(left);
            if !details.is_empty() {
                row.push(Span::raw(" ".repeat(GAP)));
                row.extend(details);
            }
            row
        })
        .collect()
}

/// A settings row: its label in `hint`, its value in `text` (`not set` in
/// `hint` when unknown).
fn setting(label: &str, value: Option<String>) -> Vec<Span<'static>> {
    let t = theme();
    let hint = Style::default().fg(t.hint);
    let mut spans = vec![Span::styled(crate::panels::pad(label, LABEL_WIDTH), hint)];
    match value {
        Some(value) => spans.push(Span::styled(value, Style::default().fg(t.text))),
        None => spans.push(Span::styled(Unset::NotSet.render(), hint)),
    }
    spans
}

/// The workspace in `budget` columns, shortened from the left behind `…/`,
/// but never past its own folder's name: short of that, the row's end gives
/// way instead.
fn workspace_in(workspace: &str, budget: usize) -> String {
    let whole = crate::ui_text::display_width(workspace);
    let least = workspace.rsplit('/').next().map_or(whole, |name| {
        crate::ui_text::display_width("…/") + crate::ui_text::display_width(name)
    });
    crate::format::path(workspace, None, budget.max(least.min(whole)))
}

#[cfg(test)]
mod tests;
