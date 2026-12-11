//! The welcome block (§9.16), the first thing printed into scrollback: the
//! pixel neuron, a small creature with two eyes, six limbs and an axon that
//! runs right along its bottom row and fades, with three rows of details
//! beside it, top-aligned with it: who this is, the folder, and its facts
//! (the `█` are `NO_COLOR`'s; with colour they are spaces on `accent`):
//!
//! ```text
//!     ▀▄▄▄▀            lulu  0.1.0  ·  coding agent for local LLMs
//!   ▄▄█ █ █▄▄          ~/Development/lulu-coding-agent
//!     ▀███▀            main  ·  Rust  ·  CLAUDE.md
//!     ▀   ▀ ▀▀ ▀▀ ▀
//! ```
//!
//! What the status row under the input already shows (the mode, the
//! provider and model, the reasoning) is not repeated here. The facts row is
//! the branch, the languages and the guide file, each left out with its
//! separator when there is none, and the whole row when there are none.
//!
//! One pixel of the drawing is one column by half a row; a cell holds two
//! pixels, one over the other (see [`Logo::rows`]). The neuron is 15 columns
//! by 4 rows at every width, so the details start at the same column (21) at
//! every width. The rows fit the room the details have: the tagline is on
//! the first only when the whole row fits (it is never cut), the folder is
//! shortened from the left, the facts are cut at the end. When the details
//! would have fewer than [`MIN_DETAILS`] columns beside the neuron, it is
//! left out and they start at the gutter. There is no border: the
//! block is printed into scrollback, where a box would break as soon as the
//! terminal narrows and its rows re-wrap.
//!
//! A cell whose two pixels are of one kind is a space on the kind's token as
//! a background, which fills the whole cell in every terminal; a half cell
//! is the half block `▀` or `▄` in its pixel's token as a foreground. The
//! tokens are `accent` for the body, `axon_mid` and `axon_far` for the
//! axon's middle and far beads. Under `NO_COLOR`, where no background shows,
//! a solid cell is `█` and every glyph is in `text`, so the axon's fade is
//! not shown.
//!
//! macOS Terminal.app draws block characters from the font, shorter than its
//! rows, so a `▀` there leaves a gap above it. Its neuron ([`NEURON_TERMINAL_APP`])
//! has the sixth pixel row `..#####........` like the fifth, so the body's
//! lower corners are whole cells and no `▀` hangs under the arms; the only
//! `▀` under a filled pixel are the two feet, where a hairline separates each
//! from the body. It is Terminal.app when `TERM_PROGRAM` is `Apple_Terminal`;
//! inside tmux or over ssh that is not Terminal.app's, and the ordinary
//! neuron is drawn.
//!
//! It is gathered once at start-up ([`Welcome::gather`]) and kept on the
//! App, so a reflow prints the same block again, for the new width.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::app::App;
use crate::format::{FACT_SEPARATOR, HINT_SEPARATOR};
use crate::theme::theme;

/// The content column, and the columns left free at the right edge (§7).
const GUTTER: usize = crate::format::GUTTER.len();
/// Between the logo and the details.
const GAP: usize = 4;
/// How many languages the facts row names.
const LANGUAGES: usize = 3;

/// The columns the details need beside the neuron: with fewer, the neuron
/// is left out and the details start at the gutter.
const MIN_DETAILS: usize = 16;

/// The neuron: a grid of pixels, one string per row. `#` is the body (the
/// soma, its eyes the two holes, its limbs and the axon's first bead), `a`
/// the axon's middle bead (two pixels wide), `b` its far bead and `.` an
/// empty pixel. Every row is as long as the first.
pub(crate) struct Logo {
    rows: &'static [&'static str],
}

/// The neuron: 15 × 7 pixels, drawn in half blocks in 15 columns by 4 rows.
pub(crate) const NEURON: Logo = Logo {
    rows: &[
        "..#...#........",
        "...###.........",
        "..#.#.#........",
        "###.#.###......",
        "..#####........",
        "...###.........",
        "..#...#.##.aa.b",
    ],
};

/// The neuron for macOS Terminal.app: the same, but its sixth pixel row is
/// `..#####........` like the fifth, so the body's lower corners are whole
/// cells, not `▀` hanging under the arms (Terminal.app leaves a gap above a
/// `▀`). The two feet are still `▀` under a filled pixel: the hairline falls
/// between the body and a limb.
pub(crate) const NEURON_TERMINAL_APP: Logo = Logo {
    rows: &[
        "..#...#........",
        "...###.........",
        "..#.#.#........",
        "###.#.###......",
        "..#####........",
        "..#####........",
        "..#...#.##.aa.b",
    ],
};

/// The neuron for a terminal that is Terminal.app (`terminal_app`) or not.
pub(crate) const fn neuron(terminal_app: bool) -> &'static Logo {
    if terminal_app {
        &NEURON_TERMINAL_APP
    } else {
        &NEURON
    }
}

/// The neuron's four rows as text in a painting theme, without the
/// gutter: a solid cell is a space on a background (tests).
#[cfg(test)]
pub(crate) const NEURON_TEXT: [&str; 4] = ["  ▀▄▄▄▀", "▄▄     ▄▄", "  ▀   ▀", "  ▀   ▀ ▀▀ ▀▀ ▀"];

/// The same under `NO_COLOR`: a solid cell is `█` (tests).
#[cfg(test)]
pub(crate) const NEURON_TEXT_NO_COLOR: [&str; 4] =
    ["  ▀▄▄▄▀", "▄▄█ █ █▄▄", "  ▀███▀", "  ▀   ▀ ▀▀ ▀▀ ▀"];

/// The Terminal.app neuron's four rows under `NO_COLOR` (tests). In a painting
/// theme its second row is `"▄▄     ▄▄"` and its third is five background
/// cells, blank as text.
#[cfg(test)]
pub(crate) const NEURON_TERMINAL_APP_TEXT_NO_COLOR: [&str; 4] =
    ["  ▀▄▄▄▀", "▄▄█ █ █▄▄", "  █████", "  ▀   ▀ ▀▀ ▀▀ ▀"];

/// Row `at` of a block with the neuron as drawn in text (`rows` is one of
/// the constants above): the gutter, the neuron's row `at` (blank below its
/// fourth) padded to its 15 columns, four blank columns, then `details`
/// (none: the row ends with the neuron; tests).
#[cfg(test)]
pub(crate) fn beside_neuron_in(rows: &[&str; 4], at: usize, details: &str) -> String {
    let neuron = rows.get(at).copied().unwrap_or("");
    let row = format!("{}{neuron:<15}", " ".repeat(GUTTER));
    if details.is_empty() {
        row.trim_end().to_string()
    } else {
        format!("{row}{}{details}", " ".repeat(GAP))
    }
}

/// [`beside_neuron_in`] for the ordinary neuron in a painting theme.
#[cfg(test)]
pub(crate) fn beside_neuron(at: usize, details: &str) -> String {
    beside_neuron_in(&NEURON_TEXT, at, details)
}

impl Logo {
    /// How many columns the neuron takes: one per pixel.
    pub(crate) fn width(&self) -> usize {
        self.rows.first().map_or(0, |row| row.len())
    }

    /// The neuron's pixel rows.
    pub(crate) const fn grid(&self) -> &'static [&'static str] {
        self.rows
    }

    /// The neuron's rows as half-block cells, each cell two pixel rows of one column:
    /// a space on the kind's token as a background where both are filled
    /// with the same kind (a background fills the whole cell in every
    /// terminal, where a block glyph may be shorter than the row), `▀` where
    /// only the top is, `▄` only the bottom, a plain space where neither. A
    /// last odd pixel row pairs with an empty one. A half block is drawn in
    /// its pixel's token as the foreground; a cell of two kinds is `▀` in
    /// the top's token on the bottom's. Under `NO_COLOR`, where no
    /// background shows, a solid cell is `█` and a cell of two kinds `█`,
    /// all in `text`. Runs of the same style are one span.
    pub(crate) fn rows(&self) -> Vec<Vec<Span<'static>>> {
        self.grid()
            .chunks(2)
            .map(|pair| {
                let (top, bottom) = (pair[0].as_bytes(), pair.get(1).map(|row| row.as_bytes()));
                let mut spans: Vec<Span<'static>> = Vec::new();
                for (x, top) in top.iter().enumerate() {
                    let bottom = bottom.and_then(|row| row.get(x)).copied().unwrap_or(b'.');
                    let (glyph, style) = half_block(char::from(*top), char::from(bottom));
                    match spans.last_mut() {
                        Some(last) if last.style == style => last.content.to_mut().push_str(glyph),
                        _ => spans.push(Span::styled(glyph, style)),
                    }
                }
                spans
            })
            .collect()
    }
}

/// The glyph and style of the cell whose top half is the pixel `top` and
/// bottom half `bottom` (`#`, `a`, `b`, or anything else for empty).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn half_block(top: char, bottom: char) -> (&'static str, Style) {
    let t = theme();
    let colour = |pixel| match pixel {
        '#' => Some(t.accent),
        'a' => Some(t.axon_mid),
        'b' => Some(t.axon_far),
        _ => None,
    };
    // Under `NO_COLOR` every token is the terminal's own colour: `text`.
    let ink = |colour| if t.paints() { colour } else { t.text };
    match (colour(top), colour(bottom)) {
        (None, None) => (" ", Style::default()),
        (Some(colour), None) => ("▀", Style::default().fg(ink(colour))),
        (None, Some(colour)) => ("▄", Style::default().fg(ink(colour))),
        // No background shows: a whole block, of one kind or two.
        (Some(_), Some(_)) if !t.paints() => ("█", Style::default().fg(t.text)),
        // A solid cell is its background, which fills the whole cell.
        (Some(colour), Some(_)) if top == bottom => (" ", Style::default().bg(colour)),
        // Two kinds: the top's token over the bottom's.
        (Some(upper), Some(lower)) => ("▀", Style::default().fg(upper).bg(lower)),
    }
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
    /// The root guides the prompt names, shown here: the primary's file
    /// (`CLAUDE.md`), and with `guides: all` each source folder's by its path.
    /// Empty when the workspace has none.
    pub(crate) guide: Vec<String>,
    /// Whether the terminal is macOS Terminal.app, which gets its own neuron.
    pub(crate) terminal_app: bool,
}

impl Welcome {
    /// The block for `app` as it starts: the workspace, its branch, the
    /// profile's guide, and `languages` (the code intelligence's, found at
    /// start-up).
    pub(crate) fn gather(app: &App, languages: Vec<String>) -> Self {
        let workspace = app.settings.workspace_dirs.first().cloned();
        let home = std::env::home_dir();
        // Whose guides count is the project's setting; the fallback to the
        // other convention's file is the config's (the merged one: a project
        // file may turn it off).
        let scope = workspace
            .as_deref()
            .map(|dir| agent::project::Project::find(&app.settings.global_config, dir).guides)
            .unwrap_or_default();
        let guide = capability_workspace_context::guide_files(
            &app.settings.workspace_dirs,
            app.profile(),
            scope,
            capability_workspace_context::guide_fallback(&app.settings.config),
        );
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
                .map(|dir| one_line(&crate::format::home(dir, home.as_deref())))
                .unwrap_or_default(),
            branch: workspace
                .as_deref()
                .and_then(capability_workspace_context::branch_of)
                .map(|branch| one_line(&branch)),
            languages: languages
                .iter()
                .take(LANGUAGES)
                .map(|language| crate::format::label(language))
                .collect(),
            guide,
            terminal_app: crate::runtime::terminal::running_in_terminal_app(),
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
            guide: vec!["CLAUDE.md".to_string()],
            terminal_app: false,
        }
    }

    /// The block's rows at `width` columns, a blank row before and after,
    /// each ending two columns before the edge (`…` where a row is cut).
    pub(crate) fn lines(&self, width: usize) -> Vec<Line<'static>> {
        let edge = width.saturating_sub(GUTTER);
        let neuron = neuron(self.terminal_app);
        let beside_room = room(edge, neuron.width());
        let with_logo = beside_room >= MIN_DETAILS;
        let room = if with_logo {
            beside_room
        } else {
            edge.saturating_sub(GUTTER)
        };
        let mut details = vec![self.identity(room), self.folder(room)];
        let facts = self.facts();
        if !facts.is_empty() {
            details.push(facts);
        }
        let rows = if with_logo {
            beside(neuron.rows(), neuron.width(), details)
        } else {
            details
                .into_iter()
                .map(|row| std::iter::once(gutter()).chain(row).collect())
                .collect()
        };
        std::iter::once(Line::default())
            .chain(
                rows.into_iter()
                    .map(|row| crate::ui_text::fit_line_to_width(Line::from(row), edge)),
            )
            .chain(std::iter::once(Line::default()))
            .collect()
    }

    /// `lulu` in accent bold and the version, then what it is: the tagline
    /// only when the whole row fits in `room` columns, never cut.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn identity(&self, room: usize) -> Vec<Span<'static>> {
        let t = theme();
        let hint = Style::default().fg(t.hint);
        let mut spans = vec![
            Span::styled(
                "lulu",
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {}", self.version), hint),
        ];
        let tagline = format!("{HINT_SEPARATOR}{}", agent::present::TAGLINE);
        let whole: usize = spans
            .iter()
            .map(|span| crate::ui_text::display_width(&span.content))
            .sum::<usize>()
            + crate::ui_text::display_width(&tagline);
        if whole <= room {
            spans.push(Span::styled(tagline, hint));
        }
        spans
    }

    /// The workspace in `room` columns: the path gives up its leading
    /// folders first. A defined project's name leads it.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn folder(&self, room: usize) -> Vec<Span<'static>> {
        let t = theme();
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
        let taken: usize = project
            .iter()
            .map(|span| crate::ui_text::display_width(&span.content))
            .sum();
        let path = workspace_in(&self.workspace, room.saturating_sub(taken));
        project
            .into_iter()
            .chain(std::iter::once(Span::styled(
                path,
                Style::default().fg(t.muted),
            )))
            .collect()
    }

    /// The root guides as the facts row says them: the file's name when the
    /// primary has the only one, else how many there are (`2 guides`, the
    /// source folders' counted).
    fn guide_words(&self) -> String {
        match self.guide.as_slice() {
            [one] if std::path::Path::new(one).components().count() == 1 => one.clone(),
            [one] => {
                let _ = one;
                "1 guide".to_string()
            }
            many => format!("{} guides", many.len()),
        }
    }

    /// The branch (`text`), the languages and the guide file or files (`hint`),
    /// joined by `  ·  `; a part there is none of is left out with its
    /// separator, and with none the row is empty.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn facts(&self) -> Vec<Span<'static>> {
        let t = theme();
        let (text, hint) = (Style::default().fg(t.text), Style::default().fg(t.hint));
        let parts = [
            self.branch.clone().map(|branch| (branch, text)),
            (!self.languages.is_empty()).then(|| (self.languages.join(", "), hint)),
            (!self.guide.is_empty()).then(|| (self.guide_words(), hint)),
        ];
        let mut spans = Vec::new();
        for (part, style) in parts.into_iter().flatten() {
            if !spans.is_empty() {
                spans.push(Span::styled(HINT_SEPARATOR, hint));
            }
            spans.push(Span::styled(part, style));
        }
        spans
    }
}

/// A path or a branch, read from disk, as one line: every character a reader
/// would obey rather than read, and a line break, is shown as U+FFFD
/// (`mark_hostile`), never dropped: a dropped one could spell another real
/// folder.
fn one_line(text: &str) -> String {
    agent::capabilities_core::mark_hostile(text).replace('\n', "\u{FFFD}")
}

/// The columns the details get on a row ending at `edge`, after the gutter,
/// a logo `left` columns wide and the gap.
const fn room(edge: usize, left: usize) -> usize {
    edge.saturating_sub(GUTTER + left + GAP)
}

fn gutter() -> Span<'static> {
    Span::raw(" ".repeat(GUTTER))
}

/// Each of `left`'s rows, `left_width` columns wide, in the gutter, then,
/// after the gap, the details row beside it (none on a blank one). Details
/// rows below `left`'s last keep the same column; `left`'s area is blank
/// beside them.
fn beside(
    left: Vec<Vec<Span<'static>>>,
    left_width: usize,
    details: Vec<Vec<Span<'static>>>,
) -> Vec<Vec<Span<'static>>> {
    let mut left = left.into_iter();
    let mut details = details.into_iter();
    let mut rows = Vec::new();
    loop {
        let (logo, detail) = (left.next(), details.next());
        if logo.is_none() && detail.is_none() {
            return rows;
        }
        let mut row = vec![gutter()];
        match logo {
            Some(logo) => row.extend(logo),
            None => row.push(Span::raw(" ".repeat(left_width))),
        }
        if let Some(detail) = detail.filter(|detail| !detail.is_empty()) {
            row.push(Span::raw(" ".repeat(GAP)));
            row.extend(detail);
        }
        rows.push(row);
    }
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
