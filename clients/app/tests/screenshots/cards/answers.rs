//! A question answered: a held call, the answers the agent hears, a saved `!cmd`, an aside.

use super::*;

/// A call lulu held back (lulu's guard, `agent::Held`) is a notice,
/// not a failure: the block carries the typed outcome, the step row says
/// `held by lulu` and the row under it is lulu's one honest line.
pub(super) fn a_held_call_is_a_notice_not_a_failure(mut cx: HeadlessAppContext) {
    let lulu = repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS_BEFORE).unwrap();
    let agent = linked(&mut cx, lulu);
    agent.begin(&mut cx, "read it again");
    agent.apply(
        &mut cx,
        vec![
            read("h1", SHELL_RS),
            AgentEvent::ToolEnd {
                call_id: "h1".to_string(),
                result: agent::capabilities_core::error_envelope("a refusal the model reads"),
                held: Some(agent::Held::NoProgress),
            },
        ],
    );
    let status = agent
        .blocks(&mut cx)
        .into_iter()
        .find_map(|block| match block {
            Block::ToolCall {
                call_id, status, ..
            } if call_id == "h1" => Some(status),
            _ => None,
        });
    assert_eq!(
        status,
        Some(agent::turn::ToolStatus::Held(agent::Held::NoProgress)),
        "a held call is not an error"
    );
    let count = cx.update(|cx| agent.session_view.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, agent.handle, "step", count);
    let metas: Vec<_> = steps
        .iter()
        .map(|index| value_of(&mut cx, agent.handle, ("step", *index)))
        .collect();
    assert!(
        metas.iter().any(|meta| meta == agent::present::HELD_META),
        "the step row says `held by lulu`: {metas:?}"
    );
    let outputs = rows_of(&mut cx, agent.handle, "output", count);
    let lines: Vec<_> = outputs
        .iter()
        .map(|index| value_of(&mut cx, agent.handle, ("output", *index)))
        .collect();
    assert!(
        lines
            .iter()
            .any(|line| *line == agent::Held::NoProgress.notice()),
        "the row under the step is lulu's line: {lines:?}"
    );

    // Everywhere the call is drawn it is the notice's `muted`, never the
    // cross's `err`: its step's icon in the transcript, ...
    crate::theme::drawn_in_roles(
        &mut cx,
        agent.handle,
        &[(("step", steps[0]).into(), Ink::Left(22.), Role::Muted)],
    );
    // ... the icon in the pane's head, ...
    click(&mut cx, agent.handle, ("step", steps[0]));
    assert!(cx.update(|cx| agent.session_view.read(cx).pane_open()));
    crate::theme::drawn_in_roles(
        &mut cx,
        agent.handle,
        &[("pane-head".into(), Ink::Corner(32., 40.), Role::Muted)],
    );
    press(&mut cx, agent.handle, "escape");
    // ... and the glyph at the right end of its card on the Trace plane,
    // where it has no edge (`views/trace/node.rs`) and its bar in the lanes
    // is `muted` (`views/trace/lanes.rs`; both pinned beside their code).
    cx.update(|cx| {
        agent.session_view.update(cx, |session_view, cx| {
            session_view.set_view(lulu_app::views::CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, agent.handle);
    let held_nodes: Vec<usize> = rows_of(&mut cx, agent.handle, "trace-node", 64)
        .into_iter()
        .filter(|index| value_of(&mut cx, agent.handle, ("trace-node", *index)) == "Held by lulu")
        .collect();
    assert_eq!(held_nodes.len(), 1, "the held call's card: {held_nodes:?}");
    crate::theme::drawn_in_roles(
        &mut cx,
        agent.handle,
        &[(
            ("trace-status", held_nodes[0]).into(),
            Ink::Whole,
            Role::Muted,
        )],
    );
}

/// A question is answered through the permission capability's op, by letter,
/// by focus and by `esc`; a denied edit settles with `Denied by you` through
/// the reducer, and the stop follows the deny.
pub(super) fn answers_reach_the_agent(mut cx: HeadlessAppContext) {
    let lulu = repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS_BEFORE).unwrap();
    let agent = linked(&mut cx, lulu);
    agent.begin(&mut cx, "fix the card");
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    assert!(has(&mut cx, agent.handle, "question"));
    // A letter that is not a choice is nothing; `y` is allow once.
    press(&mut cx, agent.handle, "x");
    assert!(has(&mut cx, agent.handle, "question"));
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 1),
        [Seen::Answer(1, ApprovalAnswer::AllowOnce)],
        "an allow is the answer alone"
    );

    // Allow for this session by its letter.
    agent.apply(&mut cx, vec![edit("e2", SHELL_RS), approval(2, "e2")]);
    press(&mut cx, agent.handle, "a");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2)[1],
        Seen::Answer(2, ApprovalAnswer::AllowForSession)
    );

    // The focused choice, by `enter`.
    agent.apply(&mut cx, vec![edit("e3", SHELL_RS), approval(3, "e3")]);
    press(&mut cx, agent.handle, "down");
    press(&mut cx, agent.handle, "enter");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 3)[2],
        Seen::Answer(3, ApprovalAnswer::AllowForSession)
    );

    // `esc` is the safe choice: a deny, and the turn stops.
    agent.apply(&mut cx, vec![edit("e4", SHELL_RS), approval(4, "e4")]);
    press(&mut cx, agent.handle, "escape");
    let seen = agent.wait_for_seen(&mut cx, 5);
    assert_eq!(
        seen[3..],
        [Seen::Answer(4, ApprovalAnswer::Deny), Seen::CancelDenied],
        "esc denies and stops the turn"
    );
    assert!(!has(&mut cx, agent.handle, "question"));
    // The edit's step settled at once, as the reducer words a deny.
    let denied = agent
        .blocks(&mut cx)
        .into_iter()
        .find_map(|block| match block {
            Block::ToolCall {
                call_id,
                status,
                result,
                ..
            } if call_id == "e4" => Some((status, result.unwrap_or_default())),
            _ => None,
        });
    let (status, result) = denied.expect("the edit's step");
    assert_eq!(status, agent::turn::ToolStatus::Error);
    assert!(result.contains(agent::present::STEP_DENIED), "{result}");
    let count = cx.update(|cx| agent.session_view.read(cx).transcript.row_count());
    let outputs = rows_of(&mut cx, agent.handle, "output", count);
    let reasons: Vec<_> = outputs
        .iter()
        .map(|index| value_of(&mut cx, agent.handle, ("output", *index)))
        .collect();
    assert!(
        reasons.iter().any(|reason| reason == "Denied by you"),
        "the rows under the edit say `└ Denied by you`: {reasons:?}"
    );
    // The deny's own end arriving later changes nothing.
    agent.apply(
        &mut cx,
        vec![AgentEvent::ToolEnd {
            call_id: "e4".to_string(),
            result: json!({"code": "ok", "data": {}}).to_string(),
            held: None,
        }],
    );
    cx.update(|cx| {
        let session_view = agent.session_view.read(cx);
        assert!(session_view.question().is_none());
    });

    // A click on a button is the same answer.
    agent.apply(&mut cx, vec![edit("e5", SHELL_RS), approval(5, "e5")]);
    click(&mut cx, agent.handle, ("choice", 2_usize));
    assert_eq!(
        agent.wait_for_seen(&mut cx, 7)[5],
        Seen::Answer(5, ApprovalAnswer::Deny)
    );
}

// -- `!cmd` ---------------------------------------------------------------

/// A `!cmd` run asks for its card; a run saved goes with the next message as
/// the TUI sends it (`agent::shell`'s parts, after the message's words);
/// sending with the card up saves it; skipping leaves it out; a run that
/// waits out a turn is printed after the turn's rows.
pub(super) fn shell_runs_go_with_the_next_message(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let block = a_run_asks_for_its_card(&mut cx, &agent);
    sending_saves_it(&mut cx, &agent, block);
    esc_skips_it(&mut cx, &agent);
    enter_on_an_empty_composer_saves_it(&mut cx, &agent);
    a_run_during_a_turn_waits(&mut cx, &agent);
    a_queued_message_saves_it(&mut cx, &agent);
}

/// A `!cmd` asks for its card, its row already in the conversation; gives
/// the run's block.
fn a_run_asks_for_its_card(cx: &mut HeadlessAppContext, agent: &Linked) -> Block {
    let session_view = &agent.session_view;
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!printf 'one\\ntwo\\n'", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    wait_for(cx, agent.handle, "the run's card", |cx| {
        cx.update(|cx| session_view.read(cx).shell_runs().is_asking())
    });
    assert!(has(cx, agent.handle, "shell-card"));
    assert_eq!(
        value_of(cx, agent.handle, ("shell-run", 0_usize)),
        "2 lines"
    );
    assert!(has(cx, agent.handle, "save-shell"));
    assert!(has(cx, agent.handle, "skip-shell"));
    // Between turns the run's row is in the conversation already, and the card
    // still shows the output the choice is made on: a printed step is one row
    // without it.
    assert!(has(cx, agent.handle, "shell-output"));
    assert_eq!(
        label_of(cx, agent.handle, ("shell-output-row", 0_usize)).as_deref(),
        Some("one")
    );
    assert_eq!(
        label_of(cx, agent.handle, ("shell-output-row", 1_usize)).as_deref(),
        Some("two")
    );
    assert!(!has(cx, agent.handle, ("shell-output-row", 2_usize)));
    // The run's row is in the conversation.
    let block = cx.update(|cx| session_view.read(cx).shell_runs().asking()[0].block.clone());
    assert!(agent.blocks(cx).iter().any(|shown| matches!(
        shown,
        Block::ToolCall { name, .. } if name == "run"
    )));
    block
}

/// Sending a message with the card up saves the run, sent after the words.
fn sending_saves_it(cx: &mut HeadlessAppContext, agent: &Linked, block: Block) {
    let session_view = &agent.session_view;
    // Sending a message with the card up saves it: the run goes after the
    // words, as the TUI sends it.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("fix it", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    let sent = agent.wait_for_seen(cx, 1);
    let expected = {
        let mut runs = agent::shell::Runs::default();
        runs.finished(block, false);
        let budget = agent::capabilities_core::spill::offload_budget(0);
        runs.take_parts(false, budget)
            .parts
            .iter()
            .map(parts)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sent[0],
        Seen::Chat {
            text: "fix it".to_string(),
            images: expected,
        },
        "the same parts the TUI sends"
    );
    let Seen::Chat { images, .. } = &sent[0] else {
        unreachable!()
    };
    assert_eq!(images.len(), 1, "one part for the run: {images:?}");
    assert!(
        images[0].contains("$ printf")
            && images[0].contains("one\\ntwo")
            && images[0].contains("before this message; it succeeded."),
        "{images:?}"
    );
    cx.update(|cx| {
        let state = session_view.read(cx);
        assert!(!state.shell_runs().is_asking(), "sending is saving");
        assert_eq!(
            state.conversation.turns().last().unwrap().message,
            Some("fix it"),
            "the message shows only the words typed"
        );
    });
    agent.apply(cx, vec![AgentEvent::TurnIdle]);
}

/// `esc` skips: a notice says so, and nothing goes with the next message.
fn esc_skips_it(cx: &mut HeadlessAppContext, agent: &Linked) {
    let session_view = &agent.session_view;
    // `esc` skips: a notice says so, and nothing goes with the next message.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo secret", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    wait_for(cx, agent.handle, "the second run", |cx| {
        cx.update(|cx| session_view.read(cx).shell_runs().is_asking())
    });
    press(cx, agent.handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).shell_runs().is_asking()));
    assert!(agent.blocks(cx).iter().any(|shown| matches!(
        shown,
        Block::System { text } if text == "!echo secret skipped, not saved into the conversation"
    )));
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("and now?", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    let sent = agent.wait_for_seen(cx, 2);
    assert_eq!(
        sent[1],
        Seen::Chat {
            text: "and now?".to_string(),
            images: Vec::new(),
        },
        "a skipped run is never sent"
    );
    agent.apply(cx, vec![AgentEvent::TurnIdle]);
}

/// `enter` on an empty composer saves the run.
fn enter_on_an_empty_composer_saves_it(cx: &mut HeadlessAppContext, agent: &Linked) {
    let session_view = &agent.session_view;
    // `enter` on an empty composer saves.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo kept", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    wait_for(cx, agent.handle, "the third run", |cx| {
        cx.update(|cx| session_view.read(cx).shell_runs().is_asking())
    });
    press(cx, agent.handle, "enter");
    cx.update(|cx| {
        let runs = session_view.read(cx).shell_runs();
        assert!(!runs.is_asking());
        assert_eq!(runs.saved().len(), 1, "saved for the next message");
    });
}

/// A run that ends during a turn is printed once the turn is over.
fn a_run_during_a_turn_waits(cx: &mut HeadlessAppContext, agent: &Linked) {
    let session_view = &agent.session_view;
    // A run that ends during a turn waits in the card, never between the
    // agent's own steps, and is printed once the turn is over.
    agent.begin(cx, "work");
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo late", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    wait_for(cx, agent.handle, "the run during the turn", |cx| {
        cx.update(|cx| session_view.read(cx).shell_runs().asking().len() == 1)
    });
    let runs_in_conversation = |cx: &mut HeadlessAppContext| {
        agent
            .blocks(cx)
            .iter()
            .filter(|shown| matches!(shown, Block::ToolCall { name, .. } if name == "run"))
            .count()
    };
    // The earlier two (the first and the third run) are there; this one is not.
    let before = runs_in_conversation(cx);
    click(cx, agent.handle, "save-shell");
    assert_eq!(runs_in_conversation(cx), before, "the turn still runs");
    agent.apply(
        cx,
        vec![
            text("done."),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 2,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(
        runs_in_conversation(cx),
        before + 1,
        "printed after the turn's rows"
    );
    let order: Vec<&'static str> = agent
        .blocks(cx)
        .iter()
        .rev()
        .take(3)
        .map(|block| match block {
            Block::ToolCall { .. } => "run",
            Block::Stats { .. } => "footer",
            Block::Text { .. } => "answer",
            _ => "other",
        })
        .collect();
    assert_eq!(order[0], "run", "the run is last: {order:?}");
}

/// Queued behind a turn, a message saves the card too.
fn a_queued_message_saves_it(cx: &mut HeadlessAppContext, agent: &Linked) {
    let session_view = &agent.session_view;
    // Queued behind a turn, a message saves the card too.
    agent.begin(cx, "again");
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo q", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    wait_for(cx, agent.handle, "the queued run", |cx| {
        cx.update(|cx| session_view.read(cx).shell_runs().is_asking())
    });
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("then this", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(cx, agent.handle, "enter");
    cx.update(|cx| {
        let state = session_view.read(cx);
        assert!(!state.shell_runs().is_asking(), "queueing is sending");
        assert_eq!(state.queued_messages(), ["then this"]);
    });
}

// -- the aside ------------------------------------------------------------

/// `/aside`: the card opens at once, the answer lands on the card it names,
/// is kept as a notice and the answer as text, or dismissed.
pub(super) fn the_aside_is_kept_or_dismissed(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let session_view = &agent.session_view;
    let ask = |cx: &mut HeadlessAppContext, question: &str| {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.ask_aside(question, question.to_string(), cx);
            });
        });
        render(cx, agent.handle);
        cx.update(|cx| {
            session_view
                .read(cx)
                .aside_card()
                .map(|card| card.id)
                .unwrap()
        })
    };
    let first = ask(&mut cx, "what does --no-verify do?");
    assert!(has(&mut cx, agent.handle, "aside-card"));
    assert!(has(&mut cx, agent.handle, "aside-thinking"), "Thinking");
    assert!(has(&mut cx, agent.handle, "dismiss-aside"));
    assert!(
        !has(&mut cx, agent.handle, "keep-aside"),
        "nothing to keep yet"
    );
    // A newer question replaces the card; the older answer is dropped.
    let second = ask(&mut cx, "and --amend?");
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.aside_replied(first, Ok("late".to_string()), cx);
        });
    });
    render(&mut cx, agent.handle);
    assert!(has(&mut cx, agent.handle, "aside-thinking"));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.aside_replied(second, Ok("It rewrites the last commit.".to_string()), cx);
        });
    });
    render(&mut cx, agent.handle);
    assert!(has(&mut cx, agent.handle, "aside-answer"));
    assert!(has(&mut cx, agent.handle, "keep-aside"));
    // The conversation is untouched until it is kept.
    assert!(agent.blocks(&mut cx).is_empty());
    // `enter` on an empty composer keeps it.
    press(&mut cx, agent.handle, "enter");
    assert!(!has(&mut cx, agent.handle, "aside-card"));
    let kept: Vec<_> = agent
        .blocks(&mut cx)
        .into_iter()
        .map(|block| match block {
            Block::System { text } | Block::Text { text } => text,
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kept,
        ["Aside · and --amend?", "It rewrites the last commit."]
    );

    // A failure is its reason; a click on Dismiss closes it and keeps nothing.
    let third = ask(&mut cx, "why?");
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            let no_answer = lulu_app::bridge::AskError::Op(agent::aside::AsideError::NoAnswer);
            session_view.aside_replied(third, Err(no_answer), cx);
        });
    });
    render(&mut cx, agent.handle);
    assert!(has(&mut cx, agent.handle, "aside-failed"));
    assert!(
        !has(&mut cx, agent.handle, "keep-aside"),
        "a failure is not kept"
    );
    click(&mut cx, agent.handle, "dismiss-aside");
    assert!(!has(&mut cx, agent.handle, "aside-card"));
    assert_eq!(agent.blocks(&mut cx).len(), 2, "nothing more was kept");
}
