//! The search's results (`app.md` §7): a row for each session whose title or
//! transcript holds the words, in place of the lists while a search is up.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    TestSupportExt as _,
};

use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::shell::{Hit, Shell};

/// What the search found: each session with its title, when it was used and
/// the words around the match in its transcript.
pub(super) fn results(shell: &Shell, tokens: &Tokens, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let hits = shell.results(cx);
    if hits.is_empty() {
        return vec![div()
            .id("no-results")
            .test_support()
            .px(px(12.))
            .py(px(8.))
            .slot(TextRole::Meta, tokens)
            .text_color(tokens.hint)
            .child("No session says that")
            .into_any_element()];
    }
    hits.into_iter()
        .enumerate()
        .map(|(at, hit)| result(at, hit, tokens, cx).into_any_element())
        .collect()
}

/// One match of the search; the words the memory capability matched in its
/// quote (`TranscriptHit::matched`) carry `accent_soft`.
fn result(at: usize, hit: Hit, tokens: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let raised = tokens.raised;
    let folder = hit
        .cwd
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let opened = hit.clone();
    let archived = hit.archived;
    v_flex()
        .id(("result", at))
        .test_support()
        .px(px(12.))
        .py(px(6.))
        .gap(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .child(
            h_flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .slot(TextRole::Ui, tokens)
                        .text_color(tokens.text)
                        .child(hit.title),
                )
                .child({
                    let meta = SharedString::from(if archived {
                        format!("{folder} · {} · archived", hit.when)
                    } else {
                        format!("{folder} · {}", hit.when)
                    });
                    div()
                        .id(("result-meta", at))
                        .test_support()
                        .flex_none()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.hint)
                        .aria_label(meta.clone())
                        .child(meta)
                }),
        )
        .children(hit.quote.map(|quote| {
            // The capability's own range, kept only where it is a piece of the
            // quote on character boundaries.
            let matched = hit.matched;
            let marked: Vec<_> = quote
                .get(matched.clone())
                .filter(|words| !words.is_empty())
                .map(|_| matched)
                .into_iter()
                .collect();
            let words = marked
                .iter()
                .map(|range| quote[range.clone()].to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let mark = HighlightStyle {
                background_color: Some(tokens.accent_soft),
                color: Some(tokens.text),
                ..HighlightStyle::default()
            };
            div()
                .id(("quote", at))
                .test_support()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.muted)
                .line_clamp(2)
                .aria_label(SharedString::from(quote.clone()))
                .aria_value(SharedString::from(words))
                .child(
                    StyledText::new(SharedString::from(quote))
                        .with_highlights(marked.into_iter().map(|range| (range, mark))),
                )
        }))
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.open_hit(&opened, window, cx);
        }))
}
