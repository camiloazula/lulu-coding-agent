//! The Files tab's frame: the step of a linked line's reveal it writes, and
//! the draw of the row of open files, the file's head and its code.

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::{FileContent, Reveal};
use crate::icons::Chrome;
use crate::theme::{self, space, TextRole, Tokens, Type as _};
use crate::views::pane::empty;
use crate::views::transcript::icon_button;
use crate::views::SessionView;

/// The Files tab's row of open files, a sub-tab each: the file's icon, its
/// name and a close button, its path in the tooltip; the one shown on
/// `surface` with a `line` border. A sub-tab keeps its width: a row longer
/// than the pane scrolls.
fn strip(session_view: &SessionView, tokens: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
    let tokens = *tokens;
    let files = session_view
        .pane
        .files
        .viewers()
        .iter()
        .enumerate()
        .map(|(at, open)| {
            let active = session_view.pane.files.front() == Some(at);
            let name: SharedString = open.name().to_string().into();
            let path: SharedString = open.path.clone().into();
            h_flex()
                .id(("tab-file", at))
                .test_support()
                .aria_label(name.clone())
                .aria_value(path.clone())
                .aria_expanded(active)
                .flex_none()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
                })
                .items_center()
                .gap(px(6.))
                .h(px(space::compact(tokens.size)))
                .pl(px(8.))
                .pr(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(if active { tokens.line } else { tokens.sunk })
                .when(active, |tab| tab.bg(tokens.surface))
                .cursor_pointer()
                .slot(TextRole::Ui, &tokens)
                .text_color(if active { tokens.text } else { tokens.muted })
                .when(!active, |tab| {
                    tab.hover(move |tab| tab.bg(tokens.raised).text_color(tokens.text))
                })
                .on_click(cx.listener(move |session_view, _, window, cx| {
                    session_view.show_file_tab(at, window, cx);
                }))
                .child(Chrome::File.painted(if active { tokens.muted } else { tokens.hint }))
                .child(name)
                .child(icon_button(
                    ("tab-file-close", at),
                    Chrome::Dismiss.icon(),
                    "Close the file",
                    &tokens,
                    cx.listener(move |session_view, _, _, cx| {
                        cx.stop_propagation();
                        session_view.close_file_tab(at, cx);
                    }),
                ))
        });
    h_flex()
        .id("pane-files")
        .test_support()
        .flex_none()
        .overflow_x_scroll()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(4.))
        .border_b_1()
        .border_color(tokens.line)
        .children(files)
        .into_any_element()
}

/// What a frame of the Files tab wrote: one step of bringing the linked line
/// of the file shown into view. Its draw only reads.
pub(in crate::views::pane) struct FileShown;

impl FileShown {
    /// The frame's write: the step of the reveal the file shown waits on, and
    /// the next frame asked for while a step is still to come.
    pub(in crate::views::pane) fn of(
        session_view: &mut SessionView,
        window: &mut Window,
        tokens: &Tokens,
        cx: &mut Context<SessionView>,
    ) -> Self {
        if session_view.pane.files.is_empty() {
            return Self;
        }
        let Some(viewer) = session_view.pane.files.front_file_mut() else {
            return Self;
        };
        if let FileContent::Code { editor, reveal } = &mut viewer.shown {
            if let Some(step) = *reveal {
                *reveal = reveal_step(editor, step, tokens.size, cx);
                if reveal.is_some() {
                    // A notify during a draw asks for no frame: ask for the
                    // next one, in which the editor has caught up.
                    window.request_animation_frame();
                }
            }
        }
        Self
    }

    /// The Files tab: the row of open files, then the file shown: its path as a
    /// breadcrumb with Open in editor, and the code under it.
    pub(in crate::views::pane) fn draw(
        &self,
        session_view: &SessionView,
        tokens: &Tokens,
        cx: &mut Context<SessionView>,
    ) -> AnyElement {
        let tokens = *tokens;
        let mono = theme::mono(cx);
        if session_view.pane.files.is_empty() {
            return empty(
                "No file open yet. A path in the conversation opens here.",
                &tokens,
            );
        }
        let strip = strip(session_view, &tokens, cx);
        let Some(viewer) = session_view.pane.files.front_file() else {
            return strip;
        };
        let there = match &viewer.shown {
            FileContent::Code { .. } => true,
            FileContent::Problem { there, .. } => *there,
        };
        // `clients / app / src / bridge.rs`: the folders `muted`, the name `text`.
        let parts: Vec<&str> = viewer
            .path
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let mut crumbs = Vec::new();
        for (at, part) in parts.iter().enumerate() {
            let last = at + 1 == parts.len();
            if at > 0 {
                crumbs.push(
                    div()
                        .flex_none()
                        .text_color(tokens.hint)
                        .child("/")
                        .into_any_element(),
                );
            }
            crumbs.push(
                div()
                    .when(!last, |crumb| crumb.flex_shrink(1.).min_w_0().truncate())
                    .when(last, gpui_kit::Styled::flex_none)
                    .text_color(if last { tokens.text } else { tokens.muted })
                    .child(SharedString::from((*part).to_string()))
                    .into_any_element(),
            );
        }
        let head = h_flex()
            .id("pane-file-head")
            .test_support()
            .aria_label("File")
            .aria_value(viewer.path.clone())
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(16.))
            .py(px(6.))
            .border_b_1()
            .border_color(tokens.line)
            .slot(TextRole::Ui, &tokens)
            .child(h_flex().flex_1().min_w_0().gap(px(6.)).children(crumbs))
            .when(there, |head| {
                head.child(icon_button(
                    "pane-file-open",
                    Chrome::OpenInEditor.icon(),
                    "Open in editor",
                    &tokens,
                    cx.listener(|session_view, _, _, cx| {
                        cx.stop_propagation();
                        session_view.open_shown_file_in_editor(cx);
                    }),
                ))
            });
        let body: AnyElement = match &viewer.shown {
            FileContent::Problem { why, .. } => div()
                .id("pane-file-state")
                .test_support()
                .aria_value(why.clone())
                .px(px(16.))
                .py(px(16.))
                .text_color(tokens.muted)
                .child(SharedString::from(format!(
                    "This file can't be shown: {why}"
                )))
                .into_any_element(),
            FileContent::Code { editor, .. } => {
                div()
                    .id("pane-file-code")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .bg(tokens.surface)
                    // A press in the code is the editor's (a selection), so the
                    // pane does not take the keyboard back from it.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Editor::new(editor)
                            .readonly(true)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("File")
                            .h_full()
                            .code(TextRole::Ui, &tokens, mono),
                    )
                    .into_any_element()
            }
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(strip)
            .child(head)
            .child(body)
            .into_any_element()
    }
}

/// One step of bringing the linked line into view; the step still to come.
fn reveal_step(
    editor: &Entity<EditorState>,
    step: Reveal,
    size: theme::TextSize,
    cx: &mut Context<SessionView>,
) -> Option<Reveal> {
    editor
        .update(cx, |state, cx| {
            let rows = state.visible_row_range()?.len().max(1);
            Some(match step {
                Reveal::Caret(start) => {
                    // The caret moves without the keyboard: the pane keeps it.
                    state.set_selected_range(start..start, cx);
                    Some(Reveal::Raise)
                }
                Reveal::Raise => {
                    // Scrolled just into view, the line is the last row shown;
                    // not scrolled, it was in view already and stays put.
                    let mut offset = state.scroll_offset();
                    if offset.y < px(0.) {
                        let row = px(TextRole::Ui.line_at(size));
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "a pane shows a few dozen rows"
                        )]
                        let up = row * ((rows - 1 - rows / 3) as f32);
                        offset.y -= up;
                        state.set_scroll_offset(offset, cx);
                    }
                    None
                }
            })
        })
        // Not laid out yet: the same step at the next frame.
        .unwrap_or(Some(step))
}
