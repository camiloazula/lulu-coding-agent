//! The Steps tab's sections over what a step or a page holds (`app.md`
//! §16, "Reading a node"): its details, each long list of a fact, where a
//! turn's time went and what a request was sent, each under a header that
//! folds it and copies it. They sit in one box that scrolls and never takes
//! more than half the pane, so what the step holds keeps its room.
//!
//! What is folded is the pane's, kept from one step to the next (a reader
//! who folds what a request was sent wants it folded on the next request),
//! as is which lists are shown whole and which tools of a Prompt node's
//! Tools view are open.

use std::collections::HashSet;

use agent::turn::trace::{list_groups, Fact};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use crate::icons::{Chrome, Glyph};
use crate::theme::{mono, space, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// How many items a list shows before `Show all`.
pub(super) const LIST_SHOWN: usize = 8;

/// A section of the box, by what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PaneSection {
    Details,
    /// A fact's long list, by the fact's name (`Added`, `Calls`).
    List(&'static str),
    Shares,
    Sent,
}

impl PaneSection {
    /// Its id, as the tests find it: `pane-section-details`,
    /// `pane-section-list-added`.
    fn id(self) -> String {
        match self {
            Self::Details => "details".to_string(),
            Self::List(name) => format!("list-{}", name.to_lowercase().replace(' ', "-")),
            Self::Shares => "shares".to_string(),
            Self::Sent => "sent".to_string(),
        }
    }
}

/// What the reader folded and opened, kept across steps.
#[derive(Debug, Default)]
pub(super) struct Folds {
    folded: HashSet<PaneSection>,
    /// The lists shown whole, by their fact's name.
    whole: HashSet<&'static str>,
    /// The tools of a Tools view that are open, by name.
    pub tools: HashSet<String>,
}

impl Folds {
    pub(super) fn folded(&self, section: PaneSection) -> bool {
        self.folded.contains(&section)
    }

    fn toggle(&mut self, section: PaneSection) {
        if !self.folded.remove(&section) {
            self.folded.insert(section);
        }
    }
}

/// The box the sections sit in: as tall as they are, never more than
/// `most`, scrolled inside a frame that holds still under a scrollbar when
/// they are taller.
pub(super) fn upper(
    sections: Vec<AnyElement>,
    most: f32,
    scroll: &ScrollHandle,
) -> Option<AnyElement> {
    (!sections.is_empty()).then(|| {
        div()
            .relative()
            .flex_none()
            .child(
                v_flex()
                    .id("pane-upper")
                    .test_support()
                    .max_h(px(most))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .children(sections),
            )
            .vertical_scrollbar(scroll)
            .into_any_element()
    })
}

/// What a section's header says and copies.
pub(super) struct Head<'a> {
    pub section: PaneSection,
    pub title: &'a str,
    /// What it holds, in `hint` beside its title.
    pub summary: Option<String>,
    /// What its copy button puts on the clipboard.
    pub copy: String,
}

/// A section: its header (the fold's chevron, its title, what it holds in
/// `hint` and a copy button at its right end), then `body` unless it is
/// folded. A press on the header folds it or opens it; the copy button puts
/// `copy` on the clipboard and says so under the content.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn section(
    session_view: &SessionView,
    head: Head<'_>,
    body: impl FnOnce() -> AnyElement,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let Head {
        section,
        title,
        summary,
        copy,
    } = head;
    let folded = session_view.pane.sections.folded(section);
    let id = section.id();
    let raised = t.raised;
    let (muted, text) = (t.muted, t.text);
    let copied = SharedString::from(format!("Copied {}", title.to_lowercase()));
    let label = SharedString::from(format!("Copy {}", title.to_lowercase()));
    let header = h_flex()
        .id(SharedString::from(format!("pane-section-{id}")))
        .test_support()
        .aria_label(SharedString::from(title.to_string()))
        .aria_expanded(!folded)
        .flex_none()
        .gap(px(space::XS))
        .items_center()
        .px(px(space::L - space::XS))
        .py(px(space::XS))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .on_click(cx.listener(move |session_view, _, _, cx| {
            session_view.pane.sections.toggle(section);
            cx.notify();
        }))
        .child(if folded {
            Glyph::Folded.element(t)
        } else {
            Glyph::Unfolded.element(t)
        })
        .child(
            div()
                .flex_none()
                .slot(TextRole::Meta, t)
                .strong()
                .text_color(t.muted)
                .child(SharedString::from(title.to_string())),
        )
        .children(summary.map(|summary| {
            div()
                .min_w_0()
                .truncate()
                .slot(TextRole::Meta, t)
                .text_color(t.hint)
                .child(SharedString::from(summary))
        }))
        .child(div().flex_1())
        .child(
            div()
                .id(SharedString::from(format!("pane-section-copy-{id}")))
                .test_support()
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(4.))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |button| button.text_color(text))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                })
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    cx.stop_propagation();
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    session_view.pane.notice = Some((copied.to_string(), false));
                    cx.notify();
                }))
                .child(gpui_kit::component::Icon::new(Chrome::Copy.shape()).with_size(px(13.))),
        );
    v_flex()
        .flex_none()
        .border_b_1()
        .border_color(t.line)
        .child(header)
        .when(!folded, |section| section.child(body()))
        .into_any_element()
}

/// What a list section's header says beside its title: how many, and the
/// server they share when they all share one (`32 · lulu-chrome`).
pub(super) fn list_summary(fact: &Fact) -> String {
    let groups = list_groups(&fact.items);
    match groups.as_slice() {
        [one] => one.label().map_or_else(
            || fact.value.clone(),
            |label| format!("{}{}{label}", fact.value, agent::present::FACT_SEPARATOR),
        ),
        _ => fact.value.clone(),
    }
}

/// A fact's long list (`pane-list-…`), a row an item in the code face, the
/// prefix its items share said once over them (`mcp__lulu-chrome__`, and
/// how many) and each item after a `…`; the first [`LIST_SHOWN`] until
/// `Show all` is pressed.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn list(
    session_view: &SessionView,
    fact: &Fact,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let name = fact.name;
    let whole = session_view.pane.sections.whole.contains(name);
    let mono = mono(cx);
    let groups = list_groups(&fact.items);
    let mut left = if whole { usize::MAX } else { LIST_SHOWN };
    let mut body = v_flex()
        .id(SharedString::from(format!(
            "pane-list-{}",
            PaneSection::List(name).id()
        )))
        .test_support()
        .aria_label(SharedString::from(name))
        .aria_value(SharedString::from(fact.items.join("\n")))
        .flex_none()
        .gap(px(2.))
        .px(px(space::L))
        .pb(px(space::M))
        .slot(TextRole::Meta, t);
    for group in &groups {
        if left == 0 {
            break;
        }
        if !group.prefix.is_empty() {
            body = body.child(
                h_flex()
                    .gap(px(space::S))
                    .items_center()
                    .pt(px(space::XS))
                    .child(
                        div()
                            .px(px(space::XS + 2.))
                            .rounded(px(4.))
                            .bg(t.raised)
                            .text_color(t.muted)
                            .code(TextRole::Meta, t, mono.clone())
                            .child(SharedString::from(group.prefix.clone())),
                    )
                    .child(
                        div()
                            .text_color(t.hint)
                            .child(SharedString::from(group.rests.len().to_string())),
                    ),
            );
        }
        for rest in group.rests.iter().take(left) {
            body = body.child(
                h_flex()
                    .min_w_0()
                    .code(TextRole::Meta, t, mono.clone())
                    .text_color(t.text)
                    .when(!group.prefix.is_empty(), |row| {
                        row.child(div().flex_none().text_color(t.hint).child("…"))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(rest.clone())),
                    ),
            );
        }
        left = left.saturating_sub(group.rests.len());
    }
    if !whole && fact.items.len() > LIST_SHOWN {
        let raised = t.raised;
        body = body.child(
            div()
                .id(SharedString::from(format!(
                    "pane-list-all-{}",
                    PaneSection::List(name).id()
                )))
                .test_support()
                .aria_label(SharedString::from(format!("Show all {}", fact.items.len())))
                .mt(px(space::XS))
                .px(px(space::XS))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(t.accent)
                .hover(move |row| row.bg(raised))
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    session_view.pane.sections.whole.insert(name);
                    cx.notify();
                }))
                .child(SharedString::from(format!("Show all {}", fact.items.len()))),
        );
    }
    body.into_any_element()
}

/// Facts as text to copy, a line each (`Took: 1.9s`), a list's items after
/// its name.
pub(super) fn facts_text(facts: &[Fact]) -> String {
    facts
        .iter()
        .map(|fact| {
            if fact.items.is_empty() {
                format!("{}: {}", fact.name, fact.value)
            } else {
                format!("{}: {}", fact.name, fact.items.join(", "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
