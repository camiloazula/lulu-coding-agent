//! LULU banner.
//!
//! Two rendering choices worth preserving:
//!
//!   1. Glyph grids are 10 cols × 7 rows, `#` filled / `.` empty, with a
//!      deliberate blank row in the middle so each letter reads as two
//!      stacked bars + a foot.
//!
//!   2. Filled cells render as **background-colored spaces**, not as
//!      block (`█`) glyphs. Block glyphs render inconsistently across
//!      terminals — different cell widths, line-height padding, font
//!      rasterizer quirks. A space is a space everywhere; only the
//!      bg color changes, which makes the logo look identical across
//!      iTerm, Ghostty, Terminal.app, Alacritty, etc.
//!
//! The banner is produced as `Vec<Line>` and pushed into scrollback above
//! the inline viewport via `runtime::terminal::insert_before` after the
//! terminal is set up. Going through ratatui-managed scrollback (rather
//! than writing to stdout pre-setup) means resize-upward correctly pushes
//! banner rows into native scrollback instead of overwriting them.

use std::path::Path;

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

use config::Config;

use crate::theme::{ADD_COLOR, DIM_COLOR, PRIMARY, THIRD};

pub(crate) fn banner_lines(cfg: &Config, model_name: &str) -> Vec<Line<'static>> {
    const L_GLYPH: [&str; 7] = [
        "##........",
        "##........",
        "##........",
        "..........",
        "##........",
        "##........",
        "##########",
    ];
    const U_GLYPH: [&str; 7] = [
        "##......##",
        "##......##",
        "##......##",
        "..........",
        "##......##",
        "##......##",
        "##########",
    ];
    let letters: [&[&str; 7]; 4] = [&L_GLYPH, &U_GLYPH, &L_GLYPH, &U_GLYPH];

    let mut out: Vec<Line<'static>> = Vec::with_capacity(11);
    // Leading blank line so the logo doesn't butt up against whatever
    // the shell printed just before launch (e.g. cargo's "Running …").
    out.push(Line::raw(" "));
    for r in 0..7 {
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::raw("  "));
        for (li, glyph) in letters.iter().enumerate() {
            let src = glyph[r];
            let chars: Vec<char> = src.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let on = chars[i] == '#';
                let mut j = i;
                while j < chars.len() && (chars[j] == '#') == on {
                    j += 1;
                }
                let run = j - i;
                let text = " ".repeat(run);
                if on {
                    spans.push(Span::styled(text, Style::default().bg(PRIMARY)));
                } else {
                    spans.push(Span::raw(text));
                }
                i = j;
            }
            if li < letters.len() - 1 {
                spans.push(Span::raw("  "));
            }
        }
        if r == 6 {
            spans.push(Span::raw("   "));
            spans.push(Span::styled("v0.1", Style::default().fg(THIRD)));
        }
        out.push(Line::from(spans));
    }

    out.push(Line::raw(" "));
    out.push(Line::from(Span::styled(
        "  Coding Agent for Local LLMs",
        Style::default().fg(THIRD),
    )));
    // Session-context strip under the tagline: cwd · git · language · caps ·
    // model. Every field is best-effort — an unresolved one is dropped rather
    // than rendered blank.
    if let Some(strip) = context_strip(cfg, model_name) {
        out.push(strip);
    }
    out.push(Line::raw(" "));
    out
}

/// The dim identity strip shown under the banner tagline. Returns `None` only
/// when nothing at all could be resolved. Middot separators in `#2f3240`,
/// field text in `DIM_COLOR`, the git-clean ✓ in `ADD_COLOR`.
fn context_strip(cfg: &Config, model_name: &str) -> Option<Line<'static>> {
    /// Separator colour (`#2f3240`) — dimmer than the field text so the
    /// middots recede and the fields read as the content.
    const SEP: Color = Color::Rgb(47, 50, 64);
    let dim = Style::default().fg(DIM_COLOR);

    let cwd = std::env::current_dir().ok();
    let cwd_name = cwd
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .map(str::to_string);
    let branch = cwd.as_deref().and_then(git_branch);
    let language = capability_io::run_detect_languages(None)
        .data
        .and_then(|d| d.languages.into_iter().next())
        .map(|l| format!("{} {}%", l.language.to_lowercase(), l.percent));
    let caps = capabilities_core::discover_external(cfg).len();

    // Each field is a span group; unresolved fields are simply skipped.
    let mut fields: Vec<Vec<Span<'static>>> = Vec::new();
    if let Some(name) = cwd_name {
        fields.push(vec![Span::styled(format!("cwd {name}"), dim)]);
    }
    if let Some(branch) = branch {
        let mut group = vec![Span::styled(format!("git {branch}"), dim)];
        if cwd.as_deref().is_some_and(git_is_clean) {
            group.push(Span::styled(
                " ✓".to_string(),
                Style::default().fg(ADD_COLOR),
            ));
        }
        fields.push(group);
    }
    if let Some(language) = language {
        fields.push(vec![Span::styled(language, dim)]);
    }
    fields.push(vec![Span::styled(format!("caps {caps}"), dim)]);
    if !model_name.is_empty() {
        fields.push(vec![Span::styled(model_name.to_string(), dim)]);
    }
    if fields.is_empty() {
        return None;
    }

    let mut spans = vec![Span::raw("  ")];
    for (i, mut group) in fields.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ".to_string(), Style::default().fg(SEP)));
        }
        spans.append(&mut group);
    }
    Some(Line::from(spans))
}

/// Best-effort current git branch: read `.git/HEAD` and parse
/// `ref: refs/heads/<branch>`. `None` for no repo, a detached HEAD, or a
/// worktree `.git` file. No subprocess — mirrors `capability-session-context`
/// so the branch resolves even without `git` on `PATH`.
fn git_branch(dir: &Path) -> Option<String> {
    let head = std::fs::read_to_string(dir.join(".git").join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_string)
}

/// Best-effort "working tree is clean" check via `git status --porcelain`.
/// Returns `false` when `git` is absent, errors, or reports any change — so
/// the ✓ appears only when a clean tree is positively confirmed. One-time at
/// startup; fully guarded.
fn git_is_clean(dir: &Path) -> bool {
    std::process::Command::new("git")
        .current_dir(dir)
        .args(["status", "--porcelain"])
        .output()
        .is_ok_and(|out| out.status.success() && out.stdout.is_empty())
}
