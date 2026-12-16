//! The overlays of `app.md` §9.12, headless: the model popover with its
//! lists, the meter's card and the `@` list over the composer, each inside the window, over the sidebar
//! and the strip, at the window's sizes and at one shorter than the app allows, where the cap
//! bites and the list is what scrolls; with the review pane open beside the
//! conversation; and the lightbox of an attached image, which fits its image.
use crate::Settle as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, HeadlessAppContext, SharedString, Window};
use lulu_app::views::Tab;

use super::composer::{list, loaded, png, settle};
use super::files::picker_window;

/// The room an overlay leaves around its panel.
const MARGIN: f32 = 24.;

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    // The window's minimum, a roomy one, and one shorter than the app
    // allows: the cap must hold wherever the window ends up.
    for (width, height, pane) in [
        (1440., 900., false),
        (1100., 640., false),
        (1100., 420., false),
        (1440., 900., true),
    ] {
        overlays_stay_in_the_window(context(), (width, height), pane);
    }
    the_palette_takes_the_place_of_a_popover(context());
    the_lightbox_stays_in_the_window(context());
}

/// `part` is inside the window less a margin and centred on it both ways,
/// the sidebar and the strip under its scrim: where every overlay sits at the
/// window's sizes, whichever view draws it.
fn placed(window: &Window, part: &'static str, height: f32, what: &str) {
    let panel = window.find(part).bounds();
    let width = window.viewport_size().width.as_f32();
    let (top, bottom) = (panel.origin.y.as_f32(), panel.bottom().as_f32());
    assert!(top >= MARGIN - 0.5, "{what}: top");
    assert!(bottom <= height - MARGIN + 0.5, "{what}: bottom");
    let (left, right) = (panel.origin.x.as_f32(), panel.right().as_f32());
    assert!(left >= MARGIN - 0.5, "{what}: left");
    assert!(right <= width - MARGIN + 0.5, "{what}: right");
    assert!(
        (f32::midpoint(left, right) - width / 2.).abs() <= 1.,
        "{what} is centred across the window"
    );
    assert!(
        (f32::midpoint(top, bottom) - height / 2.).abs() <= 1.,
        "{what} is centred down the window"
    );
}

/// The lightbox of a 1200 × 900 image, opened with the review pane open in
/// the 1100 × 420 window, the shortest the test uses. Under 1280 px the pane
/// replaces the transcript, and the lightbox sits over it and the sidebar.
/// The image is larger than the room, so it is drawn smaller: the panel stays
/// inside the window and centred on it; the image fills the room's
/// height and keeps its proportion; the panel is the image and its padding;
/// and the title names the image's own size.
fn the_lightbox_stays_in_the_window(mut cx: HeadlessAppContext) {
    let (width, height) = (1100., 420.);
    let (handle, session_view) = picker_window(&mut cx, true);
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("big.png");
    std::fs::write(
        &shot,
        png(1200, 900, |x, y| {
            [(x * 255 / 1200) as u8, 90, (y * 255 / 900) as u8]
        }),
    )
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.resize(size(px(width), px(height)));
        window.bounds_changed(cx);
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(Tab::Changes, window, cx);
            session_view.attach_paths(std::slice::from_ref(&shot), window, cx);
        });
        window.render_frame(cx);
        window.click("attached-1", cx);
    })
    .unwrap();
    settle(&mut cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        placed(window, "lightbox", height, "the lightbox at 1100 × 420");
        let title = window.find("lightbox-title");
        assert!(
            title
                .value()
                .is_some_and(|facts| facts.contains("1200×900")),
            "the title names the image's own size"
        );
        // The title row is `TITLE_H` tall (`lightbox.rs`).
        assert!((title.bounds().size.height.as_f32() - 41.).abs() <= 0.5);
        // The window's height, less the margins, the title row, the picture
        // box's padding (12 px down each side) and the border.
        let room_h = height - 2. * 24. - 41. - 2. * 12. - 2.;
        let image = window.find("lightbox-image").bounds();
        let (image_width, image_height) = (image.size.width.as_f32(), image.size.height.as_f32());
        assert!(
            (image_height - room_h).abs() <= 1.,
            "the image fills the room's height: {image_height} of {room_h}"
        );
        assert!(
            image_width < 1200. && (image_width / image_height - 1200. / 900.).abs() < 0.01,
            "the image is scaled down and keeps its proportion"
        );
        let panel = window.find("lightbox").bounds().size.width.as_f32();
        assert!(panel < 960. + 30., "the panel is not the old 960 px cap");
        // The panel is the image and its padding (14 px each side) and border.
        assert!(
            (panel - (image_width + 30.)).abs() <= 1.,
            "the panel hugs the image: {panel} for {image_width}"
        );
    })
    .unwrap();
}

/// One surface at a time: `⌘K` over the open model menu closes it, and
/// dismissing the palette does not bring the menu back; a
/// press on the palette's scrim where the tray's fact is closes the palette
/// and goes no further, so it does not open that fact's popover.
fn the_palette_takes_the_place_of_a_popover(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, _) = picker_window(&mut cx, true);
    let has = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.settle();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let key = |cx: &mut HeadlessAppContext, keys: &'static str| {
        cx.update_window(handle, |_, window, cx| window.press(keys, cx))
            .unwrap();
    };
    cx.update_window(handle, |_, window, cx| window.click("fact-model", cx))
        .unwrap();
    assert!(has(&mut cx, "popover"));
    key(&mut cx, "cmd-k");
    assert!(has(&mut cx, "palette-scrim"), "the palette");
    assert!(!has(&mut cx, "popover"), "the menu gave way");
    key(&mut cx, "escape");
    assert!(!has(&mut cx, "palette-overlay"), "esc closed the palette");
    assert!(!has(&mut cx, "popover"), "the popover did not come back");
    // The scrim blocks the fact under it.
    key(&mut cx, "cmd-k");
    assert!(has(&mut cx, "palette-overlay"));
    cx.update_window(handle, |_, window, cx| window.click("fact-model", cx))
        .unwrap();
    assert!(
        !has(&mut cx, "palette-overlay"),
        "a press outside closed it"
    );
    assert!(
        !has(&mut cx, "popover"),
        "and the fact under the scrim was not pressed"
    );
}

/// The models of the provider in use: more than the list shows.
fn many() -> Vec<String> {
    (0..40).map(|at| format!("model-{at:02}")).collect()
}

fn overlays_stay_in_the_window(
    mut cx: HeadlessAppContext,
    (width, height): (f32, f32),
    pane: bool,
) {
    let (handle, session_view) = picker_window(&mut cx, true);
    cx.update_window(handle, |_, window, cx| {
        window.resize(size(px(width), px(height)));
        window.bounds_changed(cx);
        if pane {
            session_view.update(cx, |session_view, cx| {
                session_view.open_pane(Tab::Changes, window, cx);
            });
        }
        window.render_frame(cx);
    })
    .unwrap();
    let what = |part: &str| format!("{part} at {width} × {height}, pane {pane}");

    // `inner` ends below `outer`'s bottom: it does not fit, so it scrolls.
    let clipped = |cx: &mut HeadlessAppContext, outer: &'static str, inner: SharedString| {
        cx.update_window(handle, |_, window, _| {
            let outer = window.find(outer).bounds().bottom().as_f32();
            let inner = window.find(inner).bounds().bottom().as_f32();
            assert!(inner > outer, "the list goes on past its bottom, scrolling");
        })
        .unwrap();
    };
    // The model menu, the provider in use listing more models than it shows:
    // it hangs over its fact, inside the window, and its list scrolls.
    cx.update_window(handle, |_, window, cx| window.click("fact-model", cx))
        .unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            let names = many();
            let models: Vec<&str> = names.iter().map(String::as_str).collect();
            session_view.show_model_lists(
                vec![
                    loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
                    loaded("openai", &models),
                    list(
                        "groq",
                        agent::model_ops::ModelListState::Error("no key".into()),
                    ),
                ],
                cx,
            );
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let menu = window.find("popover").bounds();
        let fact = window.find("fact-model").bounds();
        let what = what("the model menu");
        assert!(menu.origin.y.as_f32() >= MARGIN - 0.5, "{what}: top");
        assert!(menu.bottom() <= fact.top(), "{what}: over its fact");
        assert!(
            menu.right().as_f32() <= window.viewport_size().width.as_f32(),
            "{what}: right"
        );
    })
    .unwrap();
    clipped(
        &mut cx,
        "popover-list",
        SharedString::from("popover-row-model:openai:model-39"),
    );
    cx.update_window(handle, |_, window, cx| window.press("escape", cx))
        .unwrap();

    // The meter's card hangs over (or under) the meter, inside the window; `esc` closes it.
    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        // Twice: the card hangs from where the meter was last drawn, which
        // after the window's resize is where the first frame puts it.
        window.render_frame(cx);
        window.render_frame(cx);
        let card = window.find("meter-card").bounds();
        // Inside the window, over the meter or under it: the composer is in
        // the middle of the column (§9.16), and in a window this short neither
        // side has the room for the whole card, so it is placed where the
        // window's edge leaves it (`anchored`'s own fit).
        assert!(
            card.left().as_f32() >= 0.
                && card.top().as_f32() >= 0.
                && card.bottom().as_f32() <= window.viewport_size().height.as_f32(),
            "the card: inside the window"
        );
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("meter-card").is_none(),
            "esc closes the card"
        );
    })
    .unwrap();

    // The `@` list: over (or under) the composer and inside the window, a short
    // window leaving it less room.
    cx.update_window(handle, |_, window, cx| {
        window.input("where is the picker drawn? @", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let list = window.find("files").bounds();
        let composer = window.find("composer").bounds();
        let what = what("the @ list");
        assert!(list.top().as_f32() >= 0., "{what}: inside the window");
        assert!(
            list.bottom().as_f32() <= window.viewport_size().height.as_f32(),
            "{what}: inside the window"
        );
        // The composer is in the middle of the column (the welcome, §9.16): the
        // list rises over it, or, where there is more room under it, drops
        // under it. It never covers the composer.
        assert!(
            list.bottom() <= composer.top() || list.top() >= composer.bottom(),
            "{what}: over or under the composer"
        );
    })
    .unwrap();
}
