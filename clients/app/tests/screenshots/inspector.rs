//! The Context inspector board (`app.md` §11, §9.19), headless: the meter
//! pressed at 82% on a 32k window, the popover on the right with its stacked
//! bar, the legend, what compacting would free and the three ways on. A
//! scripted session stands in for the agent's report; the live chain
//! (`live.rs`) checks the real agent's report against the same words and that
//! Compact now compacts. Each render goes to `target/screenshots/`.

use std::path::{Path, PathBuf};

use agent::capabilities_core::budget::{ShedEstimate, WindowPlan};
use agent::capabilities_core::CompactionEstimate;
use agent::{ContextBreakdown, ContextDetail, ContextSegment};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext};
use lulu_app::facts::Facts;
use lulu_app::inspector::{Inspector, Part};
use lulu_app::sessions::SessionRow;
use lulu_app::views::Workspace;

/// The scripted session: a 32k window at 82%, 14 turns, 24 tool results of
/// which 7 are shed already, 11 turns that compacting would fold.
fn scripted() -> ContextBreakdown {
    let segment = |label: &str, tokens: usize| ContextSegment {
        label: label.to_string(),
        tokens,
    };
    ContextBreakdown {
        window_tokens: 32_768,
        used_tokens: 26_900,
        segments: vec![
            segment("Carried history", 23_700),
            segment("Tool schemas", 700),
            segment("System prompt", 2_500),
        ],
        plan: WindowPlan::new(32_768),
        detail: ContextDetail {
            workspace_tokens: 1_900,
            tool_output_tokens: 10_900,
            turns: 14,
            shed: ShedEstimate {
                results: 24,
                shed: 7,
                sheddable: 14,
                freed_tokens: 6_100,
            },
            compaction: Some(CompactionEstimate {
                folded_messages: 42,
                folded_turns: 11,
                folded_tokens: 20_200,
                summary_tokens: 1_200,
            }),
        },
    }
}

fn window(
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
                        id: "s-1".to_string(),
                        title: "Shell card says esc skip".to_string(),
                        when: "now".to_string(),
                    }],
                    Some("s-1".to_string()),
                );
                ws
            });
            entity = Some(workspace.clone());
            cx.new(|cx| Root::new(workspace, window, cx))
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
        for row in 0..5_usize {
            assert!(
                window
                    .try_find(gpui_kit::SharedString::from(format!("inspector-row-{row}")))
                    .is_some(),
                "legend row {row}"
            );
        }
        // The reply room is the track's own, so the bar draws four pieces.
        for piece in 0..4_usize {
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
                .try_find(gpui_kit::SharedString::from("inspector-bar-4"))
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
        assert_eq!(
            shown
                .segments
                .iter()
                .find(|segment| segment.part == Part::ToolOutput)
                .and_then(|segment| segment.note.as_deref()),
            Some("7 results shed already")
        );
        assert!(shown.remedies.can_compact && shown.remedies.can_shed);
    });
    save(&mut cx, handle, out, name);

    // The meter again, or `esc`, takes it away; the composer has the keyboard.
    cx.update_window(handle, |_, window, cx| {
        window.click("meter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("inspector").is_none(),
            "the meter closes it"
        );
    })
    .unwrap();
}

fn save(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, out: &Path, name: &str) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx.capture_screenshot(handle).expect("Metal rendering");
    let path = out.join(format!("{name}.png"));
    image.save(&path).unwrap();
    eprintln!("wrote {}", path.display());
}

/// Engine and limits… shows `/model`'s read-only rows under the legend, and
/// `/context` (the one dispatcher) opens the inspector from the composer.
pub(crate) fn limits_and_command(mut cx: HeadlessAppContext, out: &Path) {
    let (handle, ws) = window(&mut cx, board_facts(), true);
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
    save(&mut cx, handle, out, "app-context-limits");
    // `esc` closes it.
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("inspector").is_none(), "esc closes it");
    })
    .unwrap();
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
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            assert!(started.elapsed() < DEADLINE, "timed out waiting for {what}");
        }
    };
    // The first turn is a long one, so folding it frees room.
    let long = "A long question about the bridge. ".repeat(120);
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
        let turns = at + 3;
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
    cx.update(|cx| {
        let shown = ws.read(cx).inspector_shown().expect("shown").clone();
        assert_eq!(
            shown,
            Inspector::of(&before),
            "the inspector shows the figures of the agent's /context report"
        );
        assert!(shown.remedies.can_compact, "{shown:?}");
        assert_eq!(
            ws.read(cx).facts.percent().map(|p| p as usize),
            (before.window_tokens > 0).then(|| before.used_tokens * 100 / before.window_tokens),
            "and the meter is the same figure"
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
        after
            .segments
            .iter()
            .find(|s| s.label == "Carried history")
            .unwrap()
            .tokens
            < before
                .segments
                .iter()
                .find(|s| s.label == "Carried history")
                .unwrap()
                .tokens,
        "the carried conversation is smaller"
    );
}
