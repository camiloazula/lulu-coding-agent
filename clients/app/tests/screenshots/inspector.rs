//! The Context inspector board (`app.md` §11, §9.19), headless: the meter
//! pressed at 82% on a 32k window, the popover on the right with its stacked
//! bar, the legend, what compacting would free and the three ways on. A
//! scripted session stands in for the agent's report; the live chain
//! (`live.rs`) checks the real agent's report against the same words and that
//! Compact now compacts. Each render goes to `target/screenshots/`.

use crate::Settle as _;
use std::path::{Path, PathBuf};

use agent::capabilities_core::budget::WindowPlan;
use agent::capabilities_core::CompactionEstimate;
use agent::{
    AgentEvent, ContextBreakdown, ContextDetail, ContextSegment, HISTORY_SEGMENT, SYSTEM_SEGMENT,
    TOOLS_SEGMENT,
};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext};
use lulu_app::facts::Facts;
use lulu_app::inspector::Inspector;
use lulu_app::sessions::SessionRow;
use lulu_app::views::Workspace;

/// The scripted session: a 32k window at 82%, 14 turns of which compacting
/// would fold 11.
pub(crate) fn scripted() -> ContextBreakdown {
    let segment = |label: &str, tokens: usize| ContextSegment {
        label: label.to_string(),
        tokens,
    };
    ContextBreakdown {
        window_tokens: 32_768,
        used_tokens: 26_900,
        segments: vec![
            segment(HISTORY_SEGMENT, 22_700),
            segment(TOOLS_SEGMENT, 700),
            segment(SYSTEM_SEGMENT, 3_500),
        ],
        plan: WindowPlan::new(32_768),
        detail: ContextDetail {
            workspace_tokens: 2_900,
            turns: 14,
            compaction: Some(CompactionEstimate {
                folded_messages: 42,
                folded_turns: 11,
                folded_tokens: 20_200,
                summary_tokens: 1_200,
            }),
        },
    }
}

pub(crate) fn window(
    cx: &mut HeadlessAppContext,
    facts: Facts,
    dark: bool,
) -> (gpui_kit::AnyWindowHandle, Entity<Workspace>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut ws = Workspace::new(
                    None,
                    None,
                    facts,
                    PathBuf::from("/Users/you/lulu-coding-agent"),
                    window,
                    cx,
                );
                ws.hold_clock_still();
                ws.set_sessions(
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
                ws
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    (handle.into(), entity.unwrap())
}

pub(crate) fn board_facts() -> Facts {
    let config: agent::Config = serde_json::from_value(serde_json::json!({
        "model": {"provider": "openai", "id": "nemotron-3.5-lightning"},
        "providers": {"openai": {"base_url": "http://127.0.0.1:8080/v1"}}
    }))
    .unwrap();
    let model = config.model.clone();
    Facts::new(config, model)
}

/// The meter pressed: the inspector opens over the composer, the report
/// arrives, and the board shows what the design's board does.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool, name: &str) {
    let (handle, ws) = window(&mut cx, board_facts(), dark);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("inspector").is_none(), "closed at first");
        window.click("meter", cx);
        window.render_frame(cx);
        assert!(window.try_find("inspector").is_some(), "the meter opens it");
    })
    .unwrap();
    // The meter has one writer, the agent's events; the report only reads.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(
                vec![AgentEvent::ContextUsage {
                    used_tokens: 26_900,
                    window_tokens: 32_768,
                    split: scripted().split(),
                }],
                cx,
            );
        });
    });
    let report = scripted();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.show_context_report(&report, cx)));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();

    cx.update_window(handle, |_, window, _| {
        for part in [
            "inspector",
            "inspector-title",
            "inspector-status",
            "inspector-bar",
            "inspector-legend",
            "inspector-paragraph",
            "inspector-foot",
            "inspector-limits-link",
            "tray",
            "meter",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        for row in 0..4_usize {
            assert!(
                window
                    .try_find(gpui_kit::SharedString::from(format!("inspector-row-{row}")))
                    .is_some(),
                "legend row {row}"
            );
        }
        // The reply room is the track's own, so the bar draws three pieces.
        for piece in 0..3_usize {
            assert!(
                window
                    .try_find(gpui_kit::SharedString::from(format!(
                        "inspector-bar-{piece}"
                    )))
                    .is_some(),
                "bar piece {piece}"
            );
        }
        assert!(
            window
                .try_find(gpui_kit::SharedString::from("inspector-bar-3"))
                .is_none(),
            "the reply room is not a piece"
        );
    })
    .unwrap();
    cx.update(|cx| {
        let ws = ws.read(cx);
        let shown = ws.inspector_shown().expect("the report is shown");
        assert_eq!(*shown, Inspector::of(&report), "what the report says");
        // The meter and the title warn together.
        assert_eq!(ws.facts.percent(), Some(82));
        assert!(ws.facts.near_full(), "the meter is past the mark");
        assert!(shown.warn, "and so is the title");
        assert_eq!(shown.status.as_deref(), Some("82% · past the 75% mark"));
        assert!(shown.remedies.can_compact);
    });
    // A report over the saved conversation never moves the meter.
    let mut older = scripted();
    older.used_tokens = 1_000;
    cx.update(|cx| {
        ws.update(cx, |ws, cx| ws.show_context_report(&older, cx));
        assert_eq!(
            ws.read(cx).facts.percent(),
            Some(82),
            "the meter is the events'"
        );
        ws.update(cx, |ws, cx| ws.show_context_report(&report, cx));
    });
    super::composer::park_pointer(&mut cx, handle);
    save(&mut cx, handle, out, name);

    // A press on the scrim, or `esc`, takes it away; the composer has the
    // keyboard. (The panel is centred, so it may cover the meter.)
    cx.update_window(handle, |_, window, cx| {
        // The scrim's middle is under the panel: press its corner.
        window.click_at("inspector-scrim", gpui_kit::point(px(10.), px(10.)), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("inspector").is_none(),
            "a press outside closes it"
        );
    })
    .unwrap();
}

fn save(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, out: &Path, name: &str) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx.capture_screenshot(handle).expect("Metal rendering");
    super::golden::record(&image, out, name);
}

/// Engine and limits… shows `/model`'s read-only rows under the legend, and
/// `/context` (the one dispatcher) opens the inspector from the composer.
pub(crate) fn limits_and_command(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    // The keys the app binds, so `⌘W` reaches the window's ladder.
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = window(&mut cx, board_facts(), dark);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("/context", window, cx);
        });
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("inspector").is_some(),
            "/context opens it through the dispatcher"
        );
    })
    .unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.show_context_report(&scripted(), cx)));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("inspector-limits").is_none());
        window.click("inspector-limits-link", cx);
        window.render_frame(cx);
        assert!(window.try_find("inspector-limits").is_some());
    })
    .unwrap();
    super::composer::park_pointer(&mut cx, handle);
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-context-limits", dark),
    );
    // `⌘W` closes it first, before it would close the window.
    let windows = cx.update(|cx| cx.windows().len());
    cx.update_window(handle, |_, window, cx| {
        window.press("cmd-w", cx);
        window.render_frame(cx);
        assert!(window.try_find("inspector").is_none(), "⌘W closes it");
        window.click("meter", cx);
        window.render_frame(cx);
        assert!(window.try_find("inspector").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("inspector").is_none(), "esc closes it");
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| cx.windows().len()),
        windows,
        "the window stayed"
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
/// fold, the meter pressed, the inspector showing exactly the figures the
/// agent's `/context` report has, and Compact now compacting it (the same
/// `AgentOp::Compact` as `/compact`): the report afterwards is smaller.
pub(crate) fn compact_now(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    ws: &Entity<Workspace>,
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
    let base = cx.update(|cx| ws.read(cx).conversation.turns().len());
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
                let state = ws.read(cx);
                !state.conversation.running() && state.conversation.turns().len() == turns
            })
        });
    }
    let session = cx
        .update(|cx| ws.read(cx).current.clone())
        .expect("a session");

    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, "the report", &|cx| {
        cx.update(|cx| ws.read(cx).inspector_shown().is_some())
    });
    let before = report_of(bridge, ops, &session);
    let meter = cx.update(|cx| ws.read(cx).facts.percent());
    cx.update(|cx| {
        let shown = ws.read(cx).inspector_shown().expect("shown").clone();
        assert_eq!(
            shown,
            Inspector::of(&before),
            "the inspector shows the figures of the agent's /context report"
        );
        assert!(shown.remedies.can_compact, "{shown:?}");
        assert_eq!(
            ws.read(cx).facts.percent(),
            meter,
            "the report leaves the meter to the agent's events"
        );
    });

    cx.update_window(handle, |_, window, cx| {
        window.click("inspector-compact", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, "the conversation to be compacted", &|cx| {
        let after = report_of(bridge, ops, &session);
        let shown = cx.update(|cx| ws.read(cx).inspector_shown().cloned());
        after.used_tokens < before.used_tokens && shown == Some(Inspector::of(&after))
    });
    let after = report_of(bridge, ops, &session);
    assert!(
        after.segment_tokens(HISTORY_SEGMENT) < before.segment_tokens(HISTORY_SEGMENT),
        "the carried conversation is smaller"
    );
}
