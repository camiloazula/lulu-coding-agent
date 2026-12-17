use super::support::*;
use crate::turn::Block;
use crate::AgentEvent;

/// A reply cut at the length limit and continued keeps its first part when
/// the continuation is stopped for thinking too long: the row
/// holds only the stopped stream's text, the first part stays shown as
/// text before it, and `/copy` carries on from it into the rest.
#[test]
fn a_cut_after_a_continuation_leaves_the_earlier_reply_standing() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&text_delta("ld draft"));

    app.apply(&stream_rejected("ld draft"));

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::Text { text: earlier }, Block::RejectedDraft { text: draft, .. }]
                if earlier == "Hello wor" && draft == "ld draft"
        ),
        "{shown:?}"
    );
    assert_eq!(app.reply_so_far.last_response, "Hello wor");

    app.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    app.apply(&text_delta("ld!"));
    assert_eq!(
        app.reply_so_far.last_response, "Hello world!",
        "`/copy` holds the reply the run kept, whole"
    );
}

/// A rejection of the whole text still takes back all of it, a reply
/// continued after the length limit included: the rewrite starts clean.
#[test]
fn a_veto_after_a_continuation_takes_back_the_whole_reply() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&text_delta("ld"));

    app.apply(&draft_rejected());

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::RejectedDraft { text, .. }] if text == "Hello world"
        ),
        "{shown:?}"
    );
    assert!(app.reply_so_far.last_response.is_empty());
}

/// Paragraphs of the earlier reply already printed are left alone when the
/// draft is all in the tail: nothing is reprinted.
#[test]
fn a_cut_after_a_continuation_leaves_printed_paragraphs_alone() {
    let mut app = turn();
    app.apply(&text_delta("First paragraph.\n\nSecond wor"));
    app.apply(&text_delta("ld draft"));
    print(&mut app);
    assert!(
        app.transcript_cells
            .iter()
            .any(|cell| matches!(&cell.block, Block::Text { text } if text.starts_with("First"))),
        "the first paragraph is on screen"
    );

    app.apply(&stream_rejected("ld draft"));

    assert!(
        matches!(
            shown_blocks(&app).as_slice(),
            [Block::Text { text: printed }, Block::Text { text: earlier }, Block::RejectedDraft { text: draft, .. }]
                if printed.starts_with("First paragraph.")
                    && earlier == "Second wor"
                    && draft == "ld draft"
        ),
        "{:?}",
        shown_blocks(&app)
    );
    assert!(!app.reprinted, "nothing printed was taken back");
    assert_eq!(
        app.reply_so_far.last_response,
        "First paragraph.\n\nSecond wor"
    );
}

/// A draft that reaches back into printed paragraphs takes those back and
/// leaves the earlier reply before them, printed again by the reflow.
#[test]
fn a_cut_draft_that_was_printed_leaves_the_earlier_reply_before_its_row() {
    let mut app = turn();
    app.apply(&text_delta("Earlier reply.\n\n"));
    app.apply(&text_delta("Draft one.\n\nDraft two"));
    print(&mut app);
    assert!(app.pending_blocks.is_empty());

    app.apply(&stream_rejected("Draft one.\n\nDraft two"));

    let cells: Vec<&Block> = app
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .collect();
    assert!(
        matches!(
            cells.as_slice(),
            [Block::Text { text: earlier }, Block::RejectedDraft { text: draft, .. }]
                if earlier.trim_end() == "Earlier reply."
                    && draft == "Draft one.\n\nDraft two"
        ),
        "{cells:?}"
    );
    assert!(app.reprinted);
}

/// The TUI trims the blank lines between its blocks, so a count that
/// included them would land short: the draft is found by the text that is
/// not whitespace.
#[test]
fn the_draft_is_found_though_blank_lines_were_trimmed() {
    let mut app = turn();
    app.apply(&text_delta("First.\n\n"));
    print(&mut app);
    // Four blank lines open the stream the run stops: the TUI drops them
    // once it peels the block.
    app.apply(&text_delta("\n\n\n\nSecond draft"));
    print(&mut app);

    app.apply(&stream_rejected("\n\n\n\nSecond draft"));

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::Text { text: earlier }, Block::RejectedDraft { text: draft, .. }]
                if earlier.trim() == "First." && draft == "Second draft"
        ),
        "{shown:?}"
    );
}

/// A call after the rejection ends the reply the `/copy` carried on: the
/// text after the call starts over.
#[test]
fn a_call_after_the_rejection_ends_the_reply_copy_carries_on() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&text_delta("ld draft"));
    app.apply(&stream_rejected("ld draft"));
    let args = serde_json::json!({"path": "a.rs"});
    app.apply(&AgentEvent::ToolStart {
        label: capabilities_core::tool_label("read", &args),
        name: "read".to_string(),
        args,
        call_id: "c1".to_string(),
    });
    app.apply(&text_delta("Done."));
    assert_eq!(app.reply_so_far.last_response, "Done.");
}

/// The first part a cut left standing is provisional: a gate that then
/// rejects the whole reply (no count) takes it back with the rest, past
/// the row that kept it, and the stopped stream's row and the notice stay
/// behind the new row. The recorded answer is the rewrite alone.
#[test]
fn a_veto_after_a_cut_continuation_takes_back_the_whole_reply() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&text_delta("ld draft"));
    app.apply(&stream_rejected("ld draft"));
    app.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    app.apply(&text_delta("ld!"));

    app.apply(&draft_rejected());

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [
                Block::RejectedDraft { text: whole, continues: false, .. },
                Block::RejectedDraft { text: stream, continues: true, .. },
                Block::System { .. },
            ] if whole == "Hello world!" && stream == "ld draft"
        ),
        "{shown:?}"
    );
    assert!(app.reply_so_far.last_response.is_empty());
    assert!(!app.reply_so_far.copy_continues);
}

/// The same when the first part, its row and the notice are printed, and
/// when a live notice and the retry's text are still waiting after them:
/// the veto reaches back over the printed text, and the reflow reprints.
#[test]
fn a_veto_after_a_cut_continuation_reaches_printed_text() {
    let mut app = turn();
    app.apply(&text_delta("First paragraph.\n\nSecond wor"));
    app.apply(&text_delta("ld draft"));
    print(&mut app);
    app.apply(&stream_rejected("ld draft"));
    print(&mut app);
    // The notice and the retry's text are live when the veto comes.
    app.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    app.apply(&text_delta("ld!"));

    app.apply(&draft_rejected());

    let cells: Vec<&Block> = app
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .collect();
    assert!(
        matches!(
            cells.as_slice(),
            [
                Block::RejectedDraft { text: whole, .. },
                Block::RejectedDraft { text: stream, continues: true, .. },
            ] if whole == "First paragraph.\n\nSecond world!" && stream == "ld draft"
        ),
        "{cells:?}"
    );
    assert!(
        matches!(app.pending_blocks.as_slice(), [Block::System { .. }]),
        "the notice stays behind the rows: {:?}",
        app.pending_blocks
    );
    assert!(app.reprinted);
}

/// A text, a live thought, more text, then a rejection: the printed
/// first text is part of the draft though the thought and the second text
/// are still live; the thought stays, behind the row.
#[test]
fn a_rejection_reaches_printed_text_past_a_live_thought() {
    let mut app = turn();
    app.apply(&text_delta("First part."));
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    // The first text settled with the thought's start and is printed; the
    // thought is live until the second text opens.
    print(&mut app);
    app.apply(&text_delta("Second part."));

    app.apply(&draft_rejected());

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::RejectedDraft { text, .. }, Block::Thinking { .. }]
                if text == "First part.Second part."
        ),
        "{shown:?}"
    );
}

/// `/copy` does not carry a cut's first part into the next turn.
#[test]
fn the_copy_a_cut_carried_on_ends_with_its_turn() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&text_delta("ld draft"));
    app.apply(&stream_rejected("ld draft"));
    assert_eq!(app.reply_so_far.last_response, "Hello wor");

    // The turn ends (stopped, say) before the retry's text streams.
    app.begin(None);
    app.apply(&text_delta("Next."));
    assert_eq!(app.reply_so_far.last_response, "Next.");
}

/// The first part was printed before the cut, so the stopped stream's row
/// has no text of its own to hold it: a veto of the whole reply still
/// reaches back over the row to the printed first part.
#[test]
fn a_veto_reaches_a_first_part_that_was_printed_before_the_cut() {
    let mut app = turn();
    app.apply(&text_delta("First.\n\n"));
    print(&mut app);
    app.apply(&text_delta("Second draft"));
    app.apply(&stream_rejected("Second draft"));
    app.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    app.apply(&text_delta("Rest."));

    app.apply(&draft_rejected());

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [
                Block::RejectedDraft { text: whole, .. },
                Block::RejectedDraft { text: stream, .. },
                Block::System { .. },
            ] if whole.trim_end() == "First.\n\nRest." && stream == "Second draft"
        ),
        "{shown:?}"
    );
}

/// Two streams of one reply stopped in turn (a broken stream sent again,
/// then a cut): a veto of the whole reply reaches back over both rows.
#[test]
fn a_veto_reaches_back_over_two_stopped_streams() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&text_delta("ld draft"));
    app.apply(&stream_rejected("ld draft"));
    app.apply(&text_delta("ld again"));
    app.apply(&stream_rejected("ld again"));
    app.apply(&text_delta("ld!"));

    app.apply(&draft_rejected());

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [
                Block::RejectedDraft { text: whole, .. },
                Block::RejectedDraft { .. },
                Block::RejectedDraft { .. },
            ] if whole == "Hello world!"
        ),
        "{shown:?}"
    );
}

/// A cut stream usually opens with thinking, so a thought sits between the
/// first part and the stopped stream's text: `/copy` still carries the
/// first part into the rest, as the reply the run records.
#[test]
fn the_copy_of_a_cut_reply_survives_a_thought_between_its_parts() {
    let mut app = turn();
    app.apply(&text_delta("Hello wor"));
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    app.apply(&text_delta("ld draft"));
    app.apply(&stream_rejected("ld draft"));
    assert_eq!(app.reply_so_far.last_response, "Hello wor");

    app.apply(&text_delta("ld!"));

    assert_eq!(app.reply_so_far.last_response, "Hello world!");
}

/// A cut stream usually opens with thinking, so a thought sits between the
/// reply's first part and the stopped stream's text: it stays before the
/// row, with the first part, whether that is still live or printed, and a
/// thought inside the draft goes behind the row.
#[test]
fn a_thought_before_the_stopped_streams_text_stays_before_its_row() {
    for printed in [false, true] {
        let mut app = turn();
        let first = if printed { "Earlier.\n\n" } else { "Hello wor" };
        app.apply(&text_delta(first));
        app.apply(&AgentEvent::ThinkingDelta {
            data: "hmm".to_string(),
        });
        if printed {
            print(&mut app);
        }
        app.apply(&text_delta("ld draft"));

        app.apply(&stream_rejected("ld draft"));

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [Block::Text { .. }, Block::Thinking { .. }, Block::RejectedDraft { text, .. }]
                    if text == "ld draft"
            ),
            "printed {printed}: {shown:?}"
        );
    }
}

/// A draft that reaches into printed text, with a live thought inside it:
/// the thought goes behind the row, the earlier text stays before it.
#[test]
fn a_thought_inside_a_printed_draft_goes_behind_its_row() {
    let mut app = turn();
    app.apply(&text_delta("Earlier.\n\nDraft one.\n\n"));
    print(&mut app);
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    app.apply(&text_delta("Draft two."));

    app.apply(&stream_rejected("Draft one.\n\nDraft two."));

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::Text { text: earlier }, Block::RejectedDraft { text: draft, .. }, Block::Thinking { .. }]
                if earlier.trim_end() == "Earlier." && draft == "Draft one.\n\nDraft two."
        ),
        "{shown:?}"
    );
}

/// Text cut for repeating itself, new text after its notice, then a
/// rejection: the cut text is part of the draft, whether all of it
/// is live or the first text is printed and only the notice and the new
/// text are live, and the notice stays behind the row. What streamed of
/// the loop is not in the row.
#[test]
fn a_draft_split_by_a_repeat_cut_notice_is_rejected_whole() {
    for printed in [false, true] {
        let mut app = turn();
        let (first, loop_bytes) = if printed {
            ("First.\n\nLOOP\n\n", 6)
        } else {
            ("First.\n\nLOOP", 4)
        };
        app.apply(&text_delta(first));
        if printed {
            print(&mut app);
        }
        app.apply(&AgentEvent::RepeatCut {
            dropped: 600,
            bytes: loop_bytes,
        });
        app.apply(&text_delta("Then."));

        app.apply(&draft_rejected());

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [Block::RejectedDraft { text, .. }, Block::System { .. }]
                    if text == "First.\n\nThen."
            ),
            "printed {printed}: {shown:?}"
        );
    }
}

/// A silent prompt cut between a draft and its rejection is a notice the
/// draft's row leaves behind it (printed text, live notice).
#[test]
fn a_notice_before_a_rejection_does_not_keep_the_printed_draft() {
    let mut app = turn();
    app.apply(&text_delta("Draft.\n\n"));
    print(&mut app);
    app.apply(&AgentEvent::PromptCut {
        expected: 9_100,
        reported: 4_000,
    });

    app.apply(&draft_rejected());

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::RejectedDraft { text, .. }, Block::System { .. }]
                if text.trim_end() == "Draft."
        ),
        "{shown:?}"
    );
}

/// A loop already printed to scrollback is taken off it: the
/// paragraphs before it stay, a reflow reprints without the loop, and the
/// notice stands for it. A reply that was all loop leaves only the notice.
#[test]
fn a_printed_loop_is_taken_off_the_screen() {
    let mut app = turn();
    app.apply(&text_delta("answer\n\nLOOP\n\n"));
    print(&mut app);
    assert_eq!(app.transcript_cells.len(), 1);

    app.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 6,
    });

    let shown = shown_blocks(&app);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::Text { text }, Block::System { .. }] if text == "answer\n\n"
        ),
        "{shown:?}"
    );
    assert!(app.reprinted);
    assert_eq!(app.reply_so_far.last_response, "answer\n\n");

    let mut all_loop = turn();
    all_loop.apply(&text_delta("LOOP\n\n"));
    print(&mut all_loop);
    all_loop.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 6,
    });
    let shown = shown_blocks(&all_loop);
    assert!(
        matches!(shown.as_slice(), [Block::System { .. }]),
        "{shown:?}"
    );
    assert!(all_loop.reply_so_far.last_response.is_empty());
    assert!(all_loop.reprinted);

    // A loop that spans the printed cell and the live block.
    let mut spanning = turn();
    spanning.apply(&text_delta("answer\n\nLOOP\n\n"));
    print(&mut spanning);
    spanning.apply(&text_delta("LOOP"));
    spanning.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 10,
    });
    let shown = shown_blocks(&spanning);
    assert!(
        matches!(
            shown.as_slice(),
            [Block::Text { text }, Block::System { .. }] if text == "answer\n\n"
        ),
        "{shown:?}"
    );
    assert!(spanning.reprinted);
}

/// A repeating reply that was stopped is a notice (§9.9) in the turn.
#[test]
fn a_repeat_cut_is_a_notice() {
    let mut app = turn();
    app.apply(&text_delta("answerLOOP"));
    app.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 4,
    });
    assert_eq!(
        app.reply_so_far.last_response, "answer",
        "`/copy` has no loop"
    );
    // The loop is off the screen; the notice stands for it.
    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [Block::Text { text: shown }, Block::System { text }]
                if shown == "answer"
                    && text == "The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
        ),
        "{:?}",
        app.pending_blocks
    );
}

/// Text, a thought, more text, all printed (the thought settled when the
/// second text began), then a rejection: the printed thought cell does not
/// end the draft, and it stays behind the row.
#[test]
fn a_printed_draft_with_a_thought_inside_is_rejected_whole() {
    let mut app = turn();
    app.apply(&text_delta("First part."));
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    app.apply(&text_delta("Second part."));
    print(&mut app);

    app.apply(&draft_rejected());

    let shown: Vec<&Block> = app
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .chain(app.pending_blocks.iter())
        .collect();
    assert!(
        matches!(
            shown.as_slice(),
            [Block::RejectedDraft { text, .. }, Block::Thinking { .. }]
                if text == "First part.Second part."
        ),
        "{shown:?}"
    );
}

/// The same, with a frame drawn between the notice and the veto (a gate
/// runs between them, so one almost always is): the draft and the notice
/// are printed by then, and the draft is still taken back.
#[test]
fn a_printed_repeat_cut_reply_that_is_then_rejected_is_still_a_draft() {
    let mut app = turn();
    app.apply(&text_delta("answerLOOP"));
    app.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 4,
    });
    print(&mut app);
    assert!(
        app.transcript_cells
            .iter()
            .any(|cell| matches!(cell.block, Block::Text { .. })),
        "the draft is on screen"
    );

    app.apply(&draft_rejected());

    let cells: Vec<&Block> = app
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .collect();
    assert!(
        matches!(
            cells.as_slice(),
            [Block::RejectedDraft { text, .. }, Block::System { .. }]
                if text == "answer"
        ),
        "{cells:?}"
    );
    assert!(app.pending_blocks.is_empty());
    assert!(app.reprinted);
}

/// A cut reply a gate then vetoes is still a draft: the notice that came
/// between does not keep it standing as the answer.
#[test]
fn a_repeat_cut_reply_that_is_then_rejected_is_still_a_draft() {
    let mut app = turn();
    app.apply(&text_delta("answerLOOP"));
    app.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 4,
    });
    app.apply(&draft_rejected());

    let blocks = &app.pending_blocks;
    assert!(
        matches!(
            blocks.as_slice(),
            [Block::RejectedDraft { .. }, Block::System { .. }]
        ),
        "{blocks:?}"
    );
    assert!(
        !blocks
            .iter()
            .any(|block| matches!(block, Block::Text { .. })),
        "no draft is left standing as the answer: {blocks:?}"
    );
}

/// Text, then a thought, then the rejection: the thought streamed after
/// the draft must not hide it, so the draft is still never an answer.
#[test]
fn a_draft_followed_by_a_thought_is_still_rejected_whole() {
    let mut app = turn();
    app.apply(&text_delta("Let me think."));
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    app.apply(&draft_rejected());
    app.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });

    let blocks = &app.pending_blocks;
    assert!(
        matches!(
            blocks.as_slice(),
            [
                Block::RejectedDraft { text, .. },
                Block::Thinking { text: thought, .. },
                Block::System { .. },
            ] if text == "Let me think." && thought == "hmm"
        ),
        "{blocks:?}"
    );
    assert!(
        !blocks
            .iter()
            .any(|block| matches!(block, Block::Text { .. })),
        "the draft is not left standing as the answer: {blocks:?}"
    );
}

/// The real shape of the same turn: a frame draws between the text and
/// the thought, so the draft is already printed when it is rejected. It is
/// reclaimed from the printed cells, and the thought stays behind its row.
#[test]
fn a_printed_draft_followed_by_a_thought_is_still_rejected_whole() {
    let mut app = turn();
    app.apply(&text_delta("Let me think."));
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    print(&mut app);
    assert!(
        app.transcript_cells
            .iter()
            .any(|cell| matches!(cell.block, Block::Text { .. })),
        "the draft is on screen"
    );

    app.apply(&draft_rejected());

    let cells: Vec<&Block> = app
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .collect();
    assert!(
        matches!(
            cells.last(),
            Some(Block::RejectedDraft { text, .. }) if text == "Let me think."
        ),
        "{cells:?}"
    );
    assert!(
        !cells
            .iter()
            .any(|block| matches!(block, Block::Text { .. })),
        "no draft is left standing as the answer: {cells:?}"
    );
    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [Block::Thinking { text, .. }] if text == "hmm"
        ),
        "{:?}",
        app.pending_blocks
    );
    assert!(app.reprinted, "printed rows are replaced by a reflow");
}

#[test]
fn a_rejected_draft_stops_at_the_thought_before_it() {
    let mut app = turn();
    app.apply(&AgentEvent::ThinkingDelta {
        data: "hmm".to_string(),
    });
    app.apply(&text_delta("draft"));

    app.apply(&draft_rejected());

    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [
                Block::Thinking { .. },
                Block::RejectedDraft { text, .. },
            ] if text == "draft"
        ),
        "{:?}",
        app.pending_blocks
    );
    assert!(
        !app.reprinted,
        "nothing printed changed, so nothing is reprinted"
    );
}
