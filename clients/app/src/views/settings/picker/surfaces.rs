//! The colour picker's surfaces: the panel that hangs from a colour's pill,
//! its saturation and value square and its hue strip, each with its handle,
//! and what follows the pointer across them.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, canvas, deferred, div, point, px, size, Anchor, AnyElement, Bounds, BoxShadow,
    Context, HitboxBehavior, InteractiveElement as _, IntoElement as _, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

use super::{
    OpenPicker, Surface, FOCUSED_GROWTH, GAP, HANDLE, HUE_HANDLE, PADDING, PANEL_HEIGHT,
    PANEL_WIDTH, PILL_GAP, REACH, SIXTH, SQUARE, STRIP,
};
use crate::theme::colour_model::{self, Hsv};
use crate::theme::{Hex, Tokens};
use crate::views::settings::SettingsSheet;

/// Whether the panel hangs under `pill` in a window `view` tall: when it fits
/// there; otherwise above it when it fits there; and when it fits in neither,
/// on the side with more room.
fn hangs_below(pill: Bounds<Pixels>, view: f32) -> bool {
    let below = view - pill.bottom().as_f32();
    let above = pill.top().as_f32();
    let need = PANEL_HEIGHT + PILL_GAP;
    below >= need || (above < need && below >= above)
}

/// The panel: a raised, rounded surface with the square, then the strip. Its
/// right edge is on the pill's, and it hangs 4 px under it, or 4 px over it
/// where the window has no room under (it never covers the pill).
pub(super) fn panel(
    open: &OpenPicker,
    pill: Bounds<Pixels>,
    tokens: &Tokens,
    window: &Window,
    cx: &mut Context<SettingsSheet>,
) -> AnyElement {
    let this = cx.entity().downgrade();
    let which = open.which;
    let body = v_flex()
        .id("colour-picker")
        .test_support()
        .w(px(PANEL_WIDTH))
        .p(px(PADDING))
        .gap(px(GAP))
        .rounded(px(10.))
        .border_1()
        .border_color(tokens.hint)
        .bg(tokens.surface)
        .shadow(vec![BoxShadow {
            color: tokens.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .child(square(open, window, &this, cx))
        .child(strip(open, window, &this, cx))
        .on_mouse_down_out(
            cx.listener(move |settings, event: &MouseDownEvent, window, cx| {
                // A press on a dot is the dot's: it closes this picker or moves
                // it, and a press elsewhere closing it first would only have
                // the dot's click open it again. A press on this colour's own
                // pill is its box's (the colour is typed there, and the handles
                // follow it).
                let at = event.position;
                if !settings.appearance.on_a_dot(at) && !settings.appearance.on_its_pill(which, at)
                {
                    settings.close_picker(window, cx);
                }
            }),
        );
    let (anchor, at) = if hangs_below(pill, window.viewport_size().height.as_f32()) {
        (
            Anchor::TopRight,
            point(pill.right(), pill.bottom() + px(PILL_GAP)),
        )
    } else {
        (
            Anchor::BottomRight,
            point(pill.right(), pill.top() - px(PILL_GAP)),
        )
    };
    // The side is chosen here, from the pill and the window, so the panel
    // never flips over the pill it hangs from; it only snaps into the window.
    deferred(
        anchored()
            .anchor(anchor)
            .position(at)
            .snap_to_window()
            .child(body),
    )
    .with_priority(1)
    .into_any_element()
}

/// The saturation and value square at the picker's hue, its handle where the
/// colour is.
fn square(
    open: &OpenPicker,
    window: &Window,
    this: &WeakEntity<SettingsSheet>,
    cx: &mut Context<SettingsSheet>,
) -> AnyElement {
    let shown = open.shown();
    let Hsv {
        hue,
        saturation,
        value,
    } = shown;
    let [under, over] = colour_model::square(hue);
    let size = HANDLE
        + if open.square.is_focused(window) {
            FOCUSED_GROWTH
        } else {
            0.
        };
    let colour = shown.hex();
    div()
        .id("colour-picker-square")
        .test_support()
        .relative()
        .flex_none()
        .w(px(SQUARE.0))
        .h(px(SQUARE.1))
        .track_focus(&open.square)
        .tab_stop(true)
        .on_key_down(cx.listener(|settings, event: &KeyDownEvent, window, cx| {
            settings.picker_key(Surface::Square, event, window, cx);
        }))
        .on_key_up(cx.listener(|settings, _: &KeyUpEvent, window, cx| {
            settings.picker_key_up(window, cx);
        }))
        .role(Role::Slider)
        .aria_label("Saturation and brightness")
        .aria_value(format!(
            "Saturation {}%, brightness {}%",
            percent(saturation),
            percent(value)
        ))
        .child(div().absolute().size_full().rounded(px(6.)).bg(under))
        .child(div().absolute().size_full().rounded(px(6.)).bg(over))
        .child(tracker(Surface::Square, this))
        .child(
            div()
                .id("colour-picker-ring")
                .test_support()
                .absolute()
                .left(px(saturation * SQUARE.0 - size / 2.))
                .top(px((1. - value) * SQUARE.1 - size / 2.))
                .size(px(size))
                .rounded_full()
                .border_2()
                .border_color(colour_model::ring(colour))
                .bg(colour.colour()),
        )
        .into_any_element()
}

/// The hue strip, its handle at the picker's hue, filled with that hue.
fn strip(
    open: &OpenPicker,
    window: &Window,
    this: &WeakEntity<SettingsSheet>,
    cx: &mut Context<SettingsSheet>,
) -> AnyElement {
    let hue = open.hsv.hue;
    let size = HUE_HANDLE
        + if open.hue.is_focused(window) {
            FOCUSED_GROWTH
        } else {
            0.
        };
    let pure = colour_model::pure(hue);
    h_flex()
        .id("colour-picker-hue")
        .test_support()
        .relative()
        .flex_none()
        .w(px(STRIP.0))
        .h(px(STRIP.1))
        .track_focus(&open.hue)
        .tab_stop(true)
        .on_key_down(cx.listener(|settings, event: &KeyDownEvent, window, cx| {
            settings.picker_key(Surface::Hue, event, window, cx);
        }))
        .on_key_up(cx.listener(|settings, _: &KeyUpEvent, window, cx| {
            settings.picker_key_up(window, cx);
        }))
        .role(Role::Slider)
        .aria_label("Hue")
        .aria_value(format!("{}°", (hue * 360.).round()))
        .children(
            colour_model::strip()
                .into_iter()
                .enumerate()
                .map(|(at, paint)| {
                    div()
                        .flex_none()
                        .w(px(SIXTH))
                        .h_full()
                        .bg(paint)
                        .when(at == 0, |ramp| ramp.rounded_l(px(STRIP.1 / 2.)))
                        .when(at == 5, |ramp| ramp.rounded_r(px(STRIP.1 / 2.)))
                }),
        )
        .child(tracker(Surface::Hue, this))
        .child(
            div()
                .id("colour-picker-hue-handle")
                .test_support()
                .absolute()
                .left(px(hue * STRIP.0 - size / 2.))
                .top(px((STRIP.1 - size) / 2.))
                .size(px(size))
                .rounded_full()
                .border_2()
                .border_color(colour_model::ring(Hex::of(pure)))
                .bg(pure),
        )
        .into_any_element()
}

/// A part from 0 to 1 as a whole percent.
fn percent(part: f32) -> u32 {
    (part * 100.).round() as u32
}

/// Where the pointer is on `bounds`, from 0 to 1 across and down it: outside
/// it, below 0 or above 1.
fn place(at: Point<Pixels>, bounds: Bounds<Pixels>) -> (f32, f32) {
    (
        (at.x - bounds.origin.x).as_f32() / bounds.size.width.as_f32(),
        (at.y - bounds.origin.y).as_f32() / bounds.size.height.as_f32(),
    )
}

/// Where a press lands on `surface`, whose bounds are `bounds`: [`REACH`]
/// beyond each edge, except the edge towards the other surface, where it stops
/// half way across the gap between them, so that a press is the surface's that
/// it is nearer to and the two never share one.
fn reach(surface: Surface, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let (over, under) = match surface {
        Surface::Square => (REACH, GAP / 2.),
        Surface::Hue => (GAP / 2., REACH),
    };
    Bounds {
        origin: point(bounds.origin.x - px(REACH), bounds.origin.y - px(over)),
        size: size(
            bounds.size.width + px(2. * REACH),
            bounds.size.height + px(over + under),
        ),
    }
}

/// What hears the pointer for `surface`: a canvas as big as it, which makes a
/// hitbox [`reach`] larger for a press to land on, and listens to the window
/// for the rest of a drag, which goes on outside the surface and outside the
/// panel. The listeners are always there and a drag that is not this surface's
/// is ignored at the other end, so a press and a release that come before the
/// next frame are not lost.
fn tracker(
    surface: Surface,
    this: &WeakEntity<SettingsSheet>,
) -> gpui_kit::Canvas<gpui_kit::Hitbox> {
    let this = this.clone();
    canvas(
        move |bounds, window, _| {
            window.insert_hitbox(reach(surface, bounds), HitboxBehavior::Normal)
        },
        move |bounds, hitbox, window, _| {
            let down = this.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase.bubble()
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered_at(event.position, window)
                {
                    let at = place(event.position, bounds);
                    down.update(cx, |settings, cx| {
                        settings.picker_press(surface, at, window, cx);
                    })
                    .ok();
                    // The other surface's reach may overlap this one's.
                    cx.stop_propagation();
                }
            });
            let moved = this.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    let at = place(event.position, bounds);
                    moved
                        .update(cx, |settings, cx| {
                            settings.picker_drag(surface, event.pressed_button, at, window, cx);
                        })
                        .ok();
                }
            });
            let up = this;
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.bubble() && event.button == MouseButton::Left {
                    let at = place(event.position, bounds);
                    up.update(cx, |settings, cx| {
                        settings.picker_release(surface, at, window, cx);
                    })
                    .ok();
                }
            });
        },
    )
    .absolute()
    .size_full()
}
