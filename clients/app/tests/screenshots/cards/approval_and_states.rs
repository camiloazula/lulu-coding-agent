//! The Approval and States boards, and the risky approval card.

use super::*;

fn selected(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<bool> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window.try_find(id).and_then(|found| found.selected())
    })
    .unwrap()
}

// -- the Approval board ------------------------------------------------------

/// The Approval board: the question card with its three buttons and `why am
/// I asked?`, the step it is about saying `waiting on you`, the composer
/// disabled with its placeholder, no live line. Then its keys.
pub(crate) fn approval_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let lulu = repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS_BEFORE).unwrap();
    let (handle, session_view) = session_in(&mut cx, lulu, beats_to_the_question());
    render(&mut cx, handle);

    assert_eq!(
        label_of(&mut cx, handle, "question").as_deref(),
        Some("Edit a file?"),
        "the title by verb"
    );
    let choices: Vec<_> = (0..3_usize)
        .map(|at| label_of(&mut cx, handle, ("choice", at)).unwrap_or_default())
        .collect();
    assert_eq!(choices[0], "Allow once");
    assert!(
        choices[1].starts_with("Allow ") && choices[1].ends_with(" for this session"),
        "the session choice names its rule: {}",
        choices[1]
    );
    assert_eq!(choices[2], "Deny, and tell Lulu why");
    assert!(!has(&mut cx, handle, ("choice", 3_usize)), "three choices");
    assert_eq!(selected(&mut cx, handle, ("choice", 0_usize)), Some(true));
    assert!(has(&mut cx, handle, "why"), "why am I asked?");
    assert!(
        has(&mut cx, handle, "question-diff"),
        "the preview is the transcript's diff block"
    );
    assert!(
        !has(&mut cx, handle, "liveline"),
        "the card is the one place for the eye"
    );
    // The step the question is about says so where its ring would turn.
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    let waiting: Vec<_> = steps
        .iter()
        .filter(|index| value_of(&mut cx, handle, ("step", **index)) == "waiting on you")
        .collect();
    assert_eq!(waiting.len(), 1, "one step waits on you: {steps:?}");
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert_eq!(
            session_view.composer_placeholder(cx),
            "Answer the question above to continue",
            "the composer waits for the answer"
        );
        assert!(session_view.question().is_some());
    });
    // The card has the keyboard: the arrows move the choice.
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .find("question")
            .focused())
            .unwrap(),
        Some(true),
        "the card has the keyboard"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-approval", dark),
    );

    press(&mut cx, handle, "down");
    assert_eq!(selected(&mut cx, handle, ("choice", 1_usize)), Some(true));
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "down");
    assert_eq!(
        selected(&mut cx, handle, ("choice", 2_usize)),
        Some(true),
        "the focus stops at the last choice"
    );
    press(&mut cx, handle, "up");
    assert_eq!(selected(&mut cx, handle, ("choice", 1_usize)), Some(true));
    // `why am I asked?` opens its words.
    click(&mut cx, handle, "why");
    assert!(has(&mut cx, handle, "why-words"));
    // `y` answers; the card goes and the composer has the keyboard back.
    press(&mut cx, handle, "y");
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(session_view.question().is_none(), "answered");
        assert_eq!(
            session_view.composer_placeholder(cx),
            "Ask Lulu anything, or drop files here"
        );
    });
    assert!(!has(&mut cx, handle, "question"));
}

/// A command the gate judged risky (§9.11): a row under it for each reason,
/// and the question offering allow once and deny only.
pub(crate) fn approval_risky_card(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let command = "rm -rf ~/Documents && sudo shutdown -h now";
    let findings = vec![
        agent::model::RiskFinding {
            rule: "delete".to_string(),
            reason: "deletes your documents".to_string(),
            target: Some("~/Documents".to_string()),
            instead: None,
        },
        agent::model::RiskFinding {
            rule: "stop_system".to_string(),
            reason: "shuts the computer down".to_string(),
            target: None,
            instead: None,
        },
    ];
    let (handle, session_view) = session_in(
        &mut cx,
        repo(),
        vec![Beat::Events(vec![
            crate::boards::run("c9", command),
            AgentEvent::ApprovalRequest {
                approval_id: 9,
                tool_name: "bash".to_string(),
                label: agent::capabilities_core::tool_label("bash", &json!({ "command": command })),
                args: json!({ "command": command }),
                call_id: "c9".to_string(),
                session_rule: None,
                findings,
            },
        ])],
    );
    render(&mut cx, handle);

    assert_eq!(
        label_of(&mut cx, handle, "question").as_deref(),
        Some("Run a command?")
    );
    assert_eq!(
        label_of(&mut cx, handle, ("question-risk", 0_usize)).as_deref(),
        Some("deletes your documents · ~/Documents")
    );
    assert_eq!(
        label_of(&mut cx, handle, ("question-risk", 1_usize)).as_deref(),
        Some("shuts the computer down"),
        "no target, no separator"
    );
    assert!(!has(&mut cx, handle, ("question-risk", 2_usize)));
    assert_eq!(
        label_of(&mut cx, handle, ("choice", 0_usize)).as_deref(),
        Some("Allow once")
    );
    assert_eq!(
        label_of(&mut cx, handle, ("choice", 1_usize)).as_deref(),
        Some("Deny, and tell Lulu why"),
        "no allow for the session"
    );
    assert!(!has(&mut cx, handle, ("choice", 2_usize)), "two choices");
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-approval-risky", dark),
    );
    // `a` is not offered: it answers nothing.
    press(&mut cx, handle, "a");
    cx.update(|cx| assert!(session_view.read(cx).question().is_some(), "still asking"));
}

// -- the States board -------------------------------------------------------

/// The States board: notices, a turn that ended stopped early, one stopped by
/// you, a server out of memory with its buttons, the shell and aside cards
/// with theirs, two attachments in the composer, bypass in the tray.
pub(crate) fn states_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = open(&mut cx, 1100., repo(), &mut entity);
    let session_view = entity.unwrap();
    two_turns_that_stopped(&mut cx, handle, &session_view);
    the_shell_and_aside_cards(&mut cx, handle, &session_view);
    let _pictures = the_composer_filled(&mut cx, handle, &session_view);
    let count = painted_in_roles(&mut cx, handle, &session_view);

    // The last press left the pointer over the list, so its scrollbar shows
    // whole (the boards' scrollbars have no motion, `context()`).
    render(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-states", dark),
    );
    the_problems_buttons(&mut cx, handle, &session_view);
    the_cards_and_the_composer(&mut cx, handle, &session_view);
    the_stopped_turns_notice(&mut cx, handle, &session_view, count);
}

/// Notices and bypass, a turn stopped early, then one stopped by you.
fn two_turns_that_stopped(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.notices = vec![
                "Permission mode is bypass for this session".to_string(),
                "Compacted 42 messages → 6".to_string(),
                "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn"
                    .to_string(),
            ];
            session_view.set_mode(capability_permission::Mode::Bypass, cx);
            session_view.begin_turn("/retry", cx);
        });
    });
    play(
        cx,
        handle,
        session_view,
        vec![
            Beat::Events(vec![read("s1", "clients/cli/src/tui/shell.rs")]),
            wait(4),
            Beat::Events(vec![read_end("s1", 212)]),
            Beat::Events(vec![crate::boards::run("s2", "cargo test -p lulu shell_card")]),
            wait(18_200),
            Beat::Events(vec![AgentEvent::ToolEnd {
                call_id: "s2".to_string(),
                result: json!({
                    "code": "error",
                    "error": "exit 101\nassertion `left == right` failed: \"esc leave out\" != \"esc skip\"\ntest result: FAILED. 29 passed; 1 failed"
                })
                .to_string(),
                held: None,
            }]),
            Beat::Events(vec![
                stalled(false),
                AgentEvent::Done {
                    input_tokens: 4_000,
                    output_tokens: 300,
                },
                AgentEvent::TurnIdle,
            ]),
        ],
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("keep going", cx);
        });
    });
    play(
        cx,
        handle,
        session_view,
        vec![
            wait(12_000),
            Beat::Events(vec![
                AgentEvent::Error {
                    message: String::new(),
                    source: AgentErrorSource::Cancel,
                },
                AgentEvent::TurnIdle,
            ]),
        ],
    );
}

/// A turn out of memory, with a failed run waiting in the shell card and an
/// aside answered.
fn the_shell_and_aside_cards(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("run the whole suite", cx);
        });
    });
    // The shell card: a failed run that printed 31 lines, ended while the turn
    // ran, so it waits in the card instead of the conversation.
    let output: String = (1..=30)
        .map(|n| format!("test status::case_{n:02} ... ok\n"))
        .chain(["test result: FAILED. 29 passed; 1 failed".to_string()])
        .collect();
    let run = agent::shell::local_tool_block(
        "run",
        json!({"value": "cargo test -p lulu status"}),
        agent::turn::ToolStatus::Error,
        format!("exit 101: {output}"),
        Some(18_200),
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.shell_finished(run, cx);
            let question = "what does --no-verify do?";
            session_view.ask_aside(question, question.to_string(), cx);
        });
    });
    play(
        cx,
        handle,
        session_view,
        vec![Beat::Events(vec![AgentEvent::Error {
            message: "[prefill] 9,412 tokens exceed the 8,192-token guard".to_string(),
            source: AgentErrorSource::OutOfMemory,
        }])],
    );
    render(cx, handle);
    let id = cx.update(|cx| {
        session_view
            .read(cx)
            .aside_card()
            .map(|card| card.id)
            .unwrap()
    });
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.aside_replied(
                id,
                Ok("It skips the pre-commit and commit-msg hooks, so a commit goes through even when a check would have failed.".to_string()),
                cx,
            );
        });
    });
}

/// The composer: typed words, two images, a long paste; gives the folder
/// the picture is in, which must outlive the board.
fn the_composer_filled(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> tempfile::TempDir {
    // The composer: typed words, two images, a long paste.
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("failing-test.png");
    std::fs::write(
        &shot,
        crate::composer::png(160, 112, |x, y| {
            [(x * 255 / 160) as u8, 112, (y * 255 / 112) as u8]
        }),
    )
    .unwrap();
    let log = "error[E0599]: no method named `layout`\n".repeat(110);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("this is what I see when it fails", cx);
        session_view.update(cx, |session_view, cx| {
            session_view.attach_paths(std::slice::from_ref(&shot), window, cx);
            assert!(
                session_view.paste_text(&log, window, cx),
                "a long paste is held"
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
    dir
}

/// The icons and words painted in their roles; gives the transcript's rows.
fn painted_in_roles(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> usize {
    // The icons and words are painted in their roles in either theme: the
    // bypass mode in the tray, a problem's title, a failed run's icon and a
    // stopped turn's notice (§5).
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let problems = rows_of(cx, handle, "problem", count);
    crate::theme::drawn_in_roles(
        cx,
        handle,
        &[
            ("fact-mode".into(), Ink::Whole, Role::ModeBypass),
            (
                ("problem", *problems.last().unwrap()).into(),
                Ink::Top(22.),
                Role::Err,
            ),
            (("shell-run", 0usize).into(), Ink::Left(24.), Role::Err),
        ],
    );
    count
}

/// The problems say what happened, and only the latest has buttons.
fn the_problems_buttons(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The problems say what happened, and only the latest has buttons.
    let base = way_base_of(cx, handle).expect("the buttons");
    for (at, label) in [
        "Try again",
        "Compact the conversation",
        "Cap the context window…",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            label_of(cx, handle, ("way", base + at)).as_deref(),
            Some(*label)
        );
    }
    assert!(
        !has(cx, handle, ("way", base + 3)),
        "three buttons for the memory problem"
    );
    // The earlier turns keep their message and answer, so the earlier
    // stop's problem is above the window: look over the whole list.
    let row_count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let with_buttons = crate::boards::found_anywhere(cx, handle, session_view, row_count, |cx| {
        (0..row_count)
            .filter(|index| has(cx, handle, ("way", index * 8)))
            .collect()
    });
    assert_eq!(
        with_buttons.len(),
        1,
        "the earlier stop was answered by what came after it: {with_buttons:?}"
    );
}

/// The shell card, the aside card and the composer with its attachments.
fn the_cards_and_the_composer(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The shell card: the run's row, its tail, Save (primary) and Skip.
    assert_eq!(value_of(cx, handle, ("shell-run", 0_usize)), "31 lines");
    assert!(has(cx, handle, "shell-output"));
    assert!(has(cx, handle, "save-shell"));
    assert!(has(cx, handle, "skip-shell"));
    // The aside card: the question, the answer, Keep and Dismiss.
    assert!(has(cx, handle, "aside-question"));
    assert!(has(cx, handle, "aside-answer"));
    assert!(has(cx, handle, "keep-aside"));
    assert!(has(cx, handle, "dismiss-aside"));
    // The composer, with its attachments and bypass in the tray.
    assert!(has(cx, handle, "attached-1"));
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).facts.mode(),
            capability_permission::Mode::Bypass
        );
    });
}

/// The stopped turn's notice, scrolled to, in its role.
fn the_stopped_turns_notice(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    count: usize,
) {
    // The stopped turn's notice: the turns above the last keep their
    // messages and answers, so it is above the window now. Scroll to it (the
    // last notice; the start's three come first).
    let notices = crate::boards::rows_anywhere(cx, handle, session_view, "notice", count);
    assert_eq!(
        notices.len(),
        4,
        "the start's three and the stop's: {notices:?}"
    );
    let stopped = *notices.last().unwrap();
    let list = cx.update(|cx| session_view.read(cx).transcript.list().clone());
    cx.update(|cx| list.update(cx, |list, cx| list.scroll_to_item(stopped, cx)));
    render(cx, handle);
    crate::theme::drawn_in_roles(
        cx,
        handle,
        &[(("notice", stopped).into(), Ink::Whole, Role::Hint)],
    );
}

fn way_base_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> Option<usize> {
    cx.update_window(handle.into(), |_, window, _| {
        (0..400_usize)
            .map(|index| index * 8)
            .find(|base| window.try_find(("way", *base)).is_some())
    })
    .unwrap()
}
