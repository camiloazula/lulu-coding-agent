//! Guard-text tests: a shell write is not a read, and a repeat is refused with what it said.

use super::*;

// ── A: a shell line that writes a file is not a read ─────────────────────

/// A program written with a heredoc, run, rewritten with a heredoc and run
/// by the SAME line again: the second run executes. The trial this is from
/// was refused three times with "the result will not change" and ended. The
/// writes were not told they "only read files", and gathered nothing.
#[tokio::test]
async fn a_program_rewritten_with_a_heredoc_runs_again_by_the_same_line() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let first = "cat > prog.sh << 'EOF'\necho first\nexit 3\nEOF";
    let second = "cat > prog.sh << 'EOF'\necho second\nEOF";
    let model = ScriptedModel::new(vec![
        call_turn("w1", "bash", &bash_args(first)),
        call_turn("p1", "bash", &bash_args("sh prog.sh")),
        call_turn("w2", "bash", &bash_args(second)),
        call_turn("p2", "bash", &bash_args("sh prog.sh")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(
            ctx,
            RunRequest::prompt("write the program, run it, fix it, run it"),
        )
        .await
        .expect("the run ends");

    let first_run = result_of(&result.new_messages, "p1");
    assert!(
        first_run.contains("first") && first_run.contains("\"exit\":3"),
        "{first_run}"
    );
    let second_run = result_of(&result.new_messages, "p2");
    assert!(
        second_run.contains("second"),
        "the line ran again: {second_run}"
    );
    assert!(!repeated(&second_run), "{second_run}");
    // A write is not told it only reads.
    for write in ["w1", "w2"] {
        let body = result_of(&result.new_messages, write);
        assert!(!body.contains("inspection_hint"), "{body}");
        assert!(!body.contains("only reads"), "{body}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("prog.sh")).unwrap(),
        "echo second\n"
    );
}

/// A heredoc write gathers nothing and restarts the streak: a streak at the
/// limit, a write by `cat >`, and the same reads again all run, where without
/// the restart the first of them is refused. Counted as a read it would have
/// brought nothing and the streak would never have restarted.
#[tokio::test]
async fn a_heredoc_write_restarts_the_no_progress_streak_and_adds_none() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let limit = NO_PROGRESS_LIMIT as usize;
    let mut turns = stuck_turns("read", limit);
    turns.push(call_turn(
        "w",
        "bash",
        &bash_args("cat > out.txt << 'EOF'\nso far\nEOF"),
    ));
    turns.extend((limit..2 * limit).map(|i| reread("read", i)));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("read everything"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2 * limit + 2);
    assert!(
        results
            .iter()
            .all(|body| !body.contains("found nothing new")),
        "no read was refused: {results:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.txt")).unwrap(),
        "so far\n"
    );
}

// ── B: the repeat guard says what happened, and gives the result back ────

/// An identical read is refused, and the refusal gives back what the first one
/// returned, so a model that needs that number does not ask again.
#[tokio::test]
async fn an_identical_read_is_refused_with_the_earlier_summary() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read notes.md twice"))
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "r1").contains("alpha-marker"));
    assert_eq!(
        result_of(&result.new_messages, "r2"),
        serde_json::json!({
            "code": "error",
            "error": "repeated call: you already made this exact `read` call and nothing has \
                      changed since, so it was not run again. Its result was: FILE notes.md \
                      (lines 1-1 of 1). Use that, or make a different call."
        })
        .to_string()
    );
}

/// For `bash` the earlier result is `exit=N: first line of output`.
#[tokio::test]
async fn a_repeated_command_is_refused_with_its_exit_and_first_line() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("l1", "bash", &bash_args("ls")),
        call_turn("l2", "bash", &bash_args("ls")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("list the files twice"))
        .await
        .expect("the run ends");

    assert_eq!(
        result_of(&result.new_messages, "l2"),
        serde_json::json!({
            "code": "error",
            "error": "repeated call: you already made this exact `bash` call and nothing has \
                      changed since, so it was not run again. Its result was: exit=0: \
                      notes.md. Use that, or make a different call."
        })
        .to_string()
    );
}

/// A `write` of the bytes the file already holds changes nothing: the io tool
/// says so, the file is not touched, the read the model made before it still
/// stands, and the same write again is refused as a repeat, with the result
/// it got. 47 identical writes of one file were a trial.
#[tokio::test]
async fn an_identical_write_is_unchanged_and_the_same_write_again_is_a_repeat() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let before = std::fs::metadata(dir.path().join("notes.md"))
        .unwrap()
        .modified()
        .unwrap();
    let write = write_args("notes.md", "alpha-marker\n");
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("w1", "write", &write),
        call_turn("w2", "write", &write),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("write notes.md as it is"))
        .await
        .expect("the run ends");

    let unchanged = result_of(&result.new_messages, "w1");
    let envelope: serde_json::Value = serde_json::from_str(&unchanged).unwrap();
    assert_eq!(envelope["code"], "ok");
    assert_eq!(
        envelope["summary"],
        "UNCHANGED notes.md: it already has exactly this content"
    );
    assert_eq!(envelope["data"]["created"], false, "{unchanged}");
    assert_eq!(
        result_of(&result.new_messages, "w2"),
        serde_json::json!({
            "code": "error",
            "error": "repeated call: you already made this exact `write` call and nothing has \
                      changed since, so it was not run again. Its result was: UNCHANGED \
                      notes.md: it already has exactly this content. Use that, or make a \
                      different call."
        })
        .to_string()
    );
    // It changed nothing: not the file, and not the read of it.
    assert_eq!(
        std::fs::metadata(dir.path().join("notes.md"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    assert!(
        result_of(&result.new_messages, "r1").contains("alpha-marker"),
        "the read is not superseded by a write that changed nothing"
    );
}

/// An unchanged write is no change for the streak either: it does not start
/// it over, and a read of what the model had read is still refused.
#[tokio::test]
async fn an_identical_write_does_not_restart_the_no_progress_streak() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let limit = NO_PROGRESS_LIMIT as usize;
    let mut turns = stuck_turns("read", limit);
    turns.push(call_turn("w", "write", &write_args(SEEN, &seen_body())));
    turns.push(reread("read", limit));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("read all of it"))
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "w").contains("UNCHANGED"));
    assert!(
        result_of(&result.new_messages, &format!("rr{limit}")).contains("you already have this"),
        "the unchanged write did not restart the streak"
    );
}

/// The notice is given once a streak, and a change starts the next one: five
/// rereads, a real write, a new look and five rereads is two notices, one in
/// each streak.
#[tokio::test]
async fn the_notice_comes_again_in_the_streak_a_change_starts() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let at = NO_PROGRESS_NOTICE_AT as usize;
    let mut turns = stuck_turns("read", at);
    turns.push(call_turn("w", "write", &write_args("new.md", "new\n")));
    turns.push(call_turn("look2", "read", &read_args(SEEN)));
    turns.extend((at..2 * at).map(|i| reread("read", i)));
    turns.push(text_turn("done"));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read it all"))
        .await
        .expect("the run ends");

    // The request that follows the fifth call with nothing new carries the
    // first notice (the history keeps it), and the one that follows the fifth
    // after the write carries a second.
    let requests = requests.lock().unwrap();
    let held: Vec<usize> = requests.iter().map(notices_in).collect();
    let mut expected = vec![0; at + 1];
    expected.extend(vec![1; at + 2]);
    expected.push(2);
    assert_eq!(held, expected);
}
