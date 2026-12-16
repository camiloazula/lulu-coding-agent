//! The scripted turns and sessions the boards and the flows are drawn from.

use super::*;

fn search_end(id: &str, count: u64) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({"code": "ok", "data": {"count": count}}).to_string(),
        held: None,
    }
}

pub(crate) fn run_failed(id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({
            "code": "error",
            "data": {"exit": 101},
            "error": "exit 101\ntest result: FAILED. 29 passed; 1 failed"
        })
        .to_string(),
        held: None,
    }
}

/// A short turn: a request that thought and answered.
pub(crate) fn short_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(600),
        Beat::Events(vec![thought("The reducer folds events into blocks.")]),
        wait(1_200),
        Beat::Events(vec![text(
            "The turn reducer folds the agent's events into the blocks every frontend draws.",
        )]),
        wait(900),
        Beat::Events(vec![answered(1, 9_800, 142, 7_000, 600)]),
        Beat::Events(done(9_800, 142)),
    ]
}

/// A request whose reply made three calls side by side, the third waiting
/// on you before it ran, and the request that read their results.
fn fan_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(400),
        Beat::Events(vec![thought(
            "Three places at once: the card, the words, the docs.",
        )]),
        wait(1_500),
        Beat::Events(vec![called(1, 12_400, 96, 9_000, 420)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            search("b", "leave out"),
            run("c", "rg -n 'leave out' docs"),
        ]),
        wait(30),
        Beat::Events(vec![read_end("a", 212)]),
        wait(10),
        Beat::Events(vec![search_end("b", 4)]),
        // The run is asked about once the others are back: a call that ends
        // takes the window's question away (`Conversation::apply`).
        Beat::Events(vec![asks_to_run(7, "c", "rg -n 'leave out' docs")]),
        wait(3_100),
    ]
}

/// The rest of [`fan_turn`] once the run is allowed.
fn fan_turn_after() -> Vec<Beat> {
    vec![
        wait(40),
        Beat::Events(vec![crate::boards::run_end("c")]),
        Beat::Events(vec![request(2)]),
        wait(900),
        Beat::Events(vec![text(
            "It is in tui/shell.rs, line 41, and in the keys sheet of tui.md.",
        )]),
        wait(500),
        Beat::Events(vec![answered(2, 13_100, 148, 12_000, 380)]),
        Beat::Events(done(25_500, 244)),
    ]
}

/// Play [`fan_turn`], allow the run, play the rest: in a window `width`
/// wide, on the Trace view.
pub(super) fn fan_session(
    cx: &mut HeadlessAppContext,
    width: f32,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    fan_sized(cx, width, 900.)
}

/// [`fan_session`], `height` tall: as tall as its turn, so its top and its
/// end both show.
pub(super) fn fan_sized(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    let (handle, session_view) = trace_sized(
        cx,
        width,
        height,
        "find where the shell card says leave out",
        fan_turn(),
    );
    // The question card is under the plane, as under the transcript, and is
    // answered there.
    assert!(has(cx, handle, "question"), "the card under the plane");
    assert!(has(cx, handle, "trace-plane"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("choice", 0usize), cx);
    })
    .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(
            session_view.conversation.question.is_none(),
            "answered from the card"
        );
        assert_eq!(
            session_view.view(),
            CentreColumn::Trace,
            "and still on the trace"
        );
    });
    play(cx, handle, &session_view, fan_turn_after());
    render(cx, handle);
    (handle, session_view)
}

/// A crowded turn: six reads folded into one card, long titles, a slow hook
/// aside its row, and a run that failed.
pub(super) fn crowded_turn() -> Vec<Beat> {
    let mut beats = vec![
        Beat::Events(vec![request(1)]),
        wait(700),
        Beat::Events(vec![text(
            "I will read every file that says the words, then change the card, the sheet and the docs together so they agree.",
        )]),
        wait(1_100),
        Beat::Events(vec![called(1, 18_200, 310, 12_000, 700)]),
    ];
    let files = [
        "clients/cli/src/tui/shell.rs",
        "clients/cli/src/tui/keys_row.rs",
        "clients/cli/src/app/shell.rs",
        "docs/design/tui.md",
        "clients/cli/src/tui/tests.rs",
        "sdk/agent/src/present.rs",
    ];
    let mut reads = Vec::new();
    for (at, path) in files.iter().enumerate() {
        reads.push(read(&format!("r{at}"), path));
    }
    beats.push(Beat::Events(reads));
    beats.push(Beat::Events(vec![AgentEvent::HookRunning {
        label: Some("redact-paths · before the call".to_string()),
    }]));
    beats.push(wait(450));
    beats.push(Beat::Events(vec![AgentEvent::HookRunning { label: None }]));
    for at in 0..files.len() {
        beats.push(wait(8));
        beats.push(Beat::Events(vec![read_end(
            &format!("r{at}"),
            40 + 20 * at as u64,
        )]));
    }
    beats.extend([
        Beat::Events(vec![request(2)]),
        wait(2_300),
        Beat::Events(vec![called(2, 24_100, 820, 18_000, 900)]),
        Beat::Events(vec![
            edit(
                "e1",
                "clients/cli/src/tui/the_shell_card_and_the_words_its_hint_row_says.rs",
            ),
            edit(
                "e2",
                "docs/design/tui-keys-and-the-words-every-hint-row-says.md",
            ),
            run(
                "e3",
                "cargo test -p lulu shell_card -- --nocapture --test-threads=1",
            ),
        ]),
        wait(12),
        Beat::Events(vec![edit_end(
            "e1",
            "clients/cli/src/tui/the_shell_card_and_the_words_its_hint_row_says.rs",
            crate::boards::KEYS_BEFORE,
            crate::boards::KEYS_AFTER,
        )]),
        wait(9),
        Beat::Events(vec![edit_end(
            "e2",
            "docs/design/tui-keys-and-the-words-every-hint-row-says.md",
            "esc leave out\n",
            "esc skip\n",
        )]),
        wait(6_400),
        Beat::Events(vec![run_failed("e3")]),
        Beat::Events(vec![request(3)]),
        wait(1_900),
        Beat::Events(vec![text(
            "One test still says leave out: it reads the old words from a fixture.",
        )]),
        Beat::Events(vec![answered(3, 26_000, 210, 24_000, 640)]),
        Beat::Events(done(68_300, 1_340)),
    ]);
    beats
}

/// A turn that runs: a read done and a command still going, the edge into
/// it dashed, the live area with Stop under the plane.
pub(crate) fn running_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(800),
        Beat::Events(vec![text("The tests first, and the card while they run.")]),
        wait(600),
        Beat::Events(vec![called(1, 8_200, 120, 6_000, 500)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            run("b", "cargo test -p lulu shell_card"),
            crate::boards::printed("b", "running 30 tests\n"),
            AgentEvent::UsageUpdate {
                input_tokens: 8_200,
                output_tokens: 120,
            },
        ]),
        wait(20),
        Beat::Events(vec![read_end("a", 212)]),
        wait(14_000),
    ]
}

/// A turn with each shape Mid is for: a fan of three calls, the third
/// waiting on you and then failing, six reads folded, and the answer.
fn shapes_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(500),
        Beat::Events(vec![called(1, 11_000, 90, 8_000, 400)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            search("b", "leave out"),
            run("c", "cargo test -p lulu shell_card"),
        ]),
        wait(20),
        Beat::Events(vec![read_end("a", 212)]),
        wait(10),
        Beat::Events(vec![search_end("b", 4)]),
        Beat::Events(vec![asks_to_run(7, "c", "cargo test -p lulu shell_card")]),
        wait(2_400),
    ]
}

/// The rest of [`shapes_turn`] once the run is allowed.
fn shapes_turn_after() -> Vec<Beat> {
    let mut reads = Vec::new();
    let mut ends = Vec::new();
    for at in 0..6 {
        let id = format!("r{at}");
        reads.push(read(&id, &format!("clients/cli/src/tui/part_{at}.rs")));
        ends.push(read_end(&id, 40));
    }
    vec![
        wait(3_200),
        Beat::Events(vec![run_failed("c")]),
        Beat::Events(vec![request(2)]),
        wait(1_100),
        Beat::Events(vec![called(2, 13_000, 120, 11_000, 300)]),
        Beat::Events(reads),
        wait(60),
        Beat::Events(ends),
        Beat::Events(vec![request(3)]),
        wait(800),
        Beat::Events(vec![text("One test reads the old words from a fixture.")]),
        Beat::Events(vec![answered(3, 15_000, 160, 13_000, 350)]),
        Beat::Events(done(39_000, 370)),
    ]
}

/// Play [`shapes_turn`] in a window `width` wide, allow the run from the
/// question card under the plane, play the rest.
pub(super) fn shapes_session(
    cx: &mut HeadlessAppContext,
    width: f32,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    let (handle, session_view) = trace_of(cx, width, "make every card say skip", shapes_turn());
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("choice", 0usize), cx);
    })
    .unwrap();
    render(cx, handle);
    play(cx, handle, &session_view, shapes_turn_after());
    render(cx, handle);
    (handle, session_view)
}

/// A turn that read, searched and ran, the run failing, with no question.
pub(crate) fn calls_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(300),
        Beat::Events(vec![thought("The card first, then the tests.")]),
        wait(1_400),
        Beat::Events(vec![text("Reading the card and running its tests.")]),
        wait(600),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            run("b", "cargo test -p lulu shell_card"),
        ]),
        wait(40),
        Beat::Events(vec![read_end("a", 212)]),
        wait(4_200),
        Beat::Events(vec![run_failed("b")]),
        Beat::Events(vec![request(2)]),
        wait(900),
        Beat::Events(vec![text("A test reads the old words.")]),
        wait(400),
        Beat::Events(vec![answered(2, 10_000, 60, 8_000, 250)]),
        Beat::Events(done(19_000, 140)),
    ]
}

/// A window on a saved turn and then the turns of `played`, each begun
/// with its prompt, on the Trace view.
pub(super) fn sessions_of(
    cx: &mut HeadlessAppContext,
    played: Vec<(&str, Vec<Beat>)>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    sessions_sized(cx, 900., played)
}

/// [`sessions_of`] in a window `height` tall.
pub(super) fn sessions_sized(
    cx: &mut HeadlessAppContext,
    height: f32,
    played: Vec<(&str, Vec<Beat>)>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open_sized(cx, 1440., height, repo(), &mut session_view);
    let session_view = session_view.unwrap();
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
    ];
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.resume_saved(
                "s-0".to_string(),
                &saved,
                &agent::turn::trace::Recorded::default(),
                cx,
            );
        });
    });
    for (prompt, beats) in played {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        play(cx, handle, &session_view, beats);
    }
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(cx, handle);
    (handle, session_view)
}

// ── What a request was sent ───────────────────────────────────────────

/// The second turn's request: sent another model's system prompt and one
/// tool fewer (no web search), the context as before.
pub(super) fn updated_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request_sent(
            1,
            sent_on(
                "nemotron-3.5-lightning (local, 30B)",
                &TOOLS[..4],
                "2026-11-06",
            ),
        )]),
        wait(900),
        Beat::Events(vec![text("The trace reads the same events as the turn.")]),
        wait(700),
        Beat::Events(vec![answered(1, 10_400, 88, 9_600, 420)]),
        Beat::Events(done(10_400, 88)),
    ]
}
