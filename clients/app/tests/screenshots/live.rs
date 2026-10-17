//! One turn through the whole chain, headless: the real agent booted on the
//! bridge's runtime in a throwaway Lulu home whose `openai` provider is a
//! loopback fake, the window typed into and its send button clicked, and the
//! streamed answer waited for. Then the render goes to
//! `target/screenshots/app-live-turn.png`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent::turn::Block;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, HeadlessAppContext};
use lulu_app::bridge::Bridge;
use lulu_app::views::{Link, Workspace};
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// What the fake model answers, in two streamed pieces.
const ANSWER: [&str; 2] = [
    "Hello from the **fake** model: ",
    "the bridge carried this turn.",
];

/// Longest the turn may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// A loopback OpenAI-compatible server on `runtime`: a model list for a
/// `GET`, and [`ANSWER`] streamed for any chat request. Returns its base URL.
fn fake_openai(runtime: &tokio::runtime::Runtime) -> String {
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    runtime.spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let Some(head) = read_request(&mut socket).await else {
                    return;
                };
                let (content_type, body) = if head.starts_with("GET ") {
                    let models =
                        json!({"object": "list", "data": [{"id": "fake", "object": "model"}]});
                    ("application/json", models.to_string())
                } else {
                    ("text/event-stream", stream())
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n\
                     connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    base_url
}

/// The answer as server-sent chunks, then the usage and `[DONE]`.
fn stream() -> String {
    let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
        json!({
            "id": "c",
            "object": "chat.completion.chunk",
            "model": "fake",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        })
    };
    let mut end = chunk(json!({}), json!("stop"));
    end["usage"] = json!({"prompt_tokens": 0, "completion_tokens": 12, "total_tokens": 12});
    ANSWER
        .iter()
        .map(|piece| chunk(json!({"content": piece}), json!(null)))
        .chain([end])
        .map(|event| format!("data: {event}\n\n"))
        .chain(["data: [DONE]\n\n".to_string()])
        .collect()
}

/// The request line and headers; the body is read and dropped.
async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<String> {
    let mut raw = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        if raw.len() >= end + 4 + length {
            return Some(head);
        }
    }
}

/// A Lulu home whose config sends the `openai` provider to `base_url`. It
/// still holds an `api_key:` line, which lulu ignores and says so once.
fn home_for(home: &Path, base_url: &str) {
    let config = format!(
        "model: {{provider: openai, id: fake}}\n\
         providers: {{openai: {{base_url: {base_url}, api_key: sk-ignored, models: {{}}}}}}\n"
    );
    std::fs::write(home.join("config.yaml"), config).unwrap();
}

pub(crate) fn turn(mut cx: HeadlessAppContext, out_dir: PathBuf) {
    let server = tokio::runtime::Runtime::new().unwrap();
    let base_url = fake_openai(&server);
    let home = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    // A fixed name: the sidebar's group header shows it in the render.
    let workspace = parent.path().join("lulu-coding-agent");
    std::fs::create_dir(&workspace).unwrap();
    home_for(home.path(), &base_url);
    // The home is chosen once per process, before anything reads a location,
    // as the app's own start does; the workspace is the folder it runs in.
    agent::StorageDirs::set_lulu_home_override(home.path()).unwrap();
    std::env::set_current_dir(&workspace).unwrap();

    let bridge = Bridge::new().unwrap();
    // Keys in memory only: on macOS the Keychain is not scoped by the home.
    let keys = agent::boot_keys::KeySource::from_setting_in(
        Some("memory"),
        "lulu-coding-agent:/app-live-flow".to_string(),
    );
    let booted = bridge
        .block_on_for(DEADLINE, lulu_app::boot::boot_with(keys))
        .expect("the agent starts in time, without a panic")
        .unwrap();
    let lulu_app::boot::Booted {
        op_tx,
        events,
        task,
        memory,
        workspace: folder,
        facts,
        notices,
        telemetry,
    } = booted;
    let events = bridge.forward(events, |event| event);
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory,
    };
    let mut entity = None;
    let handle = cx
        .open_window(
            size(px(lulu_app::WINDOW_SIZE.0), px(lulu_app::WINDOW_SIZE.1)),
            |window, cx| {
                let ws = cx.new(|cx| {
                    let mut ws =
                        Workspace::new(Some(link), Some(events), facts, folder, window, cx);
                    // The footer's time and the sidebar's `when` read the
                    // same on every run.
                    ws.hold_clock_still();
                    ws.notices = notices;
                    ws
                });
                entity = Some(ws.clone());
                cx.new(|cx| Root::new(ws, window, cx))
            },
        )
        .unwrap();
    let ws = entity.unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("say hello", cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();

    let started = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
        let done = cx.update(|cx| {
            let state = ws.read(cx);
            !state.conversation.running() && state.current.is_some() && !state.sessions.is_empty()
        });
        if done {
            break;
        }
        assert!(started.elapsed() < DEADLINE, "the turn did not end in time");
    }
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update(|cx| {
        let state = ws.read(cx);
        let turns = state.conversation.turns();
        let turn = &turns[0];
        assert_eq!(
            turn.message,
            Some("say hello"),
            "the typed message was sent"
        );
        assert!(turn.done, "the turn ended");
        let answer: Vec<&str> = turn
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(answer, [ANSWER.concat()], "the streamed answer, whole");
        assert!(
            turn.blocks
                .iter()
                .any(|block| matches!(block, Block::Stats { .. })),
            "the turn's footer"
        );
        assert_eq!(
            state.sessions[0].title, "say hello",
            "the saved session is listed under its first message"
        );
        assert_eq!(
            state.current.as_deref(),
            Some(state.sessions[0].id.as_str())
        );
        // The start's notices reach the window, as the TUI shows them.
        assert!(
            state
                .notices
                .iter()
                .any(|n| n.contains("`api_key`") && n.contains("is ignored")),
            "{:?}",
            state.notices
        );
    });
    // The notice names the temporary home's path; the render leaves it out,
    // so it reads the same on every run.
    cx.update(|cx| {
        ws.update(cx, |state, cx| {
            state.notices.clear();
            cx.notify();
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let path = out_dir.join("app-live-turn.png");
    image.save(&path).unwrap();
    eprintln!("wrote {}", path.display());

    bridge
        .block_on_for(DEADLINE, lulu_app::boot::shutdown(task))
        .expect("the agent stops");
    drop(telemetry);
}
