//! The context meter's card board (`app.md` §11, §9.19), headless: the
//! reference's figures, 39.1K of a 262K window in its three parts, the meter
//! pressed and the card over it. The ring's fill is read back from the
//! picture, the card's numbers from what it says, and the bar's segments from
//! where they were drawn; then the ways it closes, and `/context`. The live
//! chain (`live.rs`) checks the card against the real agent's report and that
//! `/compact` moves it. Each render goes to `target/screenshots/`.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::{Path, PathBuf};

use agent::{AgentEvent, ContextBreakdown, ContextSplit, HISTORY_SEGMENT};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, Hsla, SharedString,
};
use lulu_app::facts::Facts;
use lulu_app::request_parts::Card;
use lulu_app::sessions::SessionRow;
use lulu_app::theme::Role;
use lulu_app::views::SessionView;

/// The reference's count: 39.1K of a 262K window, 14%.
const SPLIT: ContextSplit = ContextSplit {
    system: 1_400,
    tools: 7_600,
    messages: 30_100,
};
const WINDOW: usize = 262_144;

fn window(
    cx: &mut HeadlessAppContext,
    facts: Facts,
    dark: bool,
) -> (AnyWindowHandle, Entity<SessionView>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut session_view = SessionView::new(
                    None,
                    None,
                    facts,
                    PathBuf::from("/Users/you/lulu-coding-agent"),
                    window,
                    cx,
                );
                session_view.hold_clock_still();
                session_view.set_sessions(
                    vec![SessionRow {
                        tree: None,
                        id: "s-1".to_string(),
                        title: "Shell card says esc skip".to_string(),
                        when: "now".to_string(),
                        age: lulu_app::sessions::Age::Today,
                        at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::days(1),
                        pinned: None,
                    }],
                    Some("s-1".to_string()),
                );
                session_view
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    (handle.into(), entity.unwrap())
}

fn board_facts() -> Facts {
    let config: agent::Config = serde_json::from_value(serde_json::json!({
        "model": {"provider": "openai", "id": "nemotron-3.5-lightning"},
        "providers": {"openai": {"base_url": "http://127.0.0.1:8080/v1"}}
    }))
    .unwrap();
    let model = config.model.clone();
    Facts::new(config, model)
}

fn counted(session_view: &Entity<SessionView>, cx: &mut HeadlessAppContext) {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(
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

/// A press on the meter opens its card over it, with the reference's words
/// and numbers, the bar of the parts and the ring filled to the figure.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, session_view) = window(&mut cx, board_facts(), dark);
    counted(&session_view, &mut cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("meter-card").is_none(), "closed at first");
        window.click("meter", cx);
        window.render_frame(cx);
        assert!(window.try_find("meter-card").is_some(), "a press opens it");
    })
    .unwrap();

    // What it says: the reference's words and counts.
    cx.update(|cx| {
        let card = session_view.read(cx).meter_card();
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
        assert_eq!(
            card,
            Card::of(&session_view.read(cx).facts),
            "the facts' count"
        );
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
            last.right() < bar.right() - px(100.),
            "the rest of the bar is the track"
        );
    })
    .unwrap();

    super::composer::park_pointer(&mut cx, handle);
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
}

/// The ways the card closes, none of which closes the window: a second press
/// on the meter, a press outside it, `esc` and `⌘W`; and `/context` opens it.
pub(crate) fn closing_and_command(mut cx: HeadlessAppContext) {
    // The keys the app binds, so `⌘W` reaches the window's ladder.
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = window(&mut cx, board_facts(), true);
    counted(&session_view, &mut cx);
    let windows = cx.update(|cx| cx.windows().len());
    let open =
        |cx: &mut HeadlessAppContext| cx.update(|cx| session_view.read(cx).meter_card_open());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("meter", cx);
        window.render_frame(cx);
        window.click("meter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx), "a second press on the meter closes it");

    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        window.render_frame(cx);
        window.click("strip", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx), "a press outside closes it");

    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx), "esc closes it");

    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        window.render_frame(cx);
        window.press("cmd-w", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!open(&mut cx), "⌘W closes it");
    assert_eq!(
        cx.update(|cx| cx.windows().len()),
        windows,
        "the window stayed"
    );

    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("/context", window, cx);
        });
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("meter-card").is_some(),
            "/context opens it through the dispatcher"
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

const DEADLINE: std::time::Duration = std::time::Duration::from_mins(1);

/// The real agent's report for `session`.
fn report_of(
    bridge: &lulu_app::bridge::Bridge,
    ops: &tokio::sync::mpsc::Sender<agent::AgentOp>,
    session: &str,
) -> ContextBreakdown {
    let (ops, session) = (ops.clone(), session.to_string());
    bridge
        .block_on_for(DEADLINE, async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            ops.send(agent::AgentOp::ContextReport {
                session_id: session,
                reply,
            })
            .await
            .unwrap();
            answer.await.unwrap()
        })
        .expect("the agent answers")
}

/// Through the whole chain on the real agent: a conversation long enough to
/// fold, the meter pressed, the card showing exactly the parts the agent's
/// `/context` report has, and `/compact` compacting it: the report and the
/// card afterwards are smaller.
pub(crate) fn compact_now(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
    bridge: &lulu_app::bridge::Bridge,
    ops: &tokio::sync::mpsc::Sender<agent::AgentOp>,
) {
    let wait = |cx: &mut HeadlessAppContext,
                what: &str,
                ready: &dyn Fn(&mut HeadlessAppContext) -> bool| {
        let started = std::time::Instant::now();
        while !ready(cx) {
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            assert!(started.elapsed() < DEADLINE, "timed out waiting for {what}");
        }
    };
    // The first turn is a long one, so folding it frees room.
    let long = "A long question about the bridge. ".repeat(120);
    let base = cx.update(|cx| session_view.read(cx).conversation.turns().len());
    for (at, text) in [long.as_str(), "and then?", "and last?"]
        .into_iter()
        .enumerate()
    {
        cx.update_window(handle, |_, window, cx| {
            window.input(text, cx);
            window.render_frame(cx);
            window.click("send", cx);
            window.render_frame(cx);
        })
        .unwrap();
        let turns = base + at + 1;
        wait(cx, "a turn", &|cx| {
            cx.update(|cx| {
                let state = session_view.read(cx);
                !state.conversation.running() && state.conversation.turns().len() == turns
            })
        });
    }
    let session = cx
        .update(|cx| session_view.read(cx).current.clone())
        .expect("a session");

    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("meter-card").is_some(),
            "the meter opens it"
        );
    })
    .unwrap();
    let before = report_of(bridge, ops, &session);
    wait(cx, "the card to read the report", &|cx| {
        cx.update(|cx| {
            let facts = &session_view.read(cx).facts;
            facts.split() == before.split() && facts.used_tokens() == before.used_tokens
        })
    });

    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("/compact", window, cx);
        });
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, "the conversation to be compacted", &|cx| {
        let after = report_of(bridge, ops, &session);
        let shown = cx.update(|cx| session_view.read(cx).facts.split());
        after.used_tokens < before.used_tokens && shown == after.split()
    });
    let after = report_of(bridge, ops, &session);
    assert!(
        after.segment_tokens(HISTORY_SEGMENT) < before.segment_tokens(HISTORY_SEGMENT),
        "the carried conversation is smaller"
    );
    // Leave the composer the keyboard and the card closed for the next step.
    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.composer_takes_keyboard(window, cx);
        });
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
}
