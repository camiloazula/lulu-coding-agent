//! The empty session (`app.md` §9.16): no mark, no version, no tagline, no
//! path. The centre column has its usual layout (`views/mod.rs` builds it for
//! every state): the composer and its tray at the bottom, where they stay
//! when the first message goes. This is the room above them: in the middle,
//! **Pick up**, the last session of the workspace as one chip, and **Or begin
//! with**, up to three things to ask that the workspace suggests as chips,
//! wrapping within 760 px; one click sends them, and the keyboard reaches
//! them with `tab` from the composer.

use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::{
    div, px, AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::Workspace;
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

/// The keyboard's place in the room: the starters' focus and the one lit.
pub(super) struct Room {
    keys: FocusHandle,
    at: usize,
}

impl Room {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            keys: cx.focus_handle(),
            at: 0,
        }
    }

    /// Whether the starters hold the keyboard.
    pub(super) fn focused(&self, window: &Window) -> bool {
        self.keys.is_focused(window)
    }
}

impl Workspace {
    /// How many starters are offered: Pick up, then the three to begin with.
    fn starter_count(&self) -> usize {
        usize::from(self.starters.pick_up.is_some()) + self.starters.begin.len()
    }

    /// `tab` in the composer of an empty session goes to the first starter.
    pub(super) fn enter_starters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if applies(self) && self.starter_count() > 0 {
            self.room.at = 0;
            window.focus(&self.room.keys, cx);
            cx.notify();
        }
    }

    /// The keyboard goes back to the composer.
    pub(super) fn leave_starters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .editor
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// One starter, by its place: Pick up opens the session, a starter sends
    /// its message.
    fn run_starter(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let first = usize::from(self.starters.pick_up.is_some());
        if at < first {
            if let Some(id) = self.starters.pick_up.as_ref().map(|pick| pick.id.clone()) {
                self.open_in_shell(&id, window, cx);
            }
        } else if let Some(prompt) = self
            .starters
            .begin
            .get(at - first)
            .map(|one| one.prompt.clone())
        {
            // The room goes with the first message: the keyboard stays with
            // the composer, which does not move.
            self.leave_starters(window, cx);
            self.start_turn(prompt, cx);
        }
    }

    /// A key while the starters have the keyboard: `↑↓` and `←→` move,
    /// `enter` runs, `esc` returns to the composer. (`tab` is the window's:
    /// it moves the focus on, which from here is back to the composer.)
    pub(super) fn starters_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = &event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let (at, count) = (self.room.at, self.starter_count());
        let key = event.keystroke.key.as_str();
        match key {
            "down" | "right" => self.room.at = (at + 1).min(count.saturating_sub(1)),
            "up" | "left" => self.room.at = at.saturating_sub(1),
            "enter" => self.run_starter(at, window, cx),
            "escape" => self.leave_starters(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// The room of an empty session: Pick up and the starters in the middle of
/// it. The centre column around it, and the composer under it, are the
/// ones every state has (`views/mod.rs`).
pub(super) fn room(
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
    // The chip the keyboard is on, while it holds the keyboard.
    let lit = ws.room.focused(window).then_some(ws.room.at);
    let first = usize::from(pick_up.is_some());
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
                        .key_context("Starters")
                        .track_focus(&ws.room.keys)
                        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
                            ws.starters_key(event, window, cx);
                        }))
                        .items_center()
                        .gap(px(14.))
                        .children(pick_up.map(|pick| {
                            group(
                                "PICK UP",
                                [chip(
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
                                    lit == Some(0),
                                    &t,
                                )
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.run_starter(0, window, cx);
                                }))
                                .into_any_element()],
                                &t,
                            )
                        }))
                        .children((!begin.is_empty()).then(|| {
                            group(
                                "OR BEGIN WITH",
                                begin
                                    .into_iter()
                                    .enumerate()
                                    .map(|(at, one)| {
                                        let place = first + at;
                                        chip(
                                            ("starter", at),
                                            Chrome::Begin.painted(t.accent),
                                            words(&one, &t, cx),
                                            lit == Some(place),
                                            &t,
                                        )
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            ws.run_starter(place, window, cx);
                                        }))
                                        .into_any_element()
                                    })
                                    .collect::<Vec<_>>(),
                                &t,
                            )
                        }))
                })),
        )
}

/// A group of chips under its label, wrapping in the middle of the room.
fn group(
    name: &'static str,
    chips: impl IntoIterator<Item = AnyElement>,
    t: &Tokens,
) -> impl IntoElement {
    v_flex()
        .items_center()
        .max_w_full()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted)
                .child(name),
        )
        .child(
            h_flex()
                .flex_wrap()
                .justify_center()
                .max_w_full()
                .gap(px(8.))
                .children(chips),
        )
}

/// One starter, a chip: content-wide, on `surface` with a `line` border and
/// `raised` under the pointer; the one the keyboard is on has a `hint`
/// border (§4's focus).
fn chip(
    id: impl Into<gpui_kit::ElementId>,
    icon: Icon,
    body: impl IntoElement,
    lit: bool,
    t: &Tokens,
) -> impl gpui_kit::StatefulInteractiveElement + IntoElement {
    let raised = t.raised;
    h_flex()
        .id(id)
        .test_support()
        .aria_selected(lit)
        .max_w_full()
        .gap(px(8.))
        .items_center()
        .px(px(12.))
        .py(px(6.))
        .rounded(px(16.))
        .border_1()
        .border_color(if lit { t.hint } else { t.line })
        .bg(if lit { t.raised } else { t.surface })
        .text_size(px(13.))
        .text_color(t.text)
        .cursor_pointer()
        .hover(move |chip| chip.bg(raised))
        .child(div().flex_none().child(icon))
        .child(div().min_w_0().child(body))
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
