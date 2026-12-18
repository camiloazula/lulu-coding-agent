//! The commit dialog (`app.md` §14): a message and the changed files, each
//! checked, over a scrim. Commit runs `git add` and `git commit` on exactly
//! the files checked through the shell backend (`review::commit_command`);
//! the transcript shows it as a `Run` step. The one dialog the design allows
//! beside the platform's own (§12).
//!
//! The message is a plain field. A draft from the aside agent would cost a
//! model call with the diff in it for every dialog opened, so there is none.

use gpui_kit::component::input::{Escape, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::widgets::{button, ButtonLook};
use crate::icons;
use crate::keymap;
use crate::theme::{mono, tokens, TextRole, Type as _};
use crate::views::composer::popover::{overlay, shell, PanelAnchor};
use crate::views::SessionView;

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
pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let commit = session_view.pane.changes.commit()?;
    let tokens = *tokens(cx);
    let chosen = commit.files.iter().filter(|(_, checked)| *checked).count();
    let title = format!("Commit {chosen} file{}", if chosen == 1 { "" } else { "s" });
    let files = commit
        .files
        .iter()
        .enumerate()
        .map(|(file_index, (path, checked))| {
            let checked = *checked;
            h_flex()
                .id(("commit-file", file_index))
                .test_support()
                .aria_label(path.clone())
                .aria_expanded(checked)
                .items_center()
                .gap(px(10.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(4.))
                .cursor_pointer()
                .code(TextRole::Ui, &tokens, mono(cx))
                .hover(move |row| row.bg(tokens.raised))
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    session_view.toggle_commit_file(file_index, cx);
                }))
                .child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if checked { tokens.accent } else { tokens.hint })
                        .when(checked, |boxed| boxed.bg(tokens.accent))
                        .when(checked, |boxed| boxed.child(icons::tick(tokens.bg))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if checked { tokens.text } else { tokens.muted })
                        .child(path.clone()),
                )
        });
    let card = shell("commit-dialog", WIDTH, &tokens)
        .test_support()
        // Where `⌘⏎` commits, not the message box's own (`keymap::bind`).
        .key_context(keymap::COMMIT)
        .on_action(cx.listener(|session_view, _: &Escape, window, cx| {
            session_view.close_pane_top(window, cx);
        }))
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(tokens.line)
                .strong()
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
                        .text_color(tokens.err)
                        .child(why.clone())
                })),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(tokens.line)
                .child(div().flex_1())
                .child(button(
                    "commit-cancel",
                    "Cancel",
                    ButtonLook::Plain,
                    true,
                    &tokens,
                    cx.listener(|session_view, _, window, cx| {
                        session_view.close_pane_top(window, cx);
                    }),
                ))
                .child(button(
                    "commit-go",
                    "Commit",
                    ButtonLook::Primary,
                    chosen > 0,
                    &tokens,
                    cx.listener(|session_view, _, _, cx| session_view.submit_commit(cx)),
                )),
        );
    Some(overlay(
        "commit",
        PanelAnchor::Centre,
        card,
        &tokens,
        window,
        cx.listener(|session_view, _, window, cx| session_view.close_pane_top(window, cx)),
    ))
}
