//! The answer and what stands around it (`app.md` §9.8, §9.9, §9.10): the
//! answer as Markdown in the app's own scale (`theme::text_view_style`),
//! inline code on `raised`, fenced code in `surface` with syntax colours, the
//! paths in it links; the footer; a notice; a problem.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use agent::present::{self, Problem, Way};
use agent::turn::Block;
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::button::{openable, Copier};
use super::Paint;
use crate::icons::Glyph;
use crate::platform::{run, Platform};
use crate::theme::{Slot, Tokens, Type as _};

/// The scheme the app gives a path it turned into a link, so that a click
/// on it is told from a click on a web address.
const FILE: &str = "lulu-file:";

/// An answer's text with its file spans made links, and the files it
/// linked: a click follows `lulu-file:` only for one of those, never for a
/// link the model wrote itself.
#[derive(Clone)]
pub(super) struct Linked {
    pub text: SharedString,
    pub paths: Arc<HashSet<String>>,
}

/// The answer, as Markdown.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn answer(p: &Paint, ix: usize, turn: usize, at: usize, linked: &Linked) -> AnyElement {
    let view = p.view.clone();
    let paths = linked.paths.clone();
    let group: SharedString = format!("answer-{ix}").into();
    // What the model wrote, not the text with the app's links in it.
    let said = match &*p.frame.turns[turn].blocks[at].block {
        Block::Text { text } => text.clone(),
        _ => String::new(),
    };
    let copier = p.copier();
    let corner = (copier.clone(), group.clone(), p.sans.clone());
    h_flex()
        .id(("answer", ix))
        .test_support()
        .group(group.clone())
        .items_end()
        .gap(px(8.))
        .slot(Slot::Body, &p.t)
        .text_color(p.t.text)
        .child(
            div().flex_1().min_w_0().child(
                TextView::markdown(
                    SharedString::from(format!("answer-{turn}-{at}")),
                    linked.text.clone(),
                )
                .style(p.text_style.clone())
                .selectable(true)
                .code_block_actions(move |code, _, _| {
                    code_corner(&corner.0, &corner.1, &corner.2, turn, at, code)
                })
                .on_link_click(move |url, _, window, cx| {
                    if let Some(spelled) = url.strip_prefix(FILE) {
                        if let Some((path, line)) = file_link(spelled, &paths) {
                            let _ = view.update(cx, |ws, cx| ws.open_file(path, line, window, cx));
                        }
                    } else {
                        open_url(url);
                    }
                }),
            ),
        )
        // The answer alone, at its end (§15).
        .child(div().flex_none().pb(px(1.)).child(copier.control(
            group,
            format!("copy-answer-{turn}-{at}").into(),
            "Copy the answer",
            said,
        )))
        .into_any_element()
}

/// The corner of a fenced code block: its language, which the library draws
/// there unless something else takes the corner (quiet, in `sans`), and a
/// copy of the code alone, there while the pointer is over the answer it is
/// in. The copy sits just left of the language, out of the corner's width,
/// so the corner hugs its language; hover changes only whether it shows,
/// never the layout (a change of layout between prepaint and paint is
/// GPUI's panic).
fn code_corner(
    copier: &Copier,
    group: &SharedString,
    sans: &SharedString,
    turn: usize,
    at: usize,
    code: &CodeBlock,
) -> AnyElement {
    let source = code.code();
    // Where the block starts in the answer: the same block, the same key.
    let start = code.span.map_or(0, |span| span.start);
    let key: SharedString = format!("copy-code-{turn}-{at}-{start}").into();
    h_flex()
        .relative()
        .items_center()
        .min_h(px(20.))
        .sans(Slot::Meta, &copier.t, sans.clone())
        .text_color(copier.t.muted)
        .children(
            code.lang()
                .filter(|lang| !lang.is_empty())
                .map(|lang| div().px(px(4.)).child(lang)),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right(relative(1.))
                .mr(px(4.))
                .child(copier.control(group.clone(), key, "Copy the code", source.to_string())),
        )
        .into_any_element()
}

/// The file a `lulu-file:` link names, and the line after it, if the answer
/// linked that file: a link the model wrote itself opens nothing.
fn file_link<'a>(spelled: &'a str, paths: &HashSet<String>) -> Option<(&'a str, Option<usize>)> {
    if paths.contains(spelled) {
        return Some((spelled, None));
    }
    let (path, line) = crate::views::pane::split_line(spelled);
    if line.is_some() && paths.contains(path) {
        return Some((path, line));
    }
    // A line the pane cannot go to (`:0`, too many digits): the file alone.
    let (path, _) = spelled.rsplit_once(':')?;
    paths.contains(path).then_some((path, None))
}

/// A web address opens in the browser.
fn open_url(url: &str) {
    if let Some(launch) = Platform::current().open_url(url) {
        run("a web address", &[launch]);
    }
}

/// `text` with each inline-code span that names a file of the workspace
/// made a link to it. Fenced code is left alone. `known` holds the files
/// already found to be there, so a streamed answer asks the file system once
/// per file, not once per word.
pub(super) fn linkify(text: &str, workspace: &Path, known: &mut HashSet<String>) -> Linked {
    let mut out = String::with_capacity(text.len());
    let mut paths = HashSet::new();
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
        out.push_str(&linkify_line(line, workspace, known, &mut paths));
    }
    Linked {
        text: out.into(),
        paths: Arc::new(paths),
    }
}

fn linkify_line(
    line: &str,
    workspace: &Path,
    known: &mut HashSet<String>,
    paths: &mut HashSet<String>,
) -> String {
    let parts: Vec<&str> = line.split('`').collect();
    // An odd number of backticks leaves the last span open: not code.
    if parts.len() < 3 || parts.len().is_multiple_of(2) {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 32);
    for (at, part) in parts.iter().enumerate() {
        if at % 2 == 0 {
            out.push_str(part);
        } else if let Some(path) = file_in(part, workspace, known) {
            // The span whole: a line after the path is the pane's to honour.
            let _ = write!(out, "[`{part}`]({FILE}{part})");
            paths.insert(path.to_string());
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn file_in<'a>(span: &'a str, workspace: &Path, known: &mut HashSet<String>) -> Option<&'a str> {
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
    if !looks_like_a_file {
        return None;
    }
    if known.contains(path) {
        return Some(path);
    }
    openable(workspace, path)?;
    known.insert(path.to_string());
    Some(path)
}

/// The turn's footer: `24.8s · 6.1k in · 412 out`, and for the last turn
/// `· 2 files changed` when the session's tools wrote any.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        .code(Slot::Meta, &t, p.mono.clone())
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
                    .aria_label("Review the changes")
                    .cursor_pointer()
                    .text_color(t.muted)
                    .underline()
                    .text_decoration_color(t.hint)
                    .hover(move |link| link.text_color(t.text))
                    .on_click(p.open_changes())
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn notice(glyph: Glyph, t: &Tokens, words: String, ix: usize) -> AnyElement {
    h_flex()
        .id(("notice", ix))
        .test_support()
        .items_start()
        .gap(px(8.))
        .slot(Slot::Ui, t)
        .text_color(glyph.paint(t))
        .child(div().flex_none().pt(px(2.)).child(glyph.icon(t)))
        .child(div().flex_1().min_w_0().child(words))
        .into_any_element()
}

/// A problem block (§9.10): its icon and bold title in its colour, the
/// cause under it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn problem(
    p: &Paint,
    ix: usize,
    failed: bool,
    title: &str,
    cause: &str,
    ways: &'static [Way],
) -> AnyElement {
    let t = p.t;
    let glyph = if failed {
        Glyph::Failed
    } else {
        Glyph::StoppedEarly
    };
    let colour = glyph.paint(&t);
    v_flex()
        .id(("problem", ix))
        .test_support()
        .gap(px(4.))
        .child(
            h_flex()
                .gap(px(8.))
                .child(glyph.icon(&t))
                .child(div().strong().text_color(colour).child(title.to_string())),
        )
        .child(
            div()
                .pl(px(22.))
                .slot(Slot::Ui, &t)
                .text_color(t.muted)
                .child(cause.to_string()),
        )
        .when(!ways.is_empty(), |block| {
            block.child(super::cards::problem::bar(p, ix, ways))
        })
        .into_any_element()
}

/// A non-text block, drawn: a notice, a problem, the footer, a stop. A
/// problem that is the conversation's latest and nothing runs after it
/// carries the buttons of its ways forward (`latest`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn aside(
    p: &Paint,
    ix: usize,
    block: &Block,
    last_turn: bool,
    latest: bool,
) -> Option<AnyElement> {
    let t = p.t;
    Some(match block {
        Block::System { text } => notice(Glyph::Notice, &t, text.clone(), ix),
        Block::RejectedDraft {
            capability, reason, ..
        } => notice(
            Glyph::Retried,
            &t,
            format!(
                "{capability} rejected this draft: {}",
                agent::first_line(reason)
            ),
            ix,
        ),
        // The work's steps and lines are its work row's to say (§15), so the
        // footer keeps to its time and tokens.
        Block::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
            ..
        } => footer(
            p,
            ix,
            *in_tok,
            *out_tok,
            *elapsed_ms,
            if last_turn { p.files_changed } else { 0 },
        ),
        Block::Cancelled { elapsed_ms } => notice(
            Glyph::StoppedByYou,
            &t,
            present::stopped_by_you(*elapsed_ms),
            ix,
        ),
        Block::Incomplete { ending } => {
            let which = Problem::incomplete(ending);
            problem(
                p,
                ix,
                false,
                which.title(),
                &present::sentence(&ending.detail()),
                ways(which, latest),
            )
        }
        Block::Failed { failure, message } => {
            let which = Problem::of_failure(*failure);
            problem(
                p,
                ix,
                true,
                which.title(),
                &present::sentence(message),
                ways(which, latest),
            )
        }
        // The TUI's words for it (`turn/render/problem.rs`).
        Block::AgentGone => problem(
            p,
            ix,
            true,
            Problem::AgentGone.title(),
            "Exit and restart lulu.",
            &[],
        ),
        Block::Error { text } => problem(
            p,
            ix,
            true,
            agent::first_line(text),
            &present::sentence(&text.lines().skip(1).collect::<Vec<_>>().join(" ")),
            &[],
        ),
        _ => return None,
    })
}

/// The buttons after `which`, when it is the one to answer.
fn ways(which: Problem, latest: bool) -> &'static [Way] {
    if latest {
        which.ways()
    } else {
        &[]
    }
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

    fn linked(text: &str, dir: &Path) -> Linked {
        linkify(text, dir, &mut HashSet::new())
    }

    #[test]
    fn a_code_span_that_names_a_file_of_the_workspace_becomes_a_link() {
        let dir = workspace();
        let own = dir.path().canonicalize().unwrap();
        let text = "See `src/lib.rs` and `README.md:12`, not `self.state` or `src/gone.rs`.\n";
        let done = linked(text, &own);
        assert_eq!(
            done.text,
            "See [`src/lib.rs`](lulu-file:src/lib.rs) and [`README.md:12`](lulu-file:README.md:12), not `self.state` or `src/gone.rs`.\n"
        );
        let mut paths: Vec<&str> = done.paths.iter().map(String::as_str).collect();
        paths.sort_unstable();
        assert_eq!(paths, ["README.md", "src/lib.rs"], "the files it linked");
    }

    #[test]
    fn a_click_follows_only_a_link_the_answer_made_and_keeps_its_line() {
        let paths: HashSet<String> = ["src/lib.rs".to_string()].into();
        assert_eq!(file_link("src/lib.rs", &paths), Some(("src/lib.rs", None)));
        assert_eq!(
            file_link("src/lib.rs:42", &paths),
            Some(("src/lib.rs", Some(42)))
        );
        assert_eq!(
            file_link("/etc/hosts", &paths),
            None,
            "the model's own link"
        );
        assert_eq!(file_link("/etc/hosts:1", &paths), None);
        assert_eq!(
            file_link("src/lib.rs:0", &paths),
            Some(("src/lib.rs", None))
        );
        let huge = format!("src/lib.rs:{}0", usize::MAX);
        assert_eq!(file_link(&huge, &paths), Some(("src/lib.rs", None)));
    }

    #[test]
    fn a_span_outside_the_workspace_or_a_folder_is_not_a_link() {
        let dir = workspace();
        let own = dir.path().canonicalize().unwrap();
        let done = linked(
            "`/etc/hosts` `../x.rs` `src/` `/Applications/Calculator.app`\n",
            &own,
        );
        assert!(done.paths.is_empty(), "{:?}", done.paths);
        assert!(!done.text.contains("lulu-file"));
    }

    #[test]
    fn a_file_found_once_is_not_asked_for_again() {
        let dir = workspace();
        let own = dir.path().canonicalize().unwrap();
        let mut known = HashSet::new();
        let _ = linkify("`src/lib.rs`\n", &own, &mut known);
        std::fs::remove_file(own.join("src/lib.rs")).unwrap();
        let again = linkify("`src/lib.rs` more\n", &own, &mut known);
        assert!(
            again.text.contains("lulu-file:src/lib.rs"),
            "{}",
            again.text
        );
    }

    #[test]
    fn fenced_code_and_open_spans_are_left_as_they_are() {
        let dir = workspace();
        let own = dir.path().canonicalize().unwrap();
        let fenced = "```\n`src/lib.rs`\n```\nafter `src/lib.rs`\n";
        let done = linked(fenced, &own);
        assert!(
            done.text.starts_with("```\n`src/lib.rs`\n```\n"),
            "{}",
            done.text
        );
        assert!(done
            .text
            .ends_with("after [`src/lib.rs`](lulu-file:src/lib.rs)\n"));
        assert_eq!(
            linked("an open `src/lib.rs span\n", &own).text,
            "an open `src/lib.rs span\n"
        );
    }

    #[test]
    fn the_footer_counts_files_in_the_singular_too() {
        assert_eq!(files_changed(1), "1 file changed");
        assert_eq!(files_changed(2), "2 files changed");
    }
}
