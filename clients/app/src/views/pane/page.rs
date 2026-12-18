//! What the Steps tab says of a node of the Trace view (`app.md` §14, §16):
//! the facts block over a step, and the page of a node that is no step (a
//! request, your message, a fold, a wait, a hook or a cut, a saved answer, a
//! whole turn). Every fact and word is the SDK's (`agent::turn::trace`'s
//! facts); this reads the turn and draws them.
//!
//! A page is a stop of the walk as a step is (`walk`): previous and next go
//! from it to the stops around it, and its rule says where it is. A page that
//! holds a text (a request's reply, your message, a saved answer) is searched
//! and copied as a step is; one that holds none leaves search and copy
//! unbound.
//!
//! The facts block never breaks a word: its name column is as wide as its
//! longest name, a value's box never narrower than its widest word, two facts
//! share a row only when both fit whole, and a lone fact takes the row.

mod facts_block;
mod reads;

pub(in crate::views) use self::facts_block::{fact_rows, kind_word};
pub(super) use self::facts_block::{fact_sections, FactsOf};
use self::facts_block::{names_width, shares};
use self::reads::PageView;
pub(super) use self::reads::{CallRow, PageReads, PageSource, StepFacts};

use std::rc::Rc;

use agent::present;
use agent::turn::detail::{DetailRow, PieceTone};
use agent::turn::trace::{FactTone, PageRead, PageTab, SentWith};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::drawn_step::DrawnStep;
use super::sections::{self, PaneSection};
use super::StepKey;
use crate::theme::{highlight_theme, space, TextRole, Tokens, Type as _};
use crate::views::transcript::{DiffBlock, DiffRow};
use crate::views::SessionView;

/// A page's head: its type's tile and word, its title, and at its right
/// end where it is in the walk (`7 of 27 · turn 2`), as a step's says.
fn head(page: &PageView, place: &str, tokens: &Tokens) -> AnyElement {
    h_flex()
        .id("pane-head")
        .test_support()
        .aria_value(SharedString::from(place.to_string()))
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(12.))
        .border_b_1()
        .border_color(tokens.line)
        .slot(TextRole::Ui, tokens)
        .child(crate::views::trace::tile(
            page.kind,
            space::compact(tokens.size),
            tokens,
        ))
        .child(
            div()
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child(SharedString::from(page.word.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(tokens.muted)
                .child(SharedString::from(page.title.clone())),
        )
        .child(
            div()
                .id("pane-counter")
                .test_support()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child(SharedString::from(place.to_string())),
        )
        .into_any_element()
}

/// The calls a page lists, a row each: its tile and word, its title and
/// what qualifies it; a press opens its step.
fn calls(
    title: &'static str,
    rows: Vec<CallRow>,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    v_flex()
        .id("pane-calls")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(space::LARGE))
        .py(px(space::MEDIUM))
        .gap(px(space::XS))
        .child(
            div()
                .slot(TextRole::Meta, tokens)
                .strong()
                .text_color(tokens.muted)
                .child(title),
        )
        .children(
            rows.into_iter()
                .enumerate()
                .map(|(at, row)| call_row(at, row, tokens, cx)),
        )
        .into_any_element()
}

/// One call a page lists (`pane-call-N`): its tile and word, its title and
/// what qualifies it; a press opens its step.
pub(super) fn call_row(
    at: usize,
    row: CallRow,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let raised = tokens.raised;
    let key = row.key.clone();
    h_flex()
        .id(("pane-call", at))
        .test_support()
        .aria_label(SharedString::from(format!("{}: {}", row.word, row.title)))
        .flex_none()
        .gap(px(space::SMALL))
        .items_center()
        .px(px(space::SMALL))
        .py(px(space::XS))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .on_click(cx.listener(move |session_view, _, window, cx| {
            session_view.open_step(key.clone(), window, cx);
        }))
        .child(kind_word(row.kind, &row.word, tokens))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.text)
                .child(SharedString::from(row.title)),
        )
        .children(row.meta.map(|meta| {
            div()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.muted)
                .child(SharedString::from(meta))
        }))
        .into_any_element()
}

/// A Prompt node's Diff as one block: each section under its title, its
/// change drawn as a step's whole diff is, or why there is none; its rows
/// line up one for one with the view's rows, which the search reads.
fn diff_of(read: &PageRead, tokens: &Tokens, cx: &App) -> DiffBlock {
    let theme = highlight_theme(cx);
    let mut rows = Vec::new();
    for section in &read.diff {
        rows.push(DiffRow::Hunk(section.title.clone()));
        match (&section.change, section.note) {
            (Some(change), _) => rows.extend(
                DiffBlock::build(change, agent::turn::diff::Extent::Whole, &theme, tokens).rows,
            ),
            (None, Some(note)) => rows.push(DiffRow::Hunk(note.to_string())),
            (None, None) => {}
        }
    }
    DiffBlock { rows, more: None }
}

/// A page's views as tabs (`pane-view-0`…): the one shown underlined; a
/// press shows another, and the pane keeps the choice for the next page of
/// the kind.
fn views_bar(
    tabs: &'static [PageTab],
    shown: PageTab,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = *tokens;
    h_flex()
        .id("pane-views")
        .test_support()
        .aria_value(SharedString::from(shown.words()))
        .flex_none()
        .gap(px(space::XS))
        .px(px(space::LARGE))
        .border_b_1()
        .border_color(tokens.line)
        .slot(TextRole::Meta, &tokens)
        .children(tabs.iter().enumerate().map(|(at, tab)| {
            let tab = *tab;
            let on = tab == shown;
            div()
                .id(("pane-view", at))
                .test_support()
                .aria_label(SharedString::from(tab.words()))
                .aria_selected(on)
                .flex_none()
                .px(px(space::SMALL))
                .py(px(space::XS))
                .mb(px(-1.))
                .cursor_pointer()
                .border_b_2()
                .border_color(if on { tokens.chip_paste } else { tokens.sunk })
                .text_color(if on { tokens.text } else { tokens.muted })
                .emphasis(on)
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    session_view.pane.pages.show_tab(tab);
                    session_view.pane.scroll = gpui_kit::ScrollHandle::new();
                    cx.notify();
                }))
                .child(tab.words())
        }))
        .into_any_element()
}

/// What a request was sent (`pane-sent`): its system prompt, tools and
/// blocks, each changed here or unchanged since an earlier request, a press
/// on one opening the Prompt node that says it changed; then how it asked
/// to be answered and what was added at its end.
fn sent_part(sent: &SentWith, tokens: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
    let name_w = names_width(tokens);
    let raised = tokens.raised;
    v_flex()
        .id("pane-sent")
        .test_support()
        .flex_none()
        .gap(px(space::XS))
        .px(px(space::LARGE))
        .pb(px(space::MEDIUM))
        .slot(TextRole::Meta, tokens)
        .children(sent.pieces.iter().enumerate().map(|(at, piece)| {
            let row = h_flex()
                .id(("pane-sent-piece", at))
                .test_support()
                .aria_label(SharedString::from(piece.name))
                .aria_value(SharedString::from(piece.words.clone()))
                .gap(px(space::SMALL))
                .items_start()
                .rounded(px(4.))
                .child(
                    div()
                        .flex_none()
                        .w(px(name_w))
                        .text_color(tokens.hint)
                        .truncate()
                        .child(piece.name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if piece.prompt.is_some() {
                            tokens.chip_paste
                        } else {
                            tokens.text
                        })
                        .child(SharedString::from(piece.words.clone())),
                );
            match piece.prompt {
                Some((id, turn)) => row
                    .cursor_pointer()
                    .hover(move |row| row.bg(raised))
                    .on_click(cx.listener(move |session_view, _, window, cx| {
                        session_view.open_step(StepKey::Node { turn, id }, window, cx);
                    }))
                    .into_any_element(),
                None => row.into_any_element(),
            }
        }))
        .children(sent.facts.iter().enumerate().map(|(at, fact)| {
            h_flex()
                .gap(px(space::SMALL))
                .items_start()
                .child(
                    div()
                        .flex_none()
                        .w(px(name_w))
                        .text_color(tokens.hint)
                        .truncate()
                        .child(fact.name),
                )
                .child(
                    div()
                        .id(("pane-sent-fact", at))
                        .test_support()
                        .aria_label(SharedString::from(fact.name))
                        .aria_value(SharedString::from(fact.value.clone()))
                        .flex_1()
                        .min_w_0()
                        .text_color(match fact.tone {
                            FactTone::Quiet => tokens.hint,
                            _ => tokens.text,
                        })
                        // A long list a row an item, all of it: what a
                        // request was sent at its end is a few blocks.
                        .child(if fact.items.is_empty() {
                            div()
                                .child(SharedString::from(fact.value.clone()))
                                .into_any_element()
                        } else {
                            v_flex()
                                .children(
                                    fact.items
                                        .iter()
                                        .map(|item| SharedString::from(item.clone())),
                                )
                                .into_any_element()
                        }),
                )
        }))
        .into_any_element()
}

/// The text a page holds as the rows the search looks in and `y` copies.
fn rows_of(text: &str) -> Vec<DetailRow> {
    text.split('\n')
        .map(|line| DetailRow {
            text: line.to_string(),
            tone: PieceTone::Text,
        })
        .collect()
}

/// What a frame of a page of the Trace view on the Steps tab wrote, and what
/// its draw reads: the page as read, `None` for a node that is gone, and its
/// place in the walk.
pub(super) struct PageShown {
    page: Option<PageView>,
    place: String,
}

impl PageShown {
    /// The frame's writes, in the order the page has always made them: the
    /// page reads, the text or view drawn again when it changed (and the
    /// step drawn before forgotten for a node that is gone), the walk the
    /// place is read in, and the line a search brings into view.
    pub(super) fn of(
        session_view: &mut SessionView,
        key: &StepKey,
        tokens: &Tokens,
        cx: &mut Context<SessionView>,
    ) -> Self {
        let (pages, source) = session_view.page_reads();
        let Some(page) = pages.page_view(key, &source) else {
            // Nothing of the step shown before stays to be searched or copied.
            session_view.pane.drawn = None;
            return Self {
                page: None,
                place: String::new(),
            };
        };
        // The text, or the view shown, drawn again only when it changed: the
        // search reads it, and `y` copies it.
        let text = page.text.clone().unwrap_or_default();
        let size = page
            .read
            .as_ref()
            .map_or(text.len(), |read| read.rows.len());
        let same = session_view.pane.drawn.as_ref().is_some_and(|drawn| {
            drawn.key == *key
                && drawn.block == size
                && drawn.tab == page.tab
                && drawn.dark == tokens.dark
        });
        if !same {
            let (lines, diff) = match &page.read {
                Some(read) => (
                    read.rows.clone(),
                    (!read.diff.is_empty()).then(|| Rc::new(diff_of(read, tokens, cx))),
                ),
                None if text.is_empty() => (Vec::new(), None),
                None => (rows_of(&text), None),
            };
            session_view.pane.drawn = Some(DrawnStep {
                key: key.clone(),
                block: size,
                progress: None,
                link: None,
                dark: tokens.dark,
                lines: Rc::new(lines),
                diff,
                tab: page.tab,
                folds: page.read.clone().filter(|read| !read.folds.is_empty()),
            });
        }
        let place = session_view.place_of(key, Some(page.turn));
        if page.text.is_some() || page.read.is_some() {
            super::steps::reveal(&mut session_view.pane, tokens);
        }
        Self {
            page: Some(page),
            place,
        }
    }

    /// The Steps tab on a page: its head, its facts, and its text (searched
    /// and copied as a step's content), its calls or where its time went.
    pub(super) fn draw(
        &self,
        session_view: &SessionView,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SessionView>,
    ) -> AnyElement {
        let Some(page) = &self.page else {
            return super::empty(present::NODE_GONE, tokens);
        };
        let head = head(page, &self.place, tokens);
        let width = session_view.pane_room(window);
        let mut parts = fact_sections(
            session_view,
            FactsOf {
                word: &page.word,
                facts: &page.facts,
                width,
                tokens,
            },
            window,
            cx,
        );
        if !page.shares.is_empty() {
            let copy = page
                .shares
                .iter()
                .map(|share| format!("{}: {}", share.name(), share.words()))
                .collect::<Vec<_>>()
                .join("\n");
            let body = shares(&page.shares, tokens);
            parts.push(sections::section(
                session_view,
                sections::Head {
                    section: PaneSection::Shares,
                    title: present::TIME_WENT,
                    summary: None,
                    copy,
                },
                move || body,
                tokens,
                cx,
            ));
        }
        if let Some(sent) = page.sent.as_ref() {
            let copy = sent
                .pieces
                .iter()
                .map(|piece| format!("{}: {}", piece.name, piece.words))
                .chain(std::iter::once(sections::facts_text(&sent.facts)))
                .collect::<Vec<_>>()
                .join("\n");
            let body = sent_part(sent, tokens, cx);
            parts.push(sections::section(
                session_view,
                sections::Head {
                    section: PaneSection::Sent,
                    title: present::SENT_WITH,
                    summary: None,
                    copy,
                },
                move || body,
                tokens,
                cx,
            ));
        }
        let upper = sections::upper(parts, upper_most(window), &session_view.pane.upper_scroll);
        let views = page
            .tab
            .map(|shown| views_bar(page.tabs, shown, tokens, cx));
        let held = if page.text.is_some() || page.read.is_some() {
            Some(super::steps::content(&session_view.pane, tokens, cx))
        } else if !page.calls.is_empty() {
            Some(calls(page.calls_title, page.calls.clone(), tokens, cx))
        } else {
            None
        };
        let lower = super::steps::notice(&session_view.pane, tokens);
        v_flex()
            .id("pane-page")
            .test_support()
            .flex_1()
            .min_h_0()
            .child(head)
            .children(upper)
            .children(views)
            .children(held)
            .children(lower)
            .into_any_element()
    }
}

/// The most the sections over what a step or a page holds take: half the
/// window's height, so what it holds keeps the other half.
pub(super) fn upper_most(window: &Window) -> f32 {
    f32::from(window.viewport_size().height) / 2.
}
