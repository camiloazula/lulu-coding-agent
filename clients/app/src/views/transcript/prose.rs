//! The answer and what stands around it: the
//! answer as Markdown in the app's own scale (`theme::text_view_style`),
//! inline code on `raised`, fenced code in `surface` with syntax colours, the
//! paths in it links; the footer; a notice; a problem.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use agent::present::{self, TurnProblem, Way};
use agent::turn::Block;
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::answers::{DrawnAnswer, KeptView};
use super::button::{openable, Copier};
use super::RowPaint;
use crate::icons::Glyph;
use crate::platform::{run, Platform};
use crate::theme::{TextRole, Tokens, Type as _};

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
pub(super) fn answer(
    paint: &RowPaint,
    row_index: usize,
    turn: usize,
    at: usize,
    drawn: &DrawnAnswer,
) -> AnyElement {
    let view = paint.view.clone();
    let paths = drawn.linked.paths.clone();
    let group: SharedString = format!("answer-{row_index}").into();
    // What the model wrote, not the text with the app's links in it.
    let said = match &*paint.frame.turns[turn].blocks[at].block {
        Block::Text { text } => text.clone(),
        _ => String::new(),
    };
    let copier = paint.copier();
    let corner = (copier.clone(), group.clone(), paint.faces.sans.clone());
    // A list whose rows do not fill its view takes the reader to the end, so
    // an answer not yet parsed holds the window's height until it is.
    let awaits_parse = drawn.kept.as_ref().is_some_and(KeptView::awaits_parse);
    let markdown = match &drawn.kept {
        Some(kept) => TextView::new(&kept.view),
        // Short: parsed as its row is drawn.
        None => TextView::markdown(
            SharedString::from(format!("answer-{turn}-{at}")),
            drawn.linked.text.clone(),
        ),
    };
    h_flex()
        .id(("answer", row_index))
        .test_support()
        .group(group.clone())
        .items_end()
        .gap(px(8.))
        .slot(TextRole::Body, &paint.tokens)
        .text_color(paint.tokens.text)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(awaits_parse, |space| space.min_h(px(paint.window_height)))
                .child(
                    markdown
                        .style(paint.faces.text_style.clone())
                        .selectable(true)
                        .code_block_actions(move |code, _, _| {
                            code_corner(&corner.0, &corner.1, &corner.2, turn, at, code)
                        })
                        .on_link_click(move |url, _, window, cx| {
                            if let Some(spelled) = url.strip_prefix(FILE) {
                                if let Some((path, line)) = file_link(spelled, &paths) {
                                    let _ = view.update(cx, |session_view, cx| {
                                        session_view.open_file(path, line, window, cx);
                                    });
                                }
                            } else {
                                open_url(url);
                            }
                        }),
                ),
        )
        // The answer alone, at its end.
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
        .sans(TextRole::Meta, &copier.tokens, sans.clone())
        .text_color(copier.tokens.muted)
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
fn file_in<'a>(span: &'a str, workspace: &Path, known: &mut HashSet<String>) -> Option<&'a str> {
    if span.is_empty() || span.len() > 240 || span.chars().any(|ch| ch.is_whitespace() || ch == ')')
    {
        return None;
    }
    let path = match span.rsplit_once(':') {
        Some((path, line)) if !line.is_empty() && line.chars().all(|ch| ch.is_ascii_digit()) => {
            path
        }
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
pub(super) fn footer(
    paint: &RowPaint,
    row_index: usize,
    in_tok: u32,
    out_tok: u32,
    elapsed_ms: u64,
    changed: usize,
) -> AnyElement {
    let tokens = paint.tokens;
    h_flex()
        .id(("footer", row_index))
        .test_support()
        .code(TextRole::Meta, &tokens, paint.faces.mono.clone())
        .text_color(tokens.hint)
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
                    .text_color(tokens.muted)
                    .underline()
                    .text_decoration_color(tokens.hint)
                    .hover(move |link| link.text_color(tokens.text))
                    .on_click(paint.open_changes())
                    .child(files_changed(changed)),
            )
        })
        .into_any_element()
}

/// `1 file changed`, `2 files changed`.
pub(super) fn files_changed(count: usize) -> String {
    format!("{count} file{} changed", if count == 1 { "" } else { "s" })
}

/// A line in `colour` after its icon.
pub(super) fn notice(glyph: Glyph, tokens: &Tokens, words: String, row_index: usize) -> AnyElement {
    h_flex()
        .id(("notice", row_index))
        .test_support()
        .items_start()
        .gap(px(8.))
        .slot(TextRole::Ui, tokens)
        .text_color(glyph.paint(tokens))
        .child(div().flex_none().pt(px(2.)).child(glyph.icon(tokens)))
        .child(div().flex_1().min_w_0().child(words))
        .into_any_element()
}

/// A problem block: its icon and bold title in its colour, the
/// cause under it.
pub(super) fn problem(
    paint: &RowPaint,
    row_index: usize,
    failed: bool,
    title: &str,
    cause: &str,
    ways: &'static [Way],
) -> AnyElement {
    let tokens = paint.tokens;
    let glyph = if failed {
        Glyph::Failed
    } else {
        Glyph::StoppedEarly
    };
    let colour = glyph.paint(&tokens);
    v_flex()
        .id(("problem", row_index))
        .test_support()
        .gap(px(4.))
        .child(
            h_flex()
                .gap(px(8.))
                .child(glyph.icon(&tokens))
                .child(div().strong().text_color(colour).child(title.to_string())),
        )
        .child(
            div()
                .pl(px(22.))
                .slot(TextRole::Ui, &tokens)
                .text_color(tokens.muted)
                .child(cause.to_string()),
        )
        .when(!ways.is_empty(), |block| {
            block.child(super::cards::problem::bar(paint, row_index, ways))
        })
        .into_any_element()
}

/// A non-text block, drawn: a notice, a problem, the footer, a stop. A
/// problem that is the conversation's latest and nothing runs after it
/// carries the buttons of its ways forward (`latest`).
pub(super) fn aside(
    paint: &RowPaint,
    row_index: usize,
    block: &Block,
    last_turn: bool,
    latest: bool,
) -> Option<AnyElement> {
    let tokens = paint.tokens;
    Some(match block {
        Block::System { text } => notice(Glyph::Notice, &tokens, text.clone(), row_index),
        Block::RejectedDraft {
            capability, reason, ..
        } => notice(
            Glyph::Retried,
            &tokens,
            format!(
                "{capability} rejected this draft: {}",
                agent::first_line(reason)
            ),
            row_index,
        ),
        // The work's steps and lines are its work row's to say, so the
        // footer keeps to its time and tokens.
        Block::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
            ..
        } => footer(
            paint,
            row_index,
            *in_tok,
            *out_tok,
            *elapsed_ms,
            if last_turn { paint.files_changed } else { 0 },
        ),
        Block::Cancelled { elapsed_ms } => notice(
            Glyph::StoppedByYou,
            &tokens,
            present::stopped_by_you(*elapsed_ms),
            row_index,
        ),
        Block::Incomplete { ending } => {
            let which = TurnProblem::incomplete(ending);
            problem(
                paint,
                row_index,
                false,
                which.title(),
                &present::sentence(&ending.detail()),
                ways(which, latest),
            )
        }
        Block::Failed { failure, message } => {
            let which = TurnProblem::of_failure(*failure);
            problem(
                paint,
                row_index,
                true,
                which.title(),
                &present::sentence(message),
                ways(which, latest),
            )
        }
        // The TUI's words for it (`turn/render/problem.rs`).
        Block::AgentGone => problem(
            paint,
            row_index,
            true,
            TurnProblem::AgentGone.title(),
            "Exit and restart lulu.",
            &[],
        ),
        Block::Error { text } => problem(
            paint,
            row_index,
            true,
            agent::first_line(text),
            &present::sentence(&text.lines().skip(1).collect::<Vec<_>>().join(" ")),
            &[],
        ),
        _ => return None,
    })
}

/// The buttons after `which`, when it is the one to answer.
fn ways(which: TurnProblem, latest: bool) -> &'static [Way] {
    if latest {
        which.ways()
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests;
