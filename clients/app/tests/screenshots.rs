//! Renders the window headlessly (macOS, Metal) with a scripted turn, dark
//! and light, and writes the PNGs to `target/screenshots/` for review. It
//! also asserts that the frame renders and that the window's parts are
//! there. Skipped on other platforms. Comparing each render with a
//! reference, board by board (`app.md` §11), is #463's.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

#[cfg(target_os = "macos")]
#[path = "screenshots/live.rs"]
mod live;

#[cfg(target_os = "macos")]
mod macos {
    use super::live;
    use std::path::PathBuf;

    use agent::{AgentEvent, ToolLabel};
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{px, size, AppContext as _, HeadlessAppContext};
    use lulu_app::facts::Facts;
    use lulu_app::sessions::SessionRow;
    use lulu_app::views::Workspace;

    fn context() -> HeadlessAppContext {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            std::sync::Arc::new(lulu_app::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            lulu_app::theme::install(cx).unwrap();
        });
        cx
    }

    fn out_dir() -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn text(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    /// One turn as the agent streams it: a step, the answer in pieces, the
    /// totals, the save, idle.
    fn scripted_turn() -> Vec<AgentEvent> {
        vec![
            AgentEvent::ContextUsage {
                used_tokens: 13_800,
                window_tokens: 32_768,
            },
            AgentEvent::ToolStart {
                name: "read".to_string(),
                label: ToolLabel {
                    verb: "Read".to_string(),
                    target: agent::model::LabelTarget::Path("clients/app/src/bridge.rs".to_string()),
                },
                args: serde_json::json!({}),
                call_id: "call-1".to_string(),
            },
            AgentEvent::ToolEnd {
                call_id: "call-1".to_string(),
                result: "{\"ok\":true}".to_string(),
            },
            text("The bridge runs the agent on a **tokio runtime** of its own threads. "),
            text("A call is handed over as a future, and the window awaits a oneshot:\n\n"),
            text("```rust\nlet sent = link.bridge.run(async move { op_tx.send(op).await });\n```\n\n"),
            // Inline code in a wrapped paragraph: gpui-base 0.6.1 draws the word
            // before each span on a line of its own (see the PR of #451).
            text("Events come back over a `futures` channel and nothing touches an `Entity` here, which keeps the window free of the runtime and the runtime free of the window, so a long line wraps.\n\n"),
            text("- events come back over a `futures` channel\n- nothing touches an `Entity`\n"),
            AgentEvent::Done {
                input_tokens: 13_800,
                output_tokens: 412,
            },
            AgentEvent::TurnIdle,
        ]
    }

    fn capture(name: &str, dark: bool) {
        let mut cx = context();
        if !dark {
            cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
        }
        let model: agent::ModelRef = "omlx:qwen3-coder-30b".parse().unwrap();
        let facts = Facts::new(agent::Config::default(), Some(model));
        let mut workspace_entity = None;
        let handle = cx
            .open_window(
                size(px(lulu_app::WINDOW_SIZE.0), px(lulu_app::WINDOW_SIZE.1)),
                |window, cx| {
                    let workspace = cx.new(|cx| {
                        let mut ws = Workspace::new(
                            None,
                            None,
                            facts,
                            PathBuf::from("/Users/you/lulu-coding-agent"),
                            window,
                            cx,
                        );
                        ws.set_sessions(
                            vec![
                                SessionRow {
                                    id: "s-2".to_string(),
                                    title: "how does the bridge hand calls over?".to_string(),
                                    when: "just now".to_string(),
                                },
                                SessionRow {
                                    id: "s-1".to_string(),
                                    title: "map the shell card code".to_string(),
                                    when: "yesterday".to_string(),
                                },
                            ],
                            Some("s-2".to_string()),
                        );
                        ws.begin_turn("how does the bridge hand calls over?", cx);
                        ws.apply_events(scripted_turn(), cx);
                        ws
                    });
                    workspace_entity = Some(workspace.clone());
                    cx.new(|cx| Root::new(workspace, window, cx))
                },
            )
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            for part in [
                "workspace",
                "sidebar",
                "transcript",
                "composer",
                "send",
                "tray",
                "meter",
            ] {
                assert!(window.try_find(part).is_some(), "{part} is drawn");
            }
            assert!(
                window.try_find(("turn", 0usize)).is_some(),
                "the turn is drawn"
            );
            assert!(
                window.try_find(("session", 0usize)).is_some(),
                "a session row"
            );
        })
        .unwrap();
        let workspace = workspace_entity.unwrap();
        cx.update(|cx| {
            let ws = workspace.read(cx);
            assert!(!ws.conversation.running, "the scripted turn ended");
            assert_eq!(ws.facts.percent(), Some(42));
        });
        let image = cx
            .capture_screenshot(handle.into())
            .expect("Metal rendering");
        let path = out_dir().join(format!("{name}.png"));
        image.save(&path).unwrap();
        eprintln!("wrote {}", path.display());
    }

    pub(crate) fn run() {
        capture("app-turn-dark", true);
        capture("app-turn-light", false);
        live::turn(context(), out_dir());
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    macos::run();
    #[cfg(not(target_os = "macos"))]
    eprintln!("screenshots: skipped; no headless renderer on this platform");
}
