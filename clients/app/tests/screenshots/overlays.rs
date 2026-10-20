//! The overlays of `app.md` §9.12, headless: the model popover with its
//! lists, the context inspector with Engine and limits… open and the `@`
//! picker, each centred on the workspace and inside it, under the strip, at
//! the window's sizes and at one shorter than the app allows, where the cap
//! bites and the list is what scrolls; and with the review pane open beside
//! the conversation.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, HeadlessAppContext, SharedString};
use lulu_app::views::Tab;

use super::composer::{list, loaded};
use super::files::picker_window;
use super::inspector::scripted;

/// The room an overlay leaves around its panel, and the strip above it.
const MARGIN: f32 = 24.;
const STRIP: f32 = 34.;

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
}

/// One overlay at a time: `⌘K` over an open popover closes it, so there is
/// one scrim, and dismissing the palette does not bring the popover back; a
/// press on the palette's scrim where the tray's fact is closes the palette
/// and goes no further, so it does not open that fact's popover.
fn the_palette_takes_the_place_of_a_popover(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, _) = picker_window(&mut cx, true);
    let has = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.run_until_parked();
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
    assert!(has(&mut cx, "popover-scrim"));
    key(&mut cx, "cmd-k");
    assert!(has(&mut cx, "palette-scrim"), "the palette");
    assert!(
        !has(&mut cx, "popover-overlay"),
        "the popover gave way: one scrim, not two"
    );
    key(&mut cx, "escape");
    assert!(!has(&mut cx, "palette-overlay"), "esc closed the palette");
    assert!(
        !has(&mut cx, "popover-overlay"),
        "the popover did not come back"
    );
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
        !has(&mut cx, "popover-overlay"),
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
    let (handle, ws) = picker_window(&mut cx, true);
    cx.update_window(handle, |_, window, cx| {
        window.resize(size(px(width), px(height)));
        window.bounds_changed(cx);
        if pane {
            ws.update(cx, |ws, cx| ws.open_pane(Tab::Changes, window, cx));
        }
        window.render_frame(cx);
    })
    .unwrap();
    let what = |part: &str| format!("{part} at {width} × {height}, pane {pane}");

    // Inside the workspace, under the strip, centred on it both ways.
    let inside = |cx: &mut HeadlessAppContext, part: &'static str| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let panel = window.find(part).bounds();
            let room = window.find("workspace").bounds();
            let what = what(part);
            let (top, bottom) = (panel.origin.y.as_f32(), panel.bottom().as_f32());
            assert!(top >= STRIP + MARGIN - 0.5, "{what} is under the strip");
            assert!(
                bottom <= height - MARGIN + 0.5,
                "{what} is inside the window"
            );
            let (left, right) = (panel.origin.x.as_f32(), panel.right().as_f32());
            assert!(
                left >= room.origin.x.as_f32() + MARGIN - 0.5,
                "{what}: left"
            );
            assert!(
                right <= room.right().as_f32() - MARGIN + 0.5,
                "{what}: right"
            );
            let across = f32::midpoint(left, right);
            assert!(
                (across - f32::midpoint(room.origin.x.as_f32(), room.right().as_f32())).abs() <= 1.,
                "{what} is centred across the workspace"
            );
            let middle = f32::midpoint(top, bottom);
            assert!(
                (middle - f32::midpoint(STRIP, height)).abs() <= 1.,
                "{what} is centred down the room"
            );
        })
        .unwrap();
    };
    // `inner` ends below `outer`'s bottom: it does not fit, so it scrolls.
    let clipped = |cx: &mut HeadlessAppContext, outer: &'static str, inner: SharedString| {
        cx.update_window(handle, |_, window, _| {
            let outer = window.find(outer).bounds().bottom().as_f32();
            let inner = window.find(inner).bounds().bottom().as_f32();
            assert!(inner > outer, "the list goes on past its bottom, scrolling");
        })
        .unwrap();
    };
    let short = height < 500.;

    // The model popover, every provider's list loaded.
    cx.update_window(handle, |_, window, cx| window.click("fact-model", cx))
        .unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            let names = many();
            let models: Vec<&str> = names.iter().map(String::as_str).collect();
            ws.show_model_lists(
                vec![
                    loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
                    loaded("openai", &models),
                    list(
                        "groq",
                        agent::model_ops::ModelListState::Error("no key".to_string()),
                    ),
                ],
                cx,
            );
        });
    });
    inside(&mut cx, "popover");
    if short {
        clipped(
            &mut cx,
            "popover-list",
            SharedString::from("popover-row-model:openai:model-39"),
        );
    }
    cx.update_window(handle, |_, window, cx| window.press("escape", cx))
        .unwrap();

    // The inspector, its limits open.
    cx.update_window(handle, |_, window, cx| window.click("meter", cx))
        .unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.show_context_report(&scripted(), cx)));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("inspector-limits-link", cx);
    })
    .unwrap();
    inside(&mut cx, "inspector");
    if short {
        clipped(
            &mut cx,
            "inspector-body",
            SharedString::from("inspector-limits"),
        );
    }
    cx.update_window(handle, |_, window, cx| window.press("escape", cx))
        .unwrap();

    // The picker.
    cx.update_window(handle, |_, window, cx| {
        window.input("where is the picker drawn? @", cx);
    })
    .unwrap();
    inside(&mut cx, "files");
}
