//! The commit dialog (`app.md` §14): a message and the changed files, each
//! checked, over a scrim. Commit runs `git add` and `git commit` on exactly
//! the files checked through the shell backend (`review::commit_command`);
//! the transcript shows it as a `Run` step. The one dialog the design allows
//! beside the platform's own (§12).
//!
//! The message is a plain field. A draft from the aside agent would cost a
//! model call with the diff in it for every dialog opened; it stays a
//! suggestion for later (`docs/backlog.md`).

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, BoxShadow, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _,
};

use super::widgets::{button, Look};
use crate::keymap::{self, Act};
use crate::theme::{mono, tokens};
use crate::views::keycap::keycap;
use crate::views::Workspace;

/// The dialog's width.
const WIDTH: f32 = 520.;

/// The dialog's state.
pub(super) struct Commit {
    pub message: Entity<TextareaState>,
    /// Every changed file, and whether it goes in the commit.
    pub files: Vec<(String, bool)>,
    /// Why the last Commit did not go.
    pub error: Option<String>,
}

/// The dialog over a scrim, while it is open.
pub(in crate::views) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let commit = ws.pane.commit.as_ref()?;
    let t = *tokens(cx);
    let chosen = commit.files.iter().filter(|(_, checked)| *checked).count();
    let title = format!("Commit {chosen} file{}", if chosen == 1 { "" } else { "s" });
    let files = commit
        .files
        .iter()
        .enumerate()
        .map(|(ix, (path, checked))| {
            let checked = *checked;
            h_flex()
                .id(("commit-file", ix))
                .test_support()
                .aria_label(path.clone())
                .aria_expanded(checked)
                .items_center()
                .gap(px(10.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(4.))
                .cursor_pointer()
                .font_family(mono(cx))
                .text_size(px(12.5))
                .hover(move |row| row.bg(t.raised))
                .on_click(cx.listener(move |ws, _, _, cx| ws.toggle_commit_file(ix, cx)))
                .child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if checked { t.accent } else { t.hint })
                        .when(checked, |boxed| boxed.bg(t.accent))
                        .when(checked, |boxed| {
                            boxed.child(Icon::new(IconName::Check).size(px(10.)).text_color(t.bg))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if checked { t.text } else { t.muted })
                        .child(path.clone()),
                )
        });
    let commit_key = keymap::for_act(Act::Commit).map_or_else(String::new, keymap::Binding::label);
    let card = v_flex()
        .id("commit-dialog")
        .test_support()
        .w(px(WIDTH))
        .max_h(px(620.))
        .bg(t.surface)
        .border_1()
        .border_color(t.hint)
        .rounded(px(10.))
        .shadow(vec![BoxShadow {
            color: t.shadow(),
            offset: point(px(0.), px(20.)),
            blur_radius: px(60.),
            spread_radius: px(0.),
            inset: false,
        }])
        .overflow_hidden()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_action(cx.listener(|ws, _: &Escape, window, cx| ws.close_pane_top(window, cx)))
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(t.line)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            v_flex()
                .gap(px(12.))
                .p(px(16.))
                .child(Textarea::new(&commit.message))
                .child(
                    v_flex()
                        .id("commit-files")
                        .test_support()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .children(files),
                )
                .children(commit.error.as_ref().map(|why| {
                    div()
                        .id("commit-error")
                        .test_support()
                        .text_color(t.err)
                        .child(why.clone())
                })),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(t.line)
                .child(
                    h_flex()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(t.hint)
                        .child(keycap(commit_key, &t, false))
                        .child("commit"),
                )
                .child(div().flex_1())
                .child(button(
                    "commit-cancel",
                    "Cancel",
                    Look::Plain,
                    true,
                    &t,
                    cx.listener(|ws, _, window, cx| ws.close_pane_top(window, cx)),
                ))
                .child(button(
                    "commit-go",
                    "Commit",
                    Look::Primary,
                    chosen > 0,
                    &t,
                    cx.listener(|ws, _, _, cx| ws.submit_commit(cx)),
                )),
        );
    Some(
        div()
            .id("commit-scrim")
            .test_support()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.scrim)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, window, cx| ws.close_pane_top(window, cx)),
            )
            .child(card)
            .into_any_element(),
    )
}
