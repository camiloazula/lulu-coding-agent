//! The sidebar (`app.md` §7): 260 px of `sunk` running to the window's top
//! edge, the window controls in its top row, then this workspace as a group
//! and its sessions under it, read-only. The current session carries the
//! `accent` bar.

use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use agent::commands::Builtin;

use super::keycap::keycap;
use super::Workspace;
use crate::keymap::{self, Act, Do};
use crate::theme::{tokens, Tokens};

/// The sidebar's width.
pub(super) const WIDTH: f32 = 260.;

/// One row: the state icon or none, the title, and when it was last used or
/// what it is doing.
struct Row {
    title: String,
    when: String,
    current: bool,
    running: bool,
}

pub(super) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let t = *tokens(cx);
    let mut rows: Vec<Row> = ws
        .sessions
        .iter()
        .map(|row| {
            let current = ws.current.as_deref() == Some(row.id.as_str());
            Row {
                title: row.title.clone(),
                when: row.when.clone(),
                current,
                running: current && ws.conversation.running(),
            }
        })
        .collect();
    // The conversation in front is a row from the first message on, saved
    // or not yet.
    if !rows.iter().any(|row| row.current) {
        let title = ws
            .conversation
            .turns()
            .first()
            .and_then(|turn| turn.message)
            .map_or_else(|| "New session".to_string(), first_line);
        rows.insert(
            0,
            Row {
                title,
                when: String::new(),
                current: true,
                running: ws.conversation.running(),
            },
        );
    }
    v_flex()
        .id("sidebar")
        .test_support()
        .w(px(WIDTH))
        .h_full()
        .flex_none()
        .bg(t.sunk)
        .border_r_1()
        .border_color(t.line)
        // The window controls sit in the sidebar's top row; the row moves
        // the window.
        .child(TitleBar::new().bg(t.sunk).border_b_0())
        .child(
            h_flex()
                .px(px(16.))
                .pt(px(8.))
                .pb(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.hint)
                .child(ws.workspace_name().to_uppercase()),
        )
        .child(
            v_flex()
                .id("sessions")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .gap(px(2.))
                .children(rows.into_iter().enumerate().map(|(at, row)| {
                    let when: SharedString = if row.running {
                        "running".into()
                    } else {
                        row.when.into()
                    };
                    h_flex()
                        .id(("session", at))
                        .test_support()
                        .h(px(30.))
                        .pr(px(8.))
                        .gap(px(8.))
                        .rounded(px(4.))
                        // The current row is `raised` alone (§5: no glyph for focus).
                        .when(row.current, |el| el.bg(t.raised))
                        .child(
                            div()
                                .w(px(3.))
                                .h(px(16.))
                                .rounded(px(2.))
                                .bg(if row.current { t.accent } else { t.clear() }),
                        )
                        .child(div().w(px(14.)).flex_none().children(row.running.then(|| {
                            Icon::new(IconName::LoaderCircle)
                                .small()
                                .text_color(t.accent)
                        })))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(if row.current { t.text } else { t.muted })
                                .child(row.title),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(t.hint)
                                .child(when),
                        )
                })),
        )
        .child(nav(&t, cx))
}

/// The foot of the sidebar (§7): Open workspace…, Settings, Skills, Help,
/// each with its key where it has one. A click asks for what the key and
/// the menu bar ask for.
fn nav(t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    let items = [
        (Act::OpenWorkspace.name(), Act::OpenWorkspace),
        ("Settings".to_string(), Act::Command(Builtin::Settings)),
        ("Skills".to_string(), Act::Command(Builtin::Skills)),
        ("Help".to_string(), Act::Command(Builtin::Keys)),
    ];
    v_flex()
        .id("sidebar-nav")
        .test_support()
        .flex_none()
        .px(px(8.))
        .py(px(8.))
        .gap(px(2.))
        .border_t_1()
        .border_color(t.line)
        .children(items.into_iter().enumerate().map(|(at, (name, act))| {
            h_flex()
                .id(("nav", at))
                .test_support()
                .h(px(28.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(4.))
                .text_size(px(13.))
                .text_color(t.muted)
                .cursor_pointer()
                .hover(|item| item.bg(t.raised).text_color(t.text))
                .child(div().flex_1().child(name))
                .children(keymap::for_act(act).map(|binding| keycap(binding.label(), t, false)))
                .on_click(cx.listener(move |_, _, window, cx| {
                    window.dispatch_action(Box::new(Do(act)), cx);
                }))
        }))
}

/// The first line of `text`, as a row shows it.
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}
