//! The empty session (`app.md` §9.16): no mark, no version, no tagline, no
//! path. The centre column has its usual layout: the composer and its tray at
//! the bottom, where they stay when the first message goes. Above it, in the
//! middle of the room, **Pick up**, the last session of the workspace as one
//! click, and **Or begin with**, up to three things to ask that the workspace
//! suggests, 760 px wide at most; one click sends them.

use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{composer, Workspace};
use crate::icons::{Chrome, Glyph};
use crate::starters::Starter;
use crate::theme::{mono, tokens, Tokens};

/// How wide the centred stack gets.
pub(super) const WIDTH: f32 = 760.;

/// Whether the session is drawn as the empty one: it has said nothing, nothing
/// runs or waits, and nothing else holds the live area or the side.
pub(super) fn applies(ws: &Workspace) -> bool {
    !ws.conversation.has_turns()
        && !ws.conversation.running()
        && ws.conversation.question.is_none()
        && !ws.pane_open()
        && !ws.transcript.has_cards()
        && ws.queued_messages().is_empty()
}

/// The centre column of an empty session.
pub(super) fn render(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let t = *tokens(cx);
    let notices: Vec<String> = ws.notices.clone();
    let pick_up = ws.starters.pick_up.clone();
    let begin = ws.starters.begin.clone();
    // What the last session is doing or when it was used: the window says,
    // before this session draws (it cannot read the other sessions from here).
    let pick_up_meta = ws.pick_up_meta.clone();
    v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(
            v_flex()
                .id("empty-session")
                .test_support()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .px(px(40.))
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(WIDTH))
                        .gap(px(22.))
                        .children((!notices.is_empty()).then(|| {
                            v_flex()
                                .gap(px(4.))
                                .children(notices.into_iter().map(|text| {
                                    h_flex()
                                        .gap(px(8.))
                                        .text_size(px(13.))
                                        .text_color(t.muted)
                                        .child(Glyph::Notice.icon(&t))
                                        .child(text)
                                }))
                        }))
                        .children((pick_up.is_some() || !begin.is_empty()).then(|| {
                            v_flex()
                                .id("starters")
                                .test_support()
                                .gap(px(6.))
                                .children(pick_up.map(|pick| {
                                    let id = pick.id.clone();
                                    v_flex().gap(px(6.)).child(label("PICK UP", &t)).child(
                                        starter(
                                            "pick-up",
                                            Chrome::Resume.painted(t.accent),
                                            h_flex()
                                                .gap(px(4.))
                                                .min_w_0()
                                                .child("Resume")
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .truncate()
                                                        .child(pick.title),
                                                )
                                                .children(pick_up_meta.map(|meta| {
                                                    div()
                                                        .flex_none()
                                                        .text_color(t.hint)
                                                        .child(format!("· {meta}"))
                                                })),
                                            &t,
                                        )
                                        .on_click(
                                            cx.listener(move |ws, _, window, cx| {
                                                ws.open_in_shell(&id, window, cx);
                                            }),
                                        ),
                                    )
                                }))
                                .children((!begin.is_empty()).then(|| {
                                    v_flex()
                                        .gap(px(6.))
                                        .mt(px(8.))
                                        .child(label("OR BEGIN WITH", &t))
                                        .children(begin.into_iter().enumerate().map(|(at, one)| {
                                            let prompt = one.prompt.clone();
                                            starter(
                                                ("starter", at),
                                                Chrome::Begin.painted(t.accent),
                                                words(&one, &t, cx),
                                                &t,
                                            )
                                            .on_click(
                                                cx.listener(move |ws, _, _, cx| {
                                                    ws.start_turn(prompt.clone(), cx);
                                                }),
                                            )
                                        }))
                                }))
                        })),
                ),
        )
        .child(composer::render(ws, window, cx))
}

/// A group's label: `PICK UP`.
fn label(text: &'static str, t: &Tokens) -> impl IntoElement {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.muted)
        .child(text)
}

/// One starter: a row of 8 px radius on `surface` with a `line` border that
/// goes `hint` under the pointer.
fn starter(
    id: impl Into<gpui_kit::ElementId>,
    icon: Icon,
    body: impl IntoElement,
    t: &Tokens,
) -> impl gpui_kit::StatefulInteractiveElement + IntoElement {
    let (line, hint) = (t.line, t.hint);
    h_flex()
        .id(id)
        .test_support()
        .gap(px(10.))
        .items_center()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(line)
        .bg(t.surface)
        .text_size(px(13.))
        .text_color(t.text)
        .cursor_pointer()
        .hover(move |row| row.border_color(hint))
        .child(div().flex_none().child(icon))
        .child(div().flex_1().min_w_0().child(body))
}

/// A starter's words, with the part set in code in the mono face.
fn words(one: &Starter, t: &Tokens, cx: &Context<Workspace>) -> impl IntoElement {
    let code: Option<SharedString> = one.code.clone().map(Into::into);
    h_flex()
        .gap(px(0.))
        .min_w_0()
        .child(one.before.clone())
        .children(code.map(|code| {
            div()
                .font_family(mono(cx))
                .text_size(px(12.5))
                .text_color(t.text)
                .child(code)
        }))
        .child(one.after.clone())
}
