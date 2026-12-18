//! One turn through the whole chain, headless: the real agent booted on the
//! bridge's runtime in a throwaway Lulu home whose `openai` provider is a
//! loopback fake, the window typed into and its send button clicked, and the
//! streamed answer waited for. Then the render goes to
//! `target/screenshots/app-live-turn.png`.
use crate::Settle as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::capabilities_core::SessionMemory;
use agent::turn::Block;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, WindowHandle,
};
use lulu_app::bridge::Bridge;
use lulu_app::fleet::Fleet;
use lulu_app::settings::Saver;
use lulu_app::views::{Env, Link, SessionView, Shell};
use lulu_app::window_state::WindowState;
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// What the fake model answers, in two streamed pieces.
const ANSWER: [&str; 2] = [
    "Hello from the **fake** model: ",
    "the bridge carried this turn.",
];

/// Longest the turn may take before it counts as hung.
pub(crate) const DEADLINE: Duration = Duration::from_mins(1);

/// A loopback OpenAI-compatible server on `runtime`: a model list for a
/// `GET`, and [`ANSWER`] streamed for any chat request. Returns its base URL
/// and the body of every chat request it gets, in order.
fn fake_openai_recording(runtime: &tokio::runtime::Runtime) -> (String, Arc<Mutex<Vec<String>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    runtime.spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let recorded = Arc::clone(&recorded);
            tokio::spawn(async move {
                let Some((head, body)) = read_request(&mut socket).await else {
                    return;
                };
                if !head.starts_with("GET ") {
                    recorded.lock().unwrap().push(body.clone());
                }
                // A turn of the sessions test may be made to take its time, so
                // that two of them overlap.
                let (delay, _) = super::sessions::scripted(&body);
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                let (content_type, body) = if head.starts_with("GET ") {
                    let models =
                        json!({"object": "list", "data": [{"id": "fake", "object": "model"}, {"id": "fake-2", "object": "model"}]});
                    ("application/json", models.to_string())
                } else if let Some(step) = review_step(&body) {
                    ("text/event-stream", super::review::stream(step))
                } else if let (_, Some(custom)) = super::sessions::scripted(&body) {
                    ("text/event-stream", custom)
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
    (base_url, requests)
}

/// What the review test's fake model does for this chat request, if it is
/// that test's: its message asks for the files to be written. The agent
/// wants a file read before it is changed, so the model reads the two it
/// will change, then writes the three, then answers.
fn review_step(body: &str) -> Option<super::review::Step> {
    let request = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    if let Some(step) = super::review::slow_command_step(&messages) {
        return Some(step);
    }
    // The review test's later turns (a slow answer, the slow command) keep its
    // first message in their history, and an old turn's tool results may be
    // shed: they are never the writing step again.
    if body.contains("slow answer") || body.contains("run the slow command") {
        return None;
    }
    let asked = messages.iter().any(|message| {
        message["content"]
            .as_str()
            .is_some_and(|text| text.contains("write the files"))
    });
    let answered = messages
        .iter()
        .filter(|message| message["role"] == "tool")
        .count();
    match (asked, answered) {
        (true, 0) => Some(super::review::Step::Read),
        (true, 2) => Some(super::review::Step::Write),
        _ => None,
    }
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
async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<(String, String)> {
    let mut raw = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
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
            let body = String::from_utf8_lossy(&raw[end + 4..end + 4 + length]).into_owned();
            return Some((head, body));
        }
    }
}

/// This process's Lulu home, chosen the first time anything asks and never
/// again: a process does it once, and a test that needs the home (the live
/// turn, an MCP server the capability reads from the file) shares it. It is a
/// fresh folder of the boards' scratch, never the user's own: `.lulu` in the
/// run's home ([`super::golden::user_home`]), where a user's is, so a board
/// spells its folders as a user sees them (`~/.lulu/skills`).
pub(crate) fn process_home() -> &'static Path {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let home = super::golden::user_home().join(super::golden::LULU_HOME);
        std::fs::remove_dir_all(&home).ok();
        std::fs::create_dir_all(&home).unwrap();
        agent::StorageDirs::set_lulu_home_override(&home).unwrap();
        home
    })
}

/// A Lulu home whose config sends the `openai` provider to `base_url`, in
/// the `manual` permission mode, which asks before a write (a config that
/// names no mode is in `auto`). It still holds an `api_key:` line, which lulu
/// ignores and says so once.
fn home_for(home: &Path, base_url: &str) {
    let config = format!(
        "model: {{provider: openai, id: fake}}\n\
         providers: {{openai: {{base_url: {base_url}, api_key: sk-ignored, models: {{}}}}}}\n\
         capabilities: {{permission: {{enabled: true, configurations: {{mode: manual}}}}}}\n"
    );
    std::fs::write(home.join("config.yaml"), config).unwrap();
}

/// The window of the live turn and what the turn made: what each chapter
/// after it (`then_*`, here and in the files of what they check) is given.
pub(crate) struct LiveWindow<'a> {
    pub cx: &'a mut HeadlessAppContext,
    pub handle: AnyWindowHandle,
    pub shell: Entity<Shell>,
    pub session_view: Entity<SessionView>,
    /// The folder the first session runs in.
    pub workspace: PathBuf,
    pub memory: Arc<dyn SessionMemory>,
    pub bridge: Bridge,
    pub fleet: Fleet,
    pub saver: Arc<Saver>,
    /// Where the window keeps its state between launches.
    pub state_path: PathBuf,
    /// The bodies of the requests the fake server was sent.
    pub requests: Arc<Mutex<Vec<String>>>,
}

pub(crate) fn turn(mut cx: HeadlessAppContext) {
    let server = tokio::runtime::Runtime::new().unwrap();
    let (base_url, requests) = fake_openai_recording(&server);
    let home = process_home();
    let parent = tempfile::tempdir().unwrap();
    // A fixed name: the sidebar's group header shows it in the render.
    let workspace = parent.path().join("lulu-coding-agent");
    std::fs::create_dir(&workspace).unwrap();
    home_for(home, &base_url);
    // The workspace is the folder it runs in.
    std::env::set_current_dir(&workspace).unwrap();

    let bridge = Bridge::new().unwrap();
    let booted = boot_the_agent(&bridge);
    let lulu_app::boot::Booted {
        op_tx,
        events,
        fleet,
        memory,
        workspace: folder,
        folders: _,
        facts,
        saver,
        integrations: _,
        catalog,
        notices,
        telemetry,
    } = booted;
    the_tools_are_described(&catalog);
    let snapshots = op_tx.clone();
    let ops = op_tx.clone();
    let events = bridge.forward(events, |event| event);
    let state_path = home.join(lulu_app::window_state::FILE);
    let env = Env {
        fleet: fleet.clone(),
        bridge: bridge.clone(),
        memory: Arc::clone(&memory),
        saver: Arc::clone(&saver),
        state_path: Some(state_path.clone()),
    };
    let memory_handle = Arc::clone(&memory);
    let kept_saver = Arc::clone(&saver);
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory,
        saver,
    };
    let first = FirstSession {
        events,
        facts,
        folder,
        notices,
    };
    let (handle, session_view, shell) = open_the_window(&mut cx, link, env, first);
    send_the_first_message(&mut cx, handle, &session_view);
    wait_for_the_turn(&mut cx, &session_view, &shell);
    the_turn_and_its_saved_session(&mut cx, handle, &session_view, &shell);
    the_profile_is_the_sessions(&mut cx, &session_view, &bridge, snapshots);

    let mut live = LiveWindow {
        cx: &mut cx,
        handle: handle.into(),
        shell,
        session_view,
        workspace,
        memory: memory_handle,
        bridge: bridge.clone(),
        fleet: fleet.clone(),
        saver: kept_saver,
        state_path,
        requests,
    };
    then_choose_a_model_and_send_a_png(&mut live);
    super::meter::compact_now(live.cx, live.handle, &live.session_view, &live.bridge, &ops);

    super::review::then_review_the_changes(&mut live);
    super::review::then_queue_a_commit_during_a_turn(&mut live);
    super::review::then_queue_a_revert_during_a_turn(&mut live);
    super::review::then_see_a_command_print_before_it_ends(&mut live);

    super::files::then_pick_a_file_and_send(&mut live);

    // The review flows chose `bypass`, which is saved as the default a new
    // agent starts at. The default goes back to `manual` (as if set in
    // Settings), so the second workspace's agent asks before its write, while
    // this session keeps the `bypass` it chose.
    live.saver.change(|cfg| {
        capability_permission::PermissionConfigExt::set_permission_mode(cfg, "manual");
    });

    super::sessions::then_two_workspaces(&mut live);
    super::commands::then_run_them_live(&mut live);

    super::closing::then_close_and_own_config(&mut live);

    bridge
        .block_on_for(DEADLINE, async move { fleet.shutdown().await })
        .expect("the agents stop");
    drop(telemetry);
}

/// Boots the agent on the bridge's runtime, its keys in memory only.
fn boot_the_agent(bridge: &Bridge) -> lulu_app::boot::Booted {
    // Keys in memory only: on macOS the Keychain is not scoped by the home.
    let keys = agent::boot_keys::KeySource::choose(
        Some("memory"),
        agent::config::KeyStore::Keyring,
        "lulu-coding-agent:/app-live-flow".to_string(),
    );
    bridge
        .block_on_for(DEADLINE, lulu_app::boot::boot_with(keys))
        .expect("the agent starts in time, without a panic")
        .unwrap()
}

/// What Help describes comes from the started agent's own tools.
fn the_tools_are_described(catalog: &lulu_app::catalog::Catalog) {
    assert!(
        catalog
            .tools
            .iter()
            .any(|tool| tool.name == "read" && !tool.description.is_empty()),
        "the agent's tools are described: {:?}",
        catalog
            .tools
            .iter()
            .map(|tool| &tool.name)
            .collect::<Vec<_>>()
    );
}

/// What the first session's view is made from.
struct FirstSession {
    events: lulu_app::bridge::Receiver<agent::AgentEvent>,
    facts: lulu_app::facts::Facts,
    folder: PathBuf,
    notices: Vec<String>,
}

/// Opens the window on the first session, its clocks held still.
fn open_the_window(
    cx: &mut HeadlessAppContext,
    link: Link,
    env: Env,
    first: FirstSession,
) -> (WindowHandle<Root>, Entity<SessionView>, Entity<Shell>) {
    let mut entity = None;
    let mut shell_out = None;
    let handle = cx
        .open_window(
            size(px(lulu_app::WINDOW_SIZE.0), px(lulu_app::WINDOW_SIZE.1)),
            |window, cx| {
                let folder_path = first.folder.clone();
                let session_view = cx.new(|cx| {
                    let mut session_view = SessionView::new(
                        Some(link),
                        Some(first.events),
                        first.facts,
                        first.folder,
                        window,
                        cx,
                    );
                    // The footer's time and the sidebar's `when` read the
                    // same on every run.
                    session_view.hold_clock_still();
                    session_view.notices = first.notices;
                    session_view
                });
                entity = Some(session_view.clone());
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(Some(env), WindowState::default(), window, cx);
                    shell.hold_clock_still();
                    shell.adopt_first(session_view, folder_path, window, cx);
                    shell
                });
                shell_out = Some(shell.clone());
                cx.new(|cx| Root::new(shell, window, cx))
            },
        )
        .unwrap();
    (handle, entity.unwrap(), shell_out.unwrap())
}

/// Chooses a profile and sends the first message in the same breath.
fn send_the_first_message(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // A setting chosen in the same breath as the message must land on the
        // session the message runs in (one reservation, shared).
        session_view.update(cx, |session_view, cx| {
            session_view.set_profile(agent::config::Profile::Claude, cx);
        });
        window.input("say hello", cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Waits for the turn to end and its session to be saved.
fn wait_for_the_turn(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    shell: &Entity<Shell>,
) {
    let started = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        let done = cx.update(|cx| {
            let state = session_view.read(cx);
            !state.conversation.running()
                && state.current.is_some()
                && !shell.read(cx).lists().groups()[0].saved.is_empty()
        });
        if done {
            break;
        }
        assert!(started.elapsed() < DEADLINE, "the turn did not end in time");
    }
}

/// The turn as it was streamed, its saved session, and its render.
fn the_turn_and_its_saved_session(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    shell: &Entity<Shell>,
) {
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update(|cx| {
        let state = session_view.read(cx);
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
        let saved = &shell.read(cx).lists().groups()[0].saved;
        assert_eq!(
            saved[0].title, "say hello",
            "the saved session is listed under its first message"
        );
        assert_eq!(state.current.as_deref(), Some(saved[0].id.as_str()));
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
        session_view.update(cx, |state, cx| {
            state.notices.clear();
            cx.notify();
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, &super::golden::out_dir(), "app-live-turn");
}

/// The profile chosen with the first message is its session's.
fn the_profile_is_the_sessions(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    bridge: &Bridge,
    snapshots: tokio::sync::mpsc::Sender<agent::AgentOp>,
) {
    let session = session_view
        .read_with(&*cx, |session_view, _| session_view.current.clone())
        .expect("a session");
    let report = bridge
        .block_on_for(DEADLINE, async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            snapshots
                .send(agent::AgentOp::StatusSnapshot {
                    session_id: session,
                    reply,
                })
                .await
                .unwrap();
            answer.await.unwrap()
        })
        .expect("the agent answers");
    assert!(
        report
            .capabilities
            .iter()
            .any(|row| row.field == "profile" && row.value == "claude"),
        "the profile chosen with the first message is the message's session's: {:?}",
        report.capabilities
    );
}

/// Choosing a model in the popover changes the tray and the next request; a
/// dropped PNG reaches the model as the TUI's `[Image #N]` does: its chip in
/// the words and an image part beside them.
fn then_choose_a_model_and_send_a_png(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let session_view = &live.session_view;
    let workspace = live.workspace.as_path();
    let requests = &live.requests;
    let wait = |cx: &mut HeadlessAppContext,
                what: &str,
                mut ready: Box<dyn FnMut(&mut HeadlessAppContext) -> bool>| {
        let started = Instant::now();
        while !ready(cx) {
            std::thread::sleep(Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            assert!(started.elapsed() < DEADLINE, "timed out waiting for {what}");
        }
    };
    let row = gpui_kit::SharedString::from("popover-row-model:openai:fake-2");
    cx.update_window(handle, |_, window, cx| {
        window.click("fact-model", cx);
        window.render_frame(cx);
    })
    .unwrap();
    // The lists are fetched live from the loopback server.
    wait(
        cx,
        "the model list",
        Box::new({
            let row = row.clone();
            move |cx| {
                cx.update_window(handle, |_, window, _| {
                    window.try_find(row.clone()).is_some()
                })
                .unwrap()
            }
        }),
    );
    cx.update_window(handle, |_, window, cx| {
        window.click(row.clone(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(
        cx,
        "the tray to follow the model",
        Box::new({
            let session_view = session_view.clone();
            move |cx| cx.update(|cx| session_view.read(cx).facts.model() == "fake-2")
        }),
    );

    // A PNG dropped on the composer, then a message sent with it.
    let shot = workspace.join("shot.png");
    std::fs::write(
        &shot,
        super::composer::png(32, 24, |x, y| [x as u8 * 8, y as u8 * 10, 99]),
    )
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.attach_paths(std::slice::from_ref(&shot), window, cx);
        });
        window.render_frame(cx);
        window.input("what is this?", cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(
        cx,
        "the second turn",
        Box::new({
            let session_view = session_view.clone();
            move |cx| {
                cx.update(|cx| {
                    let state = session_view.read(cx);
                    !state.conversation.running() && state.conversation.turns().len() == 2
                })
            }
        }),
    );
    let sent = requests.lock().unwrap().clone();
    let second: serde_json::Value = serde_json::from_str(sent.last().unwrap()).unwrap();
    assert_eq!(
        second["model"], "fake-2",
        "the next request names the chosen model"
    );
    let body = second.to_string();
    assert!(
        body.contains("[Image #1]"),
        "the chip stays in the words: {body}"
    );
    assert!(
        body.contains("data:image/png;base64,"),
        "the image goes beside them as an image part"
    );
    let first: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(
        first["model"], "fake",
        "the first turn ran on the configured model"
    );
}
