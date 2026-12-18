//! The pane's tab strip and the toolbar under it: the four tabs, which give
//! up their counts, their spacing and last their words as the pane narrows,
//! and the controls of the Steps, Changes and Files tabs.

use agent::turn::detail;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::Escape;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::widgets::{self, search_box, Named, ToolState};
use super::{changes, Tab};
use crate::icons::Chrome;
use crate::theme::{space, text_width_in, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// Whether the walk has a stop before and after the step shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Around {
    pub(super) before: bool,
    pub(super) after: bool,
}

/// The controls over the step, between the tabs and the step's row: the
/// search field (always there, like the sessions' one), copy, then the
/// previous and the next stop of the walk (`around`, read before the toolbar
/// draws); `Back to steps` over an image. On the Changes tab: Revert all… and Commit N
/// files…, what is done to every file. An empty tab has nothing to act on.
pub(super) fn toolbar(
    session_view: &SessionView,
    around: Option<Around>,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    if session_view.pane.tab == Tab::Terminal {
        return None;
    }
    if session_view.pane.tab == Tab::Files {
        return file_toolbar(session_view, tokens, cx);
    }
    if session_view.pane.tab == Tab::Changes {
        let buttons = changes::toolbar_buttons(session_view, tokens, cx);
        return (!buttons.is_empty()).then(|| widgets::toolbar(buttons, tokens).into_any_element());
    }
    if session_view.pane.picture.is_some() {
        let back = widgets::tool_with_words(
            "pane-back",
            Chrome::Back,
            "Back to steps",
            tokens,
            cx.listener(|session_view, _, _, cx| {
                session_view.pane.back_to_steps();
                cx.notify();
            }),
        );
        return Some(widgets::toolbar(vec![back], tokens).into_any_element());
    }
    // Whether there is a stop before and after in the walk, and a text to
    // search and copy: a page of the Trace view may hold none.
    let shown = session_view.pane.shown.clone()?;
    let Around { before, after } = around?;
    let text = !shown.is_page() || !session_view.pane.shown_lines().is_empty();
    // The field the sessions' search is (`sidebar::head::search_field`): a search
    // icon and the words in a bordered box; its place among the matches at
    // its end once it holds words. No button opens it: it is always there.
    let field: AnyElement = match session_view.pane.find.as_ref().filter(|_| text) {
        Some(find) => {
            let rows = session_view.pane.shown_lines();
            let found =
                detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
            let holds_words = find.search.query.chars().next().is_some();
            search_box(
                Named {
                    id: "pane-find",
                    place_id: "pane-place",
                    label: "Search in this step",
                },
                &find.input,
                find.search.query.to_string(),
                holds_words.then(|| find.search.place(found.len())),
                tokens,
                cx.listener(|session_view, _: &Escape, window, cx| {
                    session_view.pane.close_find(window, cx);
                }),
            )
        }
        None => div().flex_1().into_any_element(),
    };
    let controls = vec![
        field,
        widgets::tool(
            "pane-copy",
            Chrome::Copy,
            "Copy this step",
            ToolState {
                enabled: text,
                on: false,
            },
            tokens,
            cx.listener(|session_view, _, _, cx| session_view.copy_step(cx)),
        ),
        widgets::tool(
            "pane-previous",
            Chrome::PreviousStep,
            "Previous step",
            ToolState {
                enabled: before,
                on: false,
            },
            tokens,
            cx.listener(|session_view, _, _, cx| session_view.step_by(false, cx)),
        ),
        widgets::tool(
            "pane-next",
            Chrome::NextStep,
            "Next step",
            ToolState {
                enabled: after,
                on: false,
            },
            tokens,
            cx.listener(|session_view, _, _, cx| session_view.step_by(true, cx)),
        ),
    ];
    Some(widgets::toolbar(controls, tokens).into_any_element())
}

/// The Files tab's toolbar, as the Steps tab's: the search field for the
/// file shown, copy it, and the previous and the next file.
fn file_toolbar(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let at = session_view.pane.files.front()?;
    let count = session_view.pane.files.len();
    let field: AnyElement = match session_view.pane.files.find() {
        Some(find) => search_box(
            Named {
                id: "pane-file-find",
                place_id: "pane-file-place",
                label: "Search in this file",
            },
            &find.input,
            find.query.clone(),
            session_view.file_place(cx),
            tokens,
            cx.listener(|session_view, _: &Escape, window, cx| {
                session_view.close_file_find(window, cx);
            }),
        ),
        None => div().flex_1().into_any_element(),
    };
    let controls = vec![
        field,
        widgets::tool(
            "pane-file-copy",
            Chrome::Copy,
            "Copy this file",
            ToolState {
                enabled: session_view.pane_file_editor().is_some(),
                on: false,
            },
            tokens,
            cx.listener(|session_view, _, _, cx| session_view.copy_file(cx)),
        ),
        widgets::tool(
            "pane-file-previous",
            Chrome::PreviousStep,
            "Previous file",
            ToolState {
                enabled: at > 0,
                on: false,
            },
            tokens,
            cx.listener(|session_view, _, window, cx| session_view.file_by(false, window, cx)),
        ),
        widgets::tool(
            "pane-file-next",
            Chrome::NextStep,
            "Next file",
            ToolState {
                enabled: at + 1 < count,
                on: false,
            },
            tokens,
            cx.listener(|session_view, _, window, cx| session_view.file_by(true, window, cx)),
        ),
    ];
    Some(widgets::toolbar(controls, tokens).into_any_element())
}

/// How much of the tab strip is drawn, the first of these that fits the pane
/// ([`TabStripFit::of`]); the strip gives up one thing at a time, the counts first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabStripFit {
    /// Every label with its count, a tab 12 px in from its words at each side
    /// and 2 px between tabs.
    Whole,
    /// The counts dropped: the labels whole, the same spacing.
    NoCounts,
    /// And the spacing tightened: 8 px in from the words at each side, no gap
    /// between tabs.
    Tight,
    /// And, as the labels are still wider than the pane, each cut short with
    /// an ellipsis, by flex: every label gives up a share of its words as
    /// large as its share of the strip's width, so the longest loses the most.
    Shrunk,
}

/// What the strip is made of, in pixels.
impl TabStripFit {
    /// The pane's rule and padding are the caller's: `room` is what the tabs
    /// have. The widest a tab can be is its label in the strong weight, so a
    /// tab made active does not move the others.
    const GAP: f32 = 2.;
    const COUNT_GAP: f32 = 6.;
    /// What a measured width is short of a laid-out one: text is laid out in
    /// whole pixels, and a strip that is a pixel over cuts a label.
    const SLACK: f32 = 2.;

    /// The tab's padding at each side.
    fn pad(self) -> f32 {
        match self {
            Self::Whole | Self::NoCounts => space::MEDIUM,
            Self::Tight | Self::Shrunk => space::SMALL,
        }
    }

    /// The gap between tabs.
    fn gap(self) -> f32 {
        match self {
            Self::Whole | Self::NoCounts => Self::GAP,
            Self::Tight | Self::Shrunk => 0.,
        }
    }

    /// Whether the counts are drawn.
    fn counts(self) -> bool {
        self == Self::Whole
    }

    /// How wide the strip is in this form, `tabs` being each label's width
    /// and its count's, if it has one.
    fn width(self, tabs: &[(f32, Option<f32>)]) -> f32 {
        let tab = |(label, count): &(f32, Option<f32>)| {
            let count = count
                .filter(|_| self.counts())
                .map_or(0., |count| Self::COUNT_GAP + count);
            2. * self.pad() + label + count
        };
        tabs.iter().map(tab).sum::<f32>() + self.gap() * tabs.len().saturating_sub(1) as f32
    }

    /// The form of the strip for `tabs` in `room`: the whole, else with no
    /// counts, else tightened, else shrunk. It depends on the measured widths
    /// and the room alone.
    fn of(tabs: &[(f32, Option<f32>)], room: f32) -> Self {
        [Self::Whole, Self::NoCounts, Self::Tight]
            .into_iter()
            .find(|form| form.width(tabs) + Self::SLACK <= room)
            .unwrap_or(Self::Shrunk)
    }
}

/// The four tabs, three with their counts (`counts`: Steps, Changes, Files),
/// in `room` pixels. They give up, in this order as the room narrows, their
/// counts, their spacing, and last their words ([`TabStripFit`]). The strip's Hide
/// Side Panel closes it.
pub(super) fn tabs(
    current: Tab,
    counts: [usize; 3],
    room: f32,
    tokens: &Tokens,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let tokens = *tokens;
    let [steps, changes, files] = counts;
    let all: [(&'static str, &'static str, Option<usize>, Tab); 4] = [
        ("tab-steps", "Steps", Some(steps), Tab::Steps),
        ("tab-changes", "Changes", Some(changes), Tab::Changes),
        ("tab-files", "Files", Some(files), Tab::Files),
        ("tab-terminal", "Terminal", None, Tab::Terminal),
    ];
    let measured: Vec<(f32, Option<f32>)> = all
        .iter()
        .map(|(_, label, count, _)| {
            let width =
                |text: &str, strong| text_width_in(text, TextRole::Ui, strong, &tokens, window, cx);
            (
                width(label, true),
                count.map(|count| width(&count.to_string(), false)),
            )
        })
        .collect();
    // The room the tabs have is the pane less its padding at each side.
    let form = TabStripFit::of(&measured, room - 2. * space::LARGE);
    let tab = |(id, label, count, which): (&'static str, &'static str, Option<usize>, Tab)| {
        let active = current == which;
        h_flex()
            .id(id)
            .test_support()
            .aria_label(label)
            .aria_expanded(active)
            .when_some(count, |tab, count| tab.aria_value(count.to_string()))
            // Shrinks, its label cut with an ellipsis, only in the last form,
            // when even the labels are wider than the pane.
            .min_w_0()
            .gap(px(TabStripFit::COUNT_GAP))
            .px(px(form.pad()))
            .py(px(space::SMALL))
            .mb(px(-1.))
            .cursor_pointer()
            .border_b_2()
            .border_color(if active { tokens.accent } else { tokens.sunk })
            .slot(TextRole::Ui, &tokens)
            .text_color(if active { tokens.text } else { tokens.muted })
            .emphasis(active)
            .on_click(cx.listener(move |session_view, _, window, cx| match which {
                Tab::Steps => {
                    session_view.pane.back_to_steps();
                    session_view.open_pane(Tab::Steps, window, cx);
                }
                Tab::Changes | Tab::Files | Tab::Terminal => {
                    session_view.open_pane(which, window, cx);
                }
            }))
            .child(div().min_w_0().truncate().child(label))
            .children(count.filter(|_| form.counts()).map(|count| {
                div()
                    .flex_none()
                    .text_color(tokens.hint)
                    .regular()
                    .child(count.to_string())
            }))
    };
    h_flex()
        .id("pane-tabs")
        .flex_none()
        .items_end()
        .gap(px(form.gap()))
        .px(px(space::LARGE))
        .pt(px(space::SMALL))
        .border_b_1()
        .border_color(tokens.line)
        .children(all.map(tab))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps, Changes, Files and Terminal at the largest text size (the `Ui`
    /// slot is 16 px then): the labels in Inter Medium as the font's own
    /// advances give them, the counts of one digit.
    fn narrow_tabs() -> [(f32, Option<f32>); 4] {
        [
            (43.7, Some(9.)),
            (67.9, Some(9.)),
            (35.5, Some(9.)),
            (67., None),
        ]
    }

    #[test]
    fn the_strip_gives_up_its_counts_then_its_spacing_then_its_words() {
        let tabs = narrow_tabs();
        let whole = TabStripFit::Whole.width(&tabs);
        let no_counts = TabStripFit::NoCounts.width(&tabs);
        let tight = TabStripFit::Tight.width(&tabs);
        assert!(whole > no_counts && no_counts > tight);
        assert_eq!(TabStripFit::of(&tabs, 480. - 33.), TabStripFit::Whole);
        assert_eq!(
            TabStripFit::of(&tabs, whole + TabStripFit::SLACK),
            TabStripFit::Whole
        );
        assert_eq!(
            TabStripFit::of(&tabs, whole + TabStripFit::SLACK - 0.5),
            TabStripFit::NoCounts
        );
        assert_eq!(
            TabStripFit::of(&tabs, no_counts + TabStripFit::SLACK),
            TabStripFit::NoCounts
        );
        assert_eq!(
            TabStripFit::of(&tabs, no_counts + TabStripFit::SLACK - 0.5),
            TabStripFit::Tight
        );
        assert_eq!(
            TabStripFit::of(&tabs, tight + TabStripFit::SLACK),
            TabStripFit::Tight
        );
        assert_eq!(
            TabStripFit::of(&tabs, tight + TabStripFit::SLACK - 0.5),
            TabStripFit::Shrunk
        );
        // The labels cut short only when nothing else is left to give.
        assert_eq!(TabStripFit::of(&tabs, 0.), TabStripFit::Shrunk);
    }

    #[test]
    fn the_narrow_pane_at_the_largest_text_keeps_its_four_labels_whole() {
        // 320 px less the rule and the padding at each side.
        let room = 320. - 1. - 2. * space::LARGE;
        assert_eq!(TabStripFit::of(&narrow_tabs(), room), TabStripFit::Tight);
    }
}
