//! Times the window's frames while it scrolls, on macOS with Metal and Core
//! Text: a long turn under the conversation and under Trace, the pane open
//! and shut. Prints each case's frame times; checks nothing. Skipped on
//! other platforms. `cargo test -p lulu-app --release --test scroll_bench`.

#![allow(clippy::print_stderr, clippy::unwrap_used, clippy::expect_used)]
#![allow(linker_messages, reason = "ld notes the size of GPUI's unwind table")]

#[cfg(unix)]
mod bench {
    use std::time::{Duration, Instant};

    use agent::capabilities_core::SessionMeta;
    use agent::AgentEvent;
    use gpui_kit::component::Root;
    use gpui_kit::{
        point, px, size, AppContext as _, Entity, HeadlessAppContext, Modifiers, ScrollDelta,
        ScrollWheelEvent, TouchPhase, WindowHandle,
    };
    use lulu_app::facts::Facts;
    use lulu_app::views::{CentreColumn, SessionView, Shell, Tab};

    fn context() -> HeadlessAppContext {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            std::sync::Arc::new(lulu_app::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            lulu_app::theme::install(cx);
        });
        cx.update(|cx| drop(cx.new(|_| ())));
        cx
    }

    fn call(id: &str, path: &str) -> AgentEvent {
        AgentEvent::ToolStart {
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::Path(path.to_string()),
            },
            args: serde_json::json!({ "path": path }),
            call_id: id.to_string(),
        }
    }

    fn ended(id: &str) -> AgentEvent {
        let content = "    let next = resumed_calls()?; // a line of the file read\n".repeat(400);
        AgentEvent::ToolEnd {
            call_id: id.to_string(),
            result: serde_json::json!({ "code": "ok", "data": { "lines": 400, "content": content } })
                .to_string(),
            held: None,
        }
    }

    /// A turn like the recording's: a long thought, nineteen rounds of three
    /// reads, a long answer with headings, lists and code.
    fn turn() -> Vec<AgentEvent> {
        let mut events = vec![AgentEvent::ThinkingDelta {
            data: "Need explain how loop works. We have enough evidence, cite file:line. ".repeat(60),
        }];
        for round in 0..19 {
            events.push(AgentEvent::TextDelta { data: format!("Found the part {round}. ") });
            for at in 0..3 {
                let id = format!("c{round}-{at}");
                events.push(call(&id, &format!("sdk/agent/src/run/file{round}_{at}.rs")));
                events.push(ended(&id));
            }
        }
        let mut answer = String::new();
        for section in 0..12 {
            answer.push_str(&format!(
                "## {section}. Section\n\nEach `iterate` runs `iteration_stages` in order (`sdk/agent/src/run/driver.rs:63-81`), and a long line wraps across the column so that the paragraph is more than one line.\n\n1. **Budget check** - iteration cap (`sdk/agent/src/run/limits.rs:7`).\n2. Request + stream - build the request.\n3. Recovery stages.\n\n```rust\nloop {{\n    next = resumed_calls()?;\n    if next is End {{ break }}\n}}\n```\n\n"
            ));
        }
        events.push(AgentEvent::TextDelta { data: answer });
        events.push(AgentEvent::Done { input_tokens: 100, output_tokens: 10 });
        events.push(AgentEvent::TurnIdle);
        events
    }

    fn rows() -> Vec<lulu_app::sessions::SessionRow> {
        let now = chrono::Utc::now();
        let metas = (0..44)
            .map(|n| SessionMeta {
                id: format!("s-{n}"),
                timestamp: (now - chrono::Duration::minutes(n * 90)).to_rfc3339(),
                model: String::new(),
                cwd: String::new(),
                turns: 1,
                title: Some(format!("investigate any issue with this project {n}")),
                archived: false,
                pinned: None,
            })
            .collect();
        lulu_app::sessions::rows(metas, now, lulu_app::clock::Zone::Utc)
    }

    fn window(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
        let model: agent::ModelRef = "omlx:qwen3-coder-30b".parse().unwrap();
        let facts = Facts::new(agent::Config::default(), Some(model));
        let folder = std::env::current_dir().unwrap();
        let mut made = None;
        let handle = cx
            .open_window(size(px(1624.), px(1000.)), |window, cx| {
                let session = cx.new(|cx| {
                    let mut session_view = SessionView::new(None, None, facts, folder, window, cx);
                    session_view.hold_clock_still();
                    session_view.set_sessions(rows(), Some("s-0".to_string()));
                    session_view
                });
                let shell = Shell::over(session.clone(), window, cx);
                shell.update(cx, |shell, _| shell.hold_clock_still());
                made = Some(session);
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .unwrap();
        (handle, made.unwrap())
    }

    fn settle(cx: &HeadlessAppContext) {
        lulu_app::bridge::settle(|| cx.run_until_parked());
    }

    /// Frames as the app draws them: an event, then a draw of what it made
    /// dirty (no refresh, so cached views stay cached).
    fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, at: (f32, f32), dy: f32) -> Duration {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| {
            let event = ScrollWheelEvent {
                position: point(px(at.0), px(at.1)),
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            };
            window.dispatch_event(gpui_kit::PlatformInput::ScrollWheel(event), cx);
        })
        .unwrap();
        settle(cx);
        let handled = began.elapsed();
        let drawn = cx.update_window(handle.into(), |_, window, cx| {
            let began = Instant::now();
            window.draw(cx).clear(cx);
            began.elapsed()
        })
        .unwrap();
        if std::env::var("BENCH_HANDLE").is_ok() { handled } else { drawn }
    }

    fn case(
        label: &str,
        cx: &mut HeadlessAppContext,
        handle: WindowHandle<Root>,
        session: &Entity<SessionView>,
        at: (f32, f32),
    ) {
        let drawn = cx.update(|cx| session.read(cx).renders());
        let mut times: Vec<Duration> = (0..240)
            .map(|n| frame(cx, handle, at, if (n / 60) % 2 == 0 { -24. } else { 24. }))
            .collect();
        let drawn = cx.update(|cx| session.read(cx).renders()) - drawn;
        times.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        let mean = times.iter().map(|d| ms(*d)).sum::<f64>() / times.len() as f64;
        eprintln!(
            "{label:<28} mean {mean:6.2} ms  p50 {:6.2}  p90 {:6.2}  max {:6.2}  ({drawn} draws of the session)",
            ms(times[times.len() / 2]),
            ms(times[times.len() * 9 / 10]),
            ms(times[times.len() - 1]),
        );
    }

    pub(crate) fn run() {
        let mut cx = context();
        let (handle, session) = window(&mut cx);
        cx.update(|cx| {
            session.update(cx, |s, cx| {
                s.begin_turn("explain how the loop of the agent works", cx);
                s.apply_events(turn(), cx);
            });
        });
        settle(&cx);
        for _ in 0..3 {
            cx.update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
        }
        let over = (700., 500.);
        case("conversation", &mut cx, handle, &session, over);
        cx.update_window(handle.into(), |_, window, cx| {
            session.update(cx, |s, cx| s.open_pane(Tab::Steps, window, cx));
        })
        .unwrap();
        settle(&cx);
        case("conversation, Steps pane", &mut cx, handle, &session, (600., 500.));
        cx.update(|cx| session.update(cx, |s, cx| s.set_view(CentreColumn::Trace, cx)));
        settle(&cx);
        case("Trace, Steps pane", &mut cx, handle, &session, (600., 500.));
        cx.update_window(handle.into(), |_, window, cx| {
            session.update(cx, |s, cx| s.close_pane(window, cx));
        })
        .unwrap();
        settle(&cx);
        case("Trace", &mut cx, handle, &session, over);
    }
}

fn main() {
    #[cfg(unix)]
    bench::run();
    #[cfg(not(target_os = "macos"))]
    eprintln!("scroll_bench: macOS only, skipped");
}
