//! The image lightbox (`app.md` §9.1, §9.12): a press on an attached image's
//! card opens the image whole in an overlay, centred in the window on the
//! one shell every overlay shares. Its title row says what the image is (the
//! attachment's name, then the format, the size once decoded and the weight,
//! as the pane's picture row says them). The image is decoded at full size
//! through the shared cache, off the window's thread, and the panel is as
//! large as the image is, or as large as the room the window leaves when the
//! image is larger than that. `esc`, a press on the scrim and `⌘W` close it,
//! and the composer's text takes the keyboard back. It is an `Option` on the
//! workspace, opened and closed by its methods: one overlay at a time, with
//! the keyboard while it is open.

use gpui_kit::component::h_flex;
use gpui_kit::{
    div, img, px, AnyElement, Context, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, TestSupportExt as _, Window,
};

use super::composer::popover::{overlay, shell, PanelAnchor, MARGIN};
use super::SessionView;
use crate::composer_draft::Attached;
use crate::keymap::KeyName;
use crate::pictures::{CachedPicture, Picture, PictureSize};
use crate::theme::{self, tokens, Type as _};

/// The narrowest panel: the title row's least width. It is wider than a
/// small image, so a small image sits centred in it.
const MIN_WIDTH: f32 = 320.;
/// The picture box's padding across, on each side.
const PAD_X: f32 = 14.;
/// The picture box's padding down, on each side.
const PAD_Y: f32 = 12.;
/// The title row's height: its `Ui` text, centred, and the rule under it.
const TITLE_H: f32 = 41.;

/// What the lightbox holds while it is open.
pub(super) struct OpenLightbox {
    focus: FocusHandle,
    /// The attachment's name, as its card shows it.
    name: String,
    picture: Picture,
}

impl SessionView {
    /// Whether the lightbox is open.
    #[must_use]
    pub fn lightbox_open(&self) -> bool {
        self.lightbox.is_some()
    }

    /// Open the lightbox on an attached image; it has the keyboard. An `esc`
    /// pressed before it opened does not arm the clear that the next one ends.
    pub(super) fn open_lightbox(
        &mut self,
        attached: &Attached,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popover(window, cx);
        self.close_meter_card(cx);
        self.drop_files(cx);
        self.composer.esc_armed = None;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.lightbox = Some(OpenLightbox {
            focus,
            name: attached.name.clone(),
            picture: attached.picture.clone(),
        });
        cx.notify();
    }

    /// Take the lightbox away and give the composer's text the keyboard back.
    pub(super) fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            self.composer
                .editor
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }
    }

    /// Take it away when something else opens and has the keyboard.
    pub(super) fn close_lightbox_keeping_focus(&mut self, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            cx.notify();
        }
    }
}

/// The lightbox over the session, if it is open.
pub(super) fn render(
    session_view: &SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let open = session_view.lightbox.as_ref()?;
    let tokens = *tokens(cx);
    let slot = session_view
        .transcript
        .pictures()
        .clone()
        .update(cx, |pictures, cx| {
            pictures.show(&open.picture, PictureSize::Full, cx)
        });
    let mut facts = vec![open.name.clone(), open.picture.format()];
    if let CachedPicture::Ready(decoded) = &slot {
        facts.push(format!("{}×{}", decoded.width, decoded.height));
    }
    facts.push(open.picture.size_words());
    let facts = facts.join(" · ");
    let title = h_flex()
        .id("lightbox-title")
        .test_support()
        .aria_label("Image")
        .aria_value(facts.clone())
        .flex_none()
        .h(px(TITLE_H))
        .items_center()
        .gap(px(10.))
        .px(px(14.))
        .border_b_1()
        .border_color(tokens.line)
        .slot(theme::TextRole::Ui, &tokens)
        .child(
            div()
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child("Image"),
        )
        // `w_0`: a long name never widens the panel past its image.
        .child(
            div()
                .flex_1()
                .w_0()
                .min_w_0()
                .truncate()
                .text_color(tokens.hint)
                .child(facts),
        );
    // The room the panel has for the picture box: the window less the
    // margins, the box's padding and the panel's border; and down it, less
    // the title row as well.
    let viewport = window.viewport_size();
    let room_w = viewport.width.as_f32() - 2. * MARGIN - 2. * PAD_X - 2.;
    let room_h = viewport.height.as_f32() - 2. * MARGIN - TITLE_H - 2. * PAD_Y - 2.;
    let shown: AnyElement = match slot {
        CachedPicture::Ready(decoded) => {
            // The bitmap is one point a pixel (`assets`), and it is the cut
            // copy, so its size is what is drawn, not the image's own.
            let bitmap = decoded.image.size(0);
            let (width, height) = (bitmap.width.0 as f32, bitmap.height.0 as f32);
            let scale = fit(width, height, room_w, room_h);
            img(decoded.image)
                .object_fit(ObjectFit::ScaleDown)
                .id("lightbox-image")
                .test_support()
                .w(px(width * scale))
                .h(px(height * scale))
                .into_any_element()
        }
        CachedPicture::Decoding => note("Decoding…".to_string(), tokens.muted, &tokens),
        CachedPicture::Failed(why) => note(
            format!("This image can't be shown: {why}"),
            tokens.err,
            &tokens,
        ),
    };
    let picture = div()
        .id("lightbox-picture")
        .test_support()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink(1.)
        .min_h_0()
        .min_w_0()
        .px(px(PAD_X))
        .py(px(PAD_Y))
        .child(shown);
    let panel = shell("lightbox", MIN_WIDTH, &tokens)
        .test_support()
        .aria_label("Image lightbox")
        // `shell` sets the width; the panel is as wide as its picture, never
        // narrower than the title row needs, and never wider than the room.
        .w_auto()
        .min_w(px(MIN_WIDTH))
        .max_w_full()
        .track_focus(&open.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                if KeyName::Escape.is(&event.keystroke) {
                    session_view.close_lightbox(window, cx);
                    cx.stop_propagation();
                }
            }),
        )
        .child(title)
        .child(picture);
    Some(overlay(
        "lightbox",
        PanelAnchor::Centre,
        panel,
        &tokens,
        window,
        cx.listener(|session_view, _, window, cx| session_view.close_lightbox(window, cx)),
    ))
}

/// The scale that fits a `width`×`height` bitmap in `room_w`×`room_h` points, never
/// above 1: a bitmap is drawn at its own size, not enlarged.
fn fit(width: f32, height: f32, room_w: f32, room_h: f32) -> f32 {
    (room_w / width).min(room_h / height).clamp(0., 1.)
}

/// A line of words in the box, in `colour`.
fn note(words: String, colour: Hsla, tokens: &theme::Tokens) -> AnyElement {
    div()
        .py(px(6.))
        .slot(theme::TextRole::Ui, tokens)
        .text_color(colour)
        .child(words)
        .into_any_element()
}
