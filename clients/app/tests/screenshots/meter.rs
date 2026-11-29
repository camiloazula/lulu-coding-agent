//! The context meter's card board (`app.md` §11, §9.21), headless: the
//! reference's figures, 39.1K of a 262K window in its three parts, the
//! pointer on the meter and the card over it. The ring's fill is read back
//! from the picture, the card's numbers from what it says, and the bar's
//! segments from where they were drawn. Each render goes to
//! `target/screenshots/`.

use std::path::Path;

use agent::{AgentEvent, ContextSplit};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, HeadlessAppContext, Hsla, SharedString};
use lulu_app::meter::Card;
use lulu_app::theme::Role;
use lulu_app::views::Workspace;

/// The reference's count: 39.1K of a 262K window, 14%.
const SPLIT: ContextSplit = ContextSplit {
    system: 1_400,
    tools: 7_600,
    messages: 30_100,
};
const WINDOW: usize = 262_144;

fn counted(ws: &Entity<Workspace>, cx: &mut HeadlessAppContext) {
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(
                vec![AgentEvent::ContextUsage {
                    used_tokens: SPLIT.total(),
                    window_tokens: WINDOW,
                    split: SPLIT,
                }],
                cx,
            );
        });
    });
}

/// The pointer on the meter brings up its card; off it, the card goes; a
/// press opens the inspector in its place.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, ws) = super::inspector::window(&mut cx, super::inspector::board_facts(), dark);
    counted(&ws, &mut cx);
    super::composer::park_pointer(&mut cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("meter-card").is_none(), "down at first");
        window.hover("meter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("meter-card").is_some(),
            "the pointer brings it up"
        );
    })
    .unwrap();

    // What it says: the reference's words and counts.
    cx.update(|cx| {
        let card = ws.read(cx).meter_card();
        assert_eq!(card.percent, Some(14));
        assert_eq!(card.used, "~39.1K / 262K");
        let rows: Vec<_> = card
            .parts
            .iter()
            .map(|part| (part.label, part.tokens.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("System prompt", "~1.4K"),
                ("Tool definitions", "~7.6K"),
                ("Messages", "~30.1K"),
            ]
        );
        assert_eq!(card, Card::of(&ws.read(cx).facts), "the facts' count");
    });

    // The card hangs over the meter, its right edge on the meter's; each
    // part is drawn, and the bar's segments are their shares of the window.
    cx.update_window(handle, |_, window, _| {
        let meter = window.find("meter").bounds();
        let card = window.find("meter-card").bounds();
        assert!(card.bottom() <= meter.top(), "over the meter");
        assert!(
            (card.right() - meter.right()).as_f32().abs() < 1.,
            "its right edge on the meter's"
        );
        for part in ["meter-card-percent", "meter-card-used", "meter-card-rows"] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        let bar = window.find("meter-card-bar").bounds();
        for (index, tokens) in [SPLIT.system, SPLIT.tools, SPLIT.messages]
            .into_iter()
            .enumerate()
        {
            assert!(
                window
                    .try_find(SharedString::from(format!("meter-card-row-{index}")))
                    .is_some(),
                "row {index}"
            );
            let segment = window
                .find(SharedString::from(format!("meter-card-bar-{index}")))
                .bounds();
            let want = bar.size.width.as_f32() * tokens as f32 / WINDOW as f32;
            assert!(
                (segment.size.width.as_f32() - want).abs() < 1.,
                "segment {index}: {} wide, want {want}",
                segment.size.width.as_f32()
            );
        }
        let last = window.find("meter-card-bar-2").bounds();
        assert!(
            last.right() < bar.right() - gpui_kit::px(100.),
            "the rest of the bar is the track"
        );
    })
    .unwrap();

    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx.capture_screenshot(handle).expect("Metal rendering");
    ring_is_filled(
        &mut cx,
        handle,
        &image,
        SPLIT.total() as f32 / WINDOW as f32,
    );
    super::golden::record(&image, out, &super::golden::named("app-context-card", dark));

    // Off the meter it goes; a press on the meter opens the inspector, and
    // the card stands aside for it.
    super::composer::park_pointer(&mut cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("meter-card").is_none(),
            "off the meter it goes"
        );
        window.hover("meter", cx);
        window.render_frame(cx);
        assert!(window.try_find("meter-card").is_some());
        window.click("meter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("inspector").is_some(),
            "a press opens the inspector"
        );
        assert!(
            window.try_find("meter-card").is_none(),
            "and the card stands aside"
        );
    })
    .unwrap();
}

/// The ring in the picture: the arc just past twelve o'clock is the meter's
/// colour, the far side of the ring is the track's.
fn ring_is_filled(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    image: &image::RgbaImage,
    fraction: f32,
) {
    let (ring, scale) = cx
        .update_window(handle, |_, window, _| {
            let scale = image.width() as f32 / window.viewport_size().width.as_f32();
            (window.find("meter-ring").bounds(), scale)
        })
        .unwrap();
    let (fill, track) = cx.update(|cx| {
        let t = lulu_app::theme::tokens(cx);
        (t.of(Role::Accent), t.of(Role::Hint))
    });
    let radius = (ring.size.width.as_f32().min(ring.size.height.as_f32())
        - lulu_app::icons::RING_STROKE)
        / 2.;
    let on_arc = |turn: f32| {
        let points = lulu_app::icons::ring_arc(turn, ring.center(), radius);
        let end = *points.last().unwrap();
        let at = image.get_pixel(
            (end.x.as_f32() * scale) as u32,
            (end.y.as_f32() * scale) as u32,
        );
        [at[0], at[1], at[2]]
    };
    let near = |got: [u8; 3], colour: Hsla| {
        let rgb = colour.to_rgb();
        got.iter()
            .zip([rgb.r, rgb.g, rgb.b])
            .map(|(a, b)| (f32::from(*a) - b * 255.).abs())
            .sum::<f32>()
    };
    let filled = on_arc(fraction / 2.);
    assert!(
        near(filled, fill) < near(filled, track),
        "the used arc is the meter's colour: {filled:?}"
    );
    let empty = on_arc(0.5 + fraction / 2.);
    assert!(
        near(empty, track) < near(empty, fill),
        "the rest of the ring is the track: {empty:?}"
    );
}
