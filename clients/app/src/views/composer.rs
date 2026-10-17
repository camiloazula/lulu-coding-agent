//! The composer (`app.md` §9.1, §7): the text, one to eight rows, with the
//! round send button at its right, which is a square Stop while a turn runs;
//! under a `line` rule, the tray: the TUI's status line on the left (mode,
//! model, reasoning, profile), the meter and `⌘K Commands` on the right.
//! The facts open their popovers in #455; here they only show.

use capability_permission::Mode;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, relative, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::Workspace;
use crate::theme::{mono, tokens, Tokens};

/// The meter's bar (§5): 56 × 6 px.
const METER: (f32, f32) = (56., 6.);

pub(super) fn render(
    ws: &Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let t = *tokens(cx);
    let focused = ws.composer.read(cx).focus_handle(cx).is_focused(window);
    let running = ws.conversation.running();
    let waiting = ws.conversation.waiting.is_some();
    div().px(px(16.)).pb(px(16.)).pt(px(4.)).child(
        v_flex()
            .id("composer")
            .test_support()
            .bg(t.surface)
            .rounded(px(10.))
            .border_1()
            // The one box that has the keyboard draws its border in `hint`.
            .border_color(if focused { t.hint } else { t.line })
            .child(
                h_flex()
                    .items_end()
                    .gap(px(10.))
                    .pl(px(14.))
                    .pr(px(10.))
                    .py(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono(cx))
                            .text_size(px(12.5))
                            .line_height(relative(1.5))
                            .child(
                                Textarea::new(&ws.composer)
                                    .appearance(false)
                                    .bordered(false)
                                    .aria_label("Message"),
                            ),
                    )
                    .child(send_button(&t, running, waiting, cx)),
            )
            .child(div().h(px(1.)).bg(t.line))
            .child(tray(ws, &t, cx)),
    )
}

/// The round `accent` send button with an up arrow; a square Stop while a
/// turn runs; grey under a question (§5).
fn send_button(
    t: &Tokens,
    running: bool,
    waiting: bool,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let (icon, fill, label) = if running {
        (
            Icon::new(gpui_kit::assets::IconName::Square),
            if waiting { t.hint } else { t.accent },
            "Stop",
        )
    } else {
        (Icon::new(IconName::ArrowUp), t.accent, "Send")
    };
    div()
        .id("send")
        .test_support()
        .flex_none()
        .size(px(30.))
        .rounded_full()
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon.small().text_color(t.bg))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
        })
        .on_click(cx.listener(move |ws, _, window, cx| {
            if running {
                ws.stop(cx);
            } else {
                ws.send(window, cx);
            }
        }))
        .into_any_element()
}

/// The tray: the status line's facts on the left, the meter and the
/// commands entry on the right.
fn tray(ws: &Workspace, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    let facts = &ws.facts;
    let mode = facts.mode();
    let (mode_icon, mode_colour) = match mode {
        Mode::Default => (gpui_kit::assets::IconName::ShieldCheck, t.mode_default),
        Mode::Auto => (gpui_kit::assets::IconName::Zap, t.mode_auto),
        Mode::Bypass => (gpui_kit::assets::IconName::ShieldOff, t.mode_bypass),
    };
    let reasoning = facts.reasoning();
    let mut left: Vec<AnyElement> = vec![
        h_flex()
            .id("fact-mode")
            .test_support()
            .gap(px(5.))
            .text_color(mode_colour)
            .child(Icon::new(mode_icon).small())
            .child(mode.as_str())
            .into_any_element(),
        fact("fact-model", facts.model(), t.text, Some(mono(cx))),
    ];
    if !reasoning.is_empty() {
        left.push(fact("fact-reasoning", reasoning, t.muted, None));
    }
    left.push(fact(
        "fact-profile",
        facts.profile().to_string(),
        t.muted,
        None,
    ));
    let separated: Vec<AnyElement> = left
        .into_iter()
        .enumerate()
        .flat_map(|(at, element)| {
            let dot = (at > 0).then(|| div().text_color(t.hint).child("·").into_any_element());
            dot.into_iter().chain(std::iter::once(element))
        })
        .collect();
    let near_full = facts.near_full();
    let fill = if near_full { t.warn } else { t.accent };
    let meter = h_flex()
        .id("meter")
        .test_support()
        .gap(px(6.))
        .child(
            div()
                .w(px(METER.0))
                .h(px(METER.1))
                .rounded(px(3.))
                .bg(t.line)
                .child(
                    div()
                        .h_full()
                        .rounded(px(3.))
                        .w(px(METER.0 * facts.fraction()))
                        .bg(fill),
                ),
        )
        .when_some(facts.percent(), |meter, percent| {
            meter.child(
                div()
                    .text_color(if near_full { t.warn } else { t.muted })
                    .child(format!("{percent}%")),
            )
        });
    h_flex()
        .id("tray")
        .test_support()
        .h(px(34.))
        .px(px(14.))
        .gap(px(8.))
        .text_size(px(12.))
        .child(h_flex().flex_1().min_w_0().gap(px(6.)).children(separated))
        .child(meter)
        .child(div().text_color(t.hint).child("·"))
        .child(
            h_flex()
                .gap(px(4.))
                .text_color(t.hint)
                .child(div().font_weight(FontWeight::BOLD).child("⌘K"))
                .child("Commands"),
        )
}

/// One fact of the tray in its colour.
fn fact(
    id: &'static str,
    words: String,
    colour: gpui_kit::Hsla,
    family: Option<SharedString>,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .flex_none()
        .text_color(colour)
        .when_some(family, gpui_kit::Styled::font_family)
        .child(words)
        .into_any_element()
}
