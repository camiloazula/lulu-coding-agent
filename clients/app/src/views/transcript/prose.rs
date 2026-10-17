//! The answer and what stands around it (`app.md` §9.8, §9.9, §9.10): the
//! answer as Markdown, inline code on `accent_soft`, fenced code in
//! `surface` with syntax colours, the paths in it links; the footer; a
//! notice; a problem.

use std::fmt::Write as _;
use std::path::Path;

use agent::present::{self, Problem};
use agent::turn::{Block, Failure};
use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, TestSupportExt as _,
};

use super::button::open_in_editor;
use super::Paint;

/// The scheme the app gives a path it turned into a link, so that a click
/// on it is told from a click on a web address.
const FILE: &str = "lulu-file:";

/// The answer, as Markdown.
pub(super) fn answer(p: &Paint, ix: usize, turn: usize, at: usize, text: &str) -> AnyElement {
    let workspace = p.workspace.clone();
    let linked = linkify(text, &p.workspace);
    div()
        .id(("answer", ix))
        .test_support()
        .text_size(px(14.))
        .line_height(relative(1.6))
        .text_color(p.t.text)
        .child(
            TextView::markdown(
                SharedString::from(format!("answer-{turn}-{at}")),
                SharedString::from(linked),
            )
            .style(p.text_style.clone())
            .selectable(true)
            .on_link_click(move |url, _, _, _| {
                if let Some(path) = url.strip_prefix(FILE) {
                    open_in_editor(&workspace, path);
                } else {
                    open_url(url);
                }
            }),
        )
        .into_any_element()
}

/// A web address opens in the browser.
fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    if let Ok(mut child) = std::process::Command::new("open").arg(url).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// `text` with each inline-code span that names a file of the workspace
/// made a link to it. Fenced code is left alone.
pub(super) fn linkify(text: &str, workspace: &Path) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
            out.push_str(line);
            continue;
        }
        if fenced || !line.contains('`') {
            out.push_str(line);
            continue;
        }
        out.push_str(&linkify_line(line, workspace));
    }
    out
}

fn linkify_line(line: &str, workspace: &Path) -> String {
    let parts: Vec<&str> = line.split('`').collect();
    // An odd number of backticks leaves the last span open: not code.
    if parts.len() < 3 || parts.len().is_multiple_of(2) {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 32);
    for (at, part) in parts.iter().enumerate() {
        if at % 2 == 0 {
            out.push_str(part);
        } else if let Some(path) = file_in(part, workspace) {
            let _ = write!(out, "[`{part}`]({FILE}{path})");
        } else {
            out.push('`');
            out.push_str(part);
            out.push('`');
        }
    }
    out
}

/// The file a code span names, if it names one that exists: a path, with
/// or without the `:line` an editor shows after it.
fn file_in<'a>(span: &'a str, workspace: &Path) -> Option<&'a str> {
    if span.is_empty() || span.len() > 240 || span.chars().any(|c| c.is_whitespace() || c == ')') {
        return None;
    }
    let path = match span.rsplit_once(':') {
        Some((path, line)) if !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()) => path,
        _ => span,
    };
    let looks_like_a_file = path.contains('/')
        || path
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && (1..=5).contains(&ext.len()));
    (looks_like_a_file && super::button::resolve(workspace, path).is_file()).then_some(path)
}

/// The turn's footer: `24.8s · 6.1k in · 412 out`, and for the last turn
/// `· 2 files changed` when the session's tools wrote any.
pub(super) fn footer(
    p: &Paint,
    ix: usize,
    in_tok: u32,
    out_tok: u32,
    elapsed_ms: u64,
    changed: usize,
) -> AnyElement {
    let t = p.t;
    h_flex()
        .id(("footer", ix))
        .test_support()
        .font_family(p.mono.clone())
        .text_size(px(12.))
        .text_color(t.hint)
        .child(present::footer(
            elapsed_ms,
            u64::from(in_tok),
            u64::from(out_tok),
        ))
        .when(changed > 0, |row| {
            row.child(present::FACT_SEPARATOR).child(
                div()
                    .id("files-changed")
                    .test_support()
                    .text_color(t.muted)
                    .child(files_changed(changed)),
            )
        })
        .into_any_element()
}

/// `1 file changed`, `2 files changed`.
pub(super) fn files_changed(count: usize) -> String {
    format!("{count} file{} changed", if count == 1 { "" } else { "s" })
}

/// A line in `colour` after its icon (§9.9).
pub(super) fn notice(icon: IconName, colour: Hsla, words: String, ix: usize) -> AnyElement {
    h_flex()
        .id(("notice", ix))
        .test_support()
        .items_start()
        .gap(px(8.))
        .text_size(px(13.))
        .text_color(colour)
        .child(div().flex_none().pt(px(2.)).child(Icon::new(icon).small()))
        .child(div().flex_1().min_w_0().child(words))
        .into_any_element()
}

/// A problem block (§9.10): its icon and bold title in its colour, the
/// cause under it.
pub(super) fn problem(p: &Paint, ix: usize, failed: bool, title: &str, cause: &str) -> AnyElement {
    let t = p.t;
    let (icon, colour) = if failed {
        (IconName::CircleX, t.err)
    } else {
        (IconName::TriangleAlert, t.warn)
    };
    v_flex()
        .id(("problem", ix))
        .test_support()
        .gap(px(4.))
        .child(
            h_flex()
                .gap(px(8.))
                .child(Icon::new(icon).small().text_color(colour))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(colour)
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .pl(px(22.))
                .text_size(px(13.))
                .text_color(t.muted)
                .child(cause.to_string()),
        )
        .into_any_element()
}

/// A non-text block, drawn: a notice, a problem, the footer, a stop.
pub(super) fn aside(p: &Paint, ix: usize, block: &Block, last_turn: bool) -> Option<AnyElement> {
    let t = p.t;
    Some(match block {
        Block::System { text } => notice(IconName::Info, t.muted, text.clone(), ix),
        Block::RejectedDraft {
            capability, reason, ..
        } => notice(
            IconName::RotateCcw,
            t.muted,
            format!(
                "{capability} rejected this draft: {}",
                agent::first_line(reason)
            ),
            ix,
        ),
        Block::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
        } => footer(
            p,
            ix,
            *in_tok,
            *out_tok,
            *elapsed_ms,
            if last_turn { p.files_changed } else { 0 },
        ),
        Block::Cancelled { elapsed_ms } => notice(
            IconName::CirclePause,
            t.hint,
            present::stopped_by_you(*elapsed_ms),
            ix,
        ),
        Block::Incomplete { ending } => problem(
            p,
            ix,
            false,
            Problem::incomplete(ending).title(),
            &present::sentence(&ending.detail()),
        ),
        Block::Failed { failure, message } => {
            let which = match failure {
                Failure::Run => Problem::Failed,
                Failure::OutOfMemory => Problem::OutOfMemory,
                Failure::Session => Problem::NotRun,
            };
            problem(p, ix, true, which.title(), &present::sentence(message))
        }
        // The TUI's words for it (`turn/render/problem.rs`).
        Block::AgentGone => problem(
            p,
            ix,
            true,
            Problem::AgentGone.title(),
            "Exit and restart lulu.",
        ),
        Block::Error { text } => problem(
            p,
            ix,
            true,
            agent::first_line(text),
            &present::sentence(&text.lines().skip(1).collect::<Vec<_>>().join(" ")),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "").unwrap();
        std::fs::write(dir.path().join("README.md"), "").unwrap();
        dir
    }

    #[test]
    fn a_code_span_that_names_a_file_of_the_workspace_becomes_a_link() {
        let dir = workspace();
        let text = "See `src/lib.rs` and `README.md:12`, not `self.state` or `src/gone.rs`.\n";
        assert_eq!(
            linkify(text, dir.path()),
            "See [`src/lib.rs`](lulu-file:src/lib.rs) and [`README.md:12`](lulu-file:README.md), not `self.state` or `src/gone.rs`.\n"
        );
    }

    #[test]
    fn fenced_code_and_open_spans_are_left_as_they_are() {
        let dir = workspace();
        let fenced = "```\n`src/lib.rs`\n```\nafter `src/lib.rs`\n";
        let linked = linkify(fenced, dir.path());
        assert!(linked.starts_with("```\n`src/lib.rs`\n```\n"), "{linked}");
        assert!(linked.ends_with("after [`src/lib.rs`](lulu-file:src/lib.rs)\n"));
        assert_eq!(
            linkify("an open `src/lib.rs span\n", dir.path()),
            "an open `src/lib.rs span\n"
        );
    }

    #[test]
    fn the_footer_counts_files_in_the_singular_too() {
        assert_eq!(files_changed(1), "1 file changed");
        assert_eq!(files_changed(2), "2 files changed");
    }
}
