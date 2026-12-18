//! The pane, drawn: its tab strip, the toolbar under it and the tab's body,
//! beside the transcript or in its place.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::file::FileShown;
use super::page::PageShown;
use super::steps::StepsShown;
use super::tabs::Around;
use super::{changes, picture, tabs, terminal, StepKey, Tab, WIDTH};
use crate::pictures::{CachedPicture, Picture};
use crate::theme::{tokens, TextRole, Tokens, Type as _};
use crate::views::{transcript, SessionView};

/// What a frame of the pane wrote, and what its draw reads.
pub(in crate::views) struct PaneShown {
    tokens: Tokens,
    /// The counts on the tabs: the stops of the walk, the files changed.
    step_count: usize,
    change_count: usize,
    body: TabShown,
    /// Whether the step shown has a stop before and after it, for the
    /// toolbar's previous and next.
    around: Option<Around>,
}

/// What the tab in front wrote, for its draw.
enum TabShown {
    /// An image in place of a step, as the conversation's pictures gave it.
    Picture(Picture, CachedPicture),
    Terminal,
    Files(FileShown),
    Page(PageShown),
    Steps(StepsShown),
    Changes,
}

impl PaneShown {
    /// The frame's writes, in the order the pane has always made them: the
    /// transcript kept current, the walk read for the tabs' counts, the tab
    /// in front's own writes, the toolbar's field made the first time its
    /// tab draws, and the walk read around the step shown.
    pub(in crate::views) fn of(
        session_view: &mut SessionView,
        window: &mut Window,
        cx: &mut Context<SessionView>,
    ) -> Self {
        transcript::keep_current(session_view, cx);
        let tokens = *tokens(cx);
        let running = session_view.conversation.running_calls();
        let tick = session_view.ticker().tick();
        let on_steps = session_view.pane.tab == Tab::Steps;
        let step_count = session_view.walk().len();
        let change_count = session_view.pane.changes.rows().len();

        let body = if let Some(shown) = session_view.pane.picture.clone().filter(|_| on_steps) {
            let slot = picture::show(session_view, &shown, cx);
            TabShown::Picture(shown, slot)
        } else if session_view.pane.tab == Tab::Terminal {
            TabShown::Terminal
        } else if session_view.pane.tab == Tab::Files {
            TabShown::Files(FileShown::of(session_view, window, &tokens, cx))
        } else if on_steps {
            if let Some(key) = session_view.pane.shown.clone().filter(StepKey::is_page) {
                TabShown::Page(PageShown::of(session_view, &key, &tokens, cx))
            } else {
                TabShown::Steps(StepsShown::of(session_view, running, tick, &tokens, cx))
            }
        } else {
            TabShown::Changes
        };
        if on_steps && !session_view.pane.opened() {
            session_view.pane.ensure_find(window, cx);
        } else if session_view.pane.tab == Tab::Changes {
            session_view.pane.ensure_filter(window, cx);
        } else if !session_view.pane.files.is_empty() {
            session_view.ensure_file_find(window, cx);
        }
        // The stops before and after the step shown, for the toolbar's previous
        // and next: the walk is read here, before the toolbar draws.
        let around = session_view
            .pane
            .shown
            .clone()
            .filter(|_| session_view.pane.tab == Tab::Steps && session_view.pane.picture.is_none())
            .map(|shown| {
                let (before, after) = session_view.neighbours(&shown);
                Around {
                    before: before.is_some(),
                    after: after.is_some(),
                }
            });
        Self {
            tokens,
            step_count,
            change_count,
            body,
            around,
        }
    }

    /// The pane, drawn: `beside` the transcript at 480 px, or in its place.
    pub(in crate::views) fn draw(
        &self,
        session_view: &SessionView,
        window: &Window,
        cx: &mut Context<SessionView>,
        beside: bool,
    ) -> AnyElement {
        let tokens = self.tokens;
        let (step_count, change_count) = (self.step_count, self.change_count);
        let body: AnyElement = match &self.body {
            TabShown::Picture(shown, slot) => picture::tab(shown, slot.clone(), &tokens),
            TabShown::Terminal => terminal::tab(session_view.pane.terminal.as_ref()),
            TabShown::Files(files) => files.draw(session_view, &tokens, cx),
            TabShown::Page(page) => page.draw(session_view, &tokens, window, cx),
            TabShown::Steps(steps) => steps.draw(session_view, &tokens, window, cx),
            TabShown::Changes => changes::tab(session_view, &tokens, cx),
        };
        let toolbar = tabs::toolbar(session_view, self.around, &tokens, cx);

        v_flex()
            .id("pane")
            .test_support()
            .key_context("Pane")
            .track_focus(&session_view.pane.focus)
            .on_key_down(
                cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                    session_view.pane_key(event, window, cx);
                }),
            )
            // A press anywhere in it gives it the keyboard.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|session_view, _, window, cx| {
                    if session_view.pane.changes.commit().is_none() {
                        window.focus(&session_view.pane.focus, cx);
                    }
                }),
            )
            .relative()
            .when(beside, |pane| {
                pane.w(px(
                    session_view.pane_shown_width(window.viewport_size().width.as_f32())
                ))
                .flex_none()
            })
            .when(!beside, |pane| pane.flex_1().min_w_0())
            .h_full()
            .bg(tokens.sunk)
            .when(beside, |pane| pane.border_l_1().border_color(tokens.line))
            .slot(TextRole::Ui, &tokens)
            .children(beside.then(|| {
                // The edge: held and dragged, it sets the pane's width; a double
                // click puts it back to its own, as the sidebar's edge does.
                div()
                    .id("pane-edge")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-3.))
                    .w(px(6.))
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|session_view, _, _, cx| {
                            session_view.pane.edge.hold();
                            cx.stop_propagation();
                        }),
                    )
                    .on_double_click(cx.listener(|session_view, _, _, cx| {
                        session_view.set_pane_width(WIDTH, cx);
                    }))
                    // After `on_double_click`, which is implemented for `Stateful` only.
                    .test_support()
            }))
            .child(tabs::tabs(
                session_view.pane.tab,
                [step_count, change_count, session_view.pane.files.len()],
                session_view.pane_room(window) - if beside { 1. } else { 0. },
                &tokens,
                window,
                cx,
            ))
            .children(toolbar)
            .child(body)
            .into_any_element()
    }
}
