//! The welcome block (§9.16), the first thing printed into scrollback:
//!
//! ```text
//! lulu  0.1.0
//! ~/Development/lulu-coding-agent · main · Rust
//!
//! Model     openai · nemotron-3.5-lightning
//! Mode      default  Confirm every file write/edit and shell command …
//! Effort    low
//! Guide     CLAUDE.md → GUIDELINES.md
//!
//! Recent
//!   Turns end early: the model announces a tool call   2h ago · 14 turns
//!   /resume open a recent session
//! ```
//!
//! It is gathered once at start-up ([`Welcome::gather`]) and kept on the
//! App, so a reflow prints the same block again at the new width.

use std::path::{Path, PathBuf};

use agent::capabilities_core::SessionMeta;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::app::App;
use crate::format::{Unset, FACT_SEPARATOR};
use crate::theme::theme;

/// The content column (§7).
const GUTTER: &str = "  ";
/// The label column of the Model / Mode / Effort / Guide rows.
const LABEL_WIDTH: usize = 10;
/// How many recent sessions the block lists.
pub(crate) const RECENT: usize = 3;
/// How many languages the workspace row names.
const LANGUAGES: usize = 3;

/// A saved session as the block lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Recent {
    pub(crate) title: String,
    /// `2h ago · 14 turns`.
    pub(crate) facts: String,
}

/// What the block shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Welcome {
    pub(crate) version: String,
    /// The workspace, `~` for the home folder.
    pub(crate) workspace: String,
    pub(crate) branch: Option<String>,
    /// The workspace's languages, most files first.
    pub(crate) languages: Vec<String>,
    /// `openai · nemotron-3.5-lightning`; `None` without a model.
    pub(crate) model: Option<String>,
    pub(crate) mode: String,
    /// What the mode does, after it in `hint`.
    pub(crate) mode_blurb: String,
    pub(crate) effort: String,
    /// The profile's guide, then the file it points at: `CLAUDE.md →
    /// GUIDELINES.md`. Empty when the workspace has none.
    pub(crate) guide: Vec<String>,
    pub(crate) recent: Vec<Recent>,
}

impl Welcome {
    /// The block for `app` as it starts: the session's model, mode, effort
    /// and profile's guide, the workspace's branch, `languages` (the code
    /// intelligence's, found at start-up) and the saved `sessions`, newest
    /// first.
    pub(crate) fn gather(
        app: &App,
        languages: Vec<String>,
        sessions: &[SessionMeta],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Self {
        let workspace = app.settings.workspace_dirs.first().cloned();
        let home = std::env::home_dir();
        let mode = app.permission_mode();
        let guide =
            capability_workspace_context::guide_files(&app.settings.workspace_dirs, app.profile());
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            workspace: workspace
                .as_deref()
                .map(|dir| crate::format::home(dir, home.as_deref()))
                .unwrap_or_default(),
            branch: workspace.as_deref().and_then(git_branch),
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
            mode: mode.as_str().to_string(),
            mode_blurb: crate::panels::settings::mode_blurb(mode).to_string(),
            effort: app.thinking_level(),
            guide,
            recent: sessions
                .iter()
                .take(RECENT)
                .map(|session| recent(session, now))
                .collect(),
        }
    }

    /// The block as the welcome mockup shows it.
    #[cfg(test)]
    pub(crate) fn sample() -> Self {
        Self {
            version: "0.1.0".to_string(),
            workspace: "~/Development/lulu-coding-agent".to_string(),
            branch: Some("main".to_string()),
            languages: vec!["Rust".to_string()],
            model: Some("openai · nemotron-3.5-lightning".to_string()),
            mode: "default".to_string(),
            mode_blurb: "Confirm every file write/edit and shell command before it runs."
                .to_string(),
            effort: "low".to_string(),
            guide: vec!["CLAUDE.md".to_string(), "GUIDELINES.md".to_string()],
            recent: vec![
                Recent {
                    title: "Turns end early: the model announces a tool call".to_string(),
                    facts: "2h ago · 14 turns".to_string(),
                },
                Recent {
                    title: "Add a --json flag to the status command".to_string(),
                    facts: "yesterday · 6 turns".to_string(),
                },
                Recent {
                    title: "Why acp does not register every capability".to_string(),
                    facts: "3 days ago · 9 turns".to_string(),
                },
            ],
        }
    }

    /// The block's rows at `width` columns, each fitted to it.
    pub(crate) fn lines(&self, width: usize) -> Vec<Line<'static>> {
        let t = theme();
        let hint = Style::default().fg(t.hint);
        let text = Style::default().fg(t.text);
        let mut lines = vec![
            Line::default(),
            Line::from(vec![
                Span::raw(GUTTER),
                Span::styled(
                    "lulu",
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("  {}", self.version), hint),
            ]),
        ];
        let mut place = vec![Span::raw(GUTTER)];
        place.push(Span::styled(
            self.workspace.clone(),
            Style::default().fg(t.muted),
        ));
        let facts: Vec<String> = self
            .branch
            .iter()
            .cloned()
            .chain((!self.languages.is_empty()).then(|| self.languages.join(", ")))
            .collect();
        for fact in facts {
            place.push(Span::styled(format!("{FACT_SEPARATOR}{fact}"), hint));
        }
        lines.push(Line::from(place));
        lines.push(Line::default());

        let not_set = Unset::NotSet.render();
        let setting = |label: &str, value: Option<String>, after: &str| {
            let mut spans = vec![
                Span::raw(GUTTER),
                Span::styled(crate::panels::pad(label, LABEL_WIDTH), hint),
            ];
            match value {
                Some(value) => spans.push(Span::styled(value, text)),
                None => spans.push(Span::styled(not_set.clone(), hint)),
            }
            if !after.is_empty() {
                spans.push(Span::styled(format!("  {after}"), hint));
            }
            Line::from(spans)
        };
        lines.push(setting("Model", self.model.clone(), ""));
        lines.push(setting("Mode", Some(self.mode.clone()), &self.mode_blurb));
        lines.push(setting("Effort", Some(self.effort.clone()), ""));
        let guide = (!self.guide.is_empty()).then(|| self.guide.join(" → "));
        lines.push(setting("Guide", guide, ""));

        if !self.recent.is_empty() {
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::raw(GUTTER),
                Span::styled("Recent", hint.add_modifier(Modifier::BOLD)),
            ]));
            for session in &self.recent {
                lines.push(recent_line(session, width));
            }
            lines.push(Line::from(vec![
                Span::raw(format!("{GUTTER}{GUTTER}")),
                Span::styled("/resume", text.add_modifier(Modifier::BOLD)),
                Span::styled(" open a recent session", hint),
            ]));
        }
        lines.push(Line::default());
        lines
            .into_iter()
            .map(|line| crate::ui_text::fit_line_to_width(line, width))
            .collect()
    }
}

/// A recent session's row: its title, then its facts flush with the
/// content's right edge; short of room the title gives up its end.
fn recent_line(session: &Recent, width: usize) -> Line<'static> {
    let t = theme();
    let lead = GUTTER.len() * 2;
    let facts = crate::ui_text::display_width(&session.facts);
    // The facts end two columns before the edge (§7), a cell after the title.
    let room = width.saturating_sub(lead + facts + GUTTER.len() + 1);
    let title = crate::ui_text::truncate_to_width(&session.title, room);
    let gap = width.saturating_sub(lead + crate::ui_text::display_width(&title) + facts + 2);
    Line::from(vec![
        Span::raw(" ".repeat(lead)),
        Span::styled(title, Style::default().fg(t.text)),
        Span::raw(" ".repeat(gap.max(1))),
        Span::styled(session.facts.clone(), Style::default().fg(t.hint)),
    ])
}

/// A saved session's row: its title (its id without one) and `2h ago · 14
/// turns`.
fn recent(session: &SessionMeta, now: chrono::DateTime<chrono::Utc>) -> Recent {
    let title = session
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(&session.id)
        .to_string();
    let facts = crate::format::since(&session.timestamp, now)
        .into_iter()
        .chain([crate::panels::palette::turns(session.turns)])
        .collect::<Vec<_>>()
        .join(FACT_SEPARATOR);
    Recent { title, facts }
}

/// The branch checked out in the repository holding `dir`: its `.git` (a
/// folder, or a worktree's file naming one) found from `dir` upwards, and
/// the branch its `HEAD` names. `None` outside a repository or on a
/// detached `HEAD`.
pub(crate) fn git_branch(dir: &Path) -> Option<String> {
    let dot_git = dir
        .ancestors()
        .map(|dir| dir.join(".git"))
        .find(|path| path.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let pointer = std::fs::read_to_string(&dot_git).ok()?;
        let target = PathBuf::from(pointer.trim().strip_prefix("gitdir:")?.trim());
        match dot_git.parent() {
            Some(parent) if target.is_relative() => parent.join(target),
            _ => target,
        }
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_string)
}

#[cfg(test)]
mod tests;
