//! A session that is not in front, announced in the window (`app.md` §9.11,
//! the Approval board): a card at the top right with the workspace and the
//! session's name, what it asks, and Allow once / Deny / Open session. It is
//! the window's version of the system's notification, which is what the same
//! notice becomes when the window is behind (`notify`); the three answers are
//! the same and so is what they do (`Shell::respond`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, point, px, BoxShadow, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, TestSupportExt as _,
};

use super::shell::Shell;
use super::transcript::pill;
use crate::icons::Glyph;
use crate::notify::{Action, NoticeReason, Notification};
use crate::theme::{tokens, TextRole, Tokens, Type as _};

/// The card's width.
const WIDTH: f32 = 380.;

/// The cards of the sessions that are not in front, newest at the bottom.
pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> Option<impl IntoElement> {
    let tokens = *tokens(cx);
    let notices: Vec<Notification> = shell
        .announcements()
        .toasts()
        .iter()
        .map(|toast| toast.notice.clone())
        .collect();
    if notices.is_empty() {
        return None;
    }
    Some(
        v_flex()
            .id("announcements")
            .test_support()
            .absolute()
            .top(px(52.))
            .right(px(20.))
            .w(px(WIDTH))
            .gap(px(10.))
            .children(notices.into_iter().map(|notice| card(notice, &tokens, cx))),
    )
}

fn card(notice: Notification, tokens: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let asks = matches!(notice.kind, NoticeReason::Question { .. });
    let glyph = if asks { Glyph::Waiting } else { Glyph::Done };
    let paint = glyph.paint(tokens);
    let (session, kind) = (notice.session, notice.kind);
    let shell = cx.entity();
    let buttons = notice.actions().into_iter().map(|action| {
        let shell = shell.clone();
        let button = pill(
            SharedString::from(format!("announce-{session}-{}", action.id())),
            action.label(),
            action == Action::AllowOnce,
            tokens,
            move |_, window, app| {
                shell.update(app, |shell, cx| {
                    shell.respond(session, kind, action, window, cx);
                });
            },
        );
        // Open session sits at the right.
        if action == Action::Open {
            div().ml_auto().child(button)
        } else {
            div().child(button)
        }
    });
    v_flex()
        .id(("announcement", session))
        .test_support()
        .occlude()
        .gap(px(8.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(if asks { tokens.warn } else { tokens.line })
        .bg(tokens.surface)
        .shadow(vec![BoxShadow {
            color: tokens.shadow,
            offset: point(px(0.), px(16.)),
            blur_radius: px(40.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .slot(TextRole::Ui, tokens)
                .strong()
                .text_color(paint)
                .child(glyph.icon(tokens))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(notice.title)),
                ),
        )
        .child(
            div()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.muted)
                .child(SharedString::from(notice.body)),
        )
        .child(h_flex().gap(px(8.)).children(buttons))
}
