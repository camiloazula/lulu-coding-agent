//! Bad-model tests of the no-progress guard: rereads end; new files, writes and listings pass.

use super::*;

/// A model that reads on and on, each call asked another way for the same
/// lines, then answers: the rereads run until the limit, then are refused
/// before they run, the tools stay offered up to the stop and go there, and
/// the notice comes once at two thirds of the limit.
#[tokio::test]
async fn rereading_the_same_lines_ends_in_an_answer() {
    let (dir, ctx) = seen_workspace(&[]);
    // Two calls past the stop: a third would end the run (below).
    let rereads = NO_PROGRESS_STOP as usize + 2;
    let mut turns = stuck_turns("read", rereads);
    turns.push(text_turn("Here is what I found."));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("Here is what I found.".into()));
    let limit = NO_PROGRESS_LIMIT as usize;
    let stop = NO_PROGRESS_STOP as usize;
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), rereads + 1);
    assert!(
        results[0].contains("line-30"),
        "the first look: {}",
        results[0]
    );
    // Reread `i` follows `i` calls with nothing new: it runs while that is
    // short of the limit, is refused before it runs from there, and is
    // refused whole once the streak reached the stop.
    for (i, body) in results[1..].iter().enumerate() {
        let said = if i < limit {
            None
        } else if i < stop {
            Some(no_progress_refusal(i))
        } else {
            Some(gathering_stopped_refusal(i))
        };
        match said {
            None => assert!(body.contains("line-"), "call {i}: {body}"),
            // A failure the model has answered is cut to its first 199
            // bytes, which hold the whole of both texts.
            Some(said) => assert!(body.contains(&said), "call {i}: {body}"),
        }
    }

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), rereads + 2);
    // Request `k` precedes call `k - 1` of the rereads: it follows `k - 1`
    // calls with nothing new. The tools stay offered at the limit, so the
    // tool list and the prompt cache are kept, and go at the stop.
    assert!(requests[..=stop].iter().all(offers_read));
    assert!(!requests[stop + 1..].iter().any(offers_read));
    assert!(requests[stop + 1..]
        .iter()
        .all(|request| request.tools.iter().any(|tool| tool.name == "edit")));
    // The notice: in no request before the one that follows the fifth call
    // with nothing new, and once in every request after it, never twice.
    let notice_at = NO_PROGRESS_NOTICE_AT as usize;
    assert_eq!(notice_at, 5, "two thirds of the limit of 8");
    assert!(requests[..=notice_at]
        .iter()
        .all(|request| notices_in(request) == 0));
    assert!(requests[notice_at + 1..]
        .iter()
        .all(|request| notices_in(request) == 1));
    assert!(
        !requests.iter().any(|request| request
            .messages
            .iter()
            .any(|message| message.text_content().contains("Stop gathering"))),
        "the old nudge at eight calls is gone"
    );
}

/// A model that goes on reading after the stop, told three times that
/// reading is off, ends the run there, with the error of a model that
/// re-sends what was refused, and not at the iteration cap.
#[tokio::test]
async fn a_model_that_goes_on_reading_after_the_stop_ends_the_run() {
    let (dir, ctx) = seen_workspace(&[]);
    let stop = NO_PROGRESS_STOP as usize;
    let refused = REFUSED_CALL_STREAK_LIMIT as usize;
    // Far more than the run takes before it ends.
    let model = ScriptedModel::new(stuck_turns("read", stop + 3 * refused));
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file"))
        .await
        .expect("the run ends");

    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(ending) if ending.reason == IncompleteReason::RepeatLoop
        ),
        "{:?}",
        result.end
    );
    // The first look, the rereads that ran or were refused short of the stop,
    // the calls past the stop up to the last that was counted, and the two
    // requests for the report: the model that calls a tool for the second
    // time is given none of its own.
    assert_eq!(requests.lock().unwrap().len(), 1 + stop + refused + 2);
}

/// A write starts the streak over: after it every file is new again, so a
/// read of what the model had read runs, where it would have been refused.
#[tokio::test]
async fn a_write_restarts_the_no_progress_streak() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let limit = NO_PROGRESS_LIMIT as usize;
    let mut turns = stuck_turns("read", limit);
    turns.push(call_turn(
        "w1",
        "write",
        r#"{"path":"summary.md","content":"so far\n"}"#,
    ));
    turns.push(reread("read", limit));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), limit + 3);
    assert!(
        dir.path().join("summary.md").exists(),
        "the write ran: {}",
        results[limit + 1]
    );
    let last = results.last().expect("the read after the write");
    assert!(last.contains("line-15"), "{last}");
    assert_eq!(result.end, RunEnd::Output("done".into()));
}

/// A review that pages through many files and many pages of each is never
/// refused, however long it is: every call brings something new.
#[tokio::test]
async fn a_read_only_review_of_new_files_and_pages_is_never_refused() {
    let files: Vec<(String, String)> = (0..12)
        .map(|i| {
            let lines = numbered_lines(&format!("file-{i} "), 300);
            (format!("f{i}.md"), lines)
        })
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    let ranged = |i: usize, from: usize, to: usize| {
        let args = serde_json::json!({
            "path": format!("f{i}.md"), "start_line": from, "end_line": to
        });
        call_turn(&format!("p{i}-{from}"), "read", &args.to_string())
    };
    // Three pages of every file, and a search for each: 48 calls, twice what
    // a budget of 24 allowed.
    let mut turns: Vec<_> = Vec::new();
    for i in 0..12 {
        turns.extend([
            ranged(i, 1, 100),
            ranged(i, 101, 200),
            ranged(i, 201, 300),
            call_turn(
                &format!("s{i}"),
                "text_search",
                &serde_json::json!({ "pattern": format!("file-{i} line-7$") }).to_string(),
            ),
        ]);
    }
    let calls = turns.len();
    turns.push(text_turn("Here is the review."));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("review every file"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("Here is the review.".into()));
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), calls);
    assert!(
        results
            .iter()
            .all(|body| !body.contains("found nothing new")),
        "nothing was refused: {:?}",
        results.iter().find(|body| body.contains("nothing new"))
    );
    let requests = requests.lock().unwrap();
    assert!(requests.iter().all(offers_read));
    assert!(requests.iter().all(|request| notices_in(request) == 0));
}

/// The sequence of the session this rule came from: six reads of maps and
/// the guide, three misses, three `find` lines, twelve reads of ten files
/// with two second pages, then a read of lines 101 to 237 of one more. Every
/// call runs, and the longest streak is the three misses.
#[tokio::test]
async fn the_session_that_was_refused_runs_every_call() {
    let body = |name: &str| numbered_lines(&format!("{name} "), 300);
    let names: Vec<String> = (0..11).map(|i| format!("mod{i}.rs")).collect();
    let mut files: Vec<(String, String)> = names
        .iter()
        .map(|name| (name.clone(), body(name)))
        .collect();
    files.extend((0..6).map(|i| (format!("map{i}.md"), body(&format!("map{i}")))));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    set_session_mode(&ctx, Mode::Bypass);
    let read = |id: &str, args: serde_json::Value| call_turn(id, "read", &args.to_string());
    let mut turns = Vec::new();
    // The guide and five maps.
    for i in 0..6 {
        turns.push(read(
            &format!("m{i}"),
            serde_json::json!({"path": format!("map{i}.md")}),
        ));
    }
    // Three files that are not there, and three `find` lines to find out.
    for i in 0..3 {
        turns.push(read(
            &format!("x{i}"),
            serde_json::json!({"path": format!("guess{i}.rs")}),
        ));
    }
    for i in 0..3 {
        turns.push(call_turn(
            &format!("f{i}"),
            "bash",
            &bash_args(&format!("find . -name 'mod{i}*'")),
        ));
    }
    // Twelve reads of ten files, two of them a second page.
    for (i, name) in names[..10].iter().enumerate() {
        turns.push(read(&format!("a{i}"), serde_json::json!({"path": name})));
        if i < 2 {
            turns.push(read(
                &format!("b{i}"),
                serde_json::json!({"path": name, "start_line": 101, "end_line": 250}),
            ));
        }
    }
    // The twenty-fifth read of the session.
    turns.push(read(
        "last",
        serde_json::json!({"path": names[10], "start_line": 101, "end_line": 237}),
    ));
    let calls = turns.len();
    assert_eq!(calls, 6 + 3 + 3 + 12 + 1);
    turns.push(text_turn("Here is the review."));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("review the project"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), calls);
    assert!(
        results.iter().all(|body| !body.contains("nothing new")),
        "nothing was refused"
    );
    let last = results.last().expect("the last read");
    assert!(last.contains("mod10.rs line-237"), "{last}");
}

/// Directories of one layout are each something new: listing every sibling
/// crate of a workspace is never refused, nor stopped.
#[tokio::test]
async fn listing_sibling_directories_of_one_layout_is_never_refused() {
    let (dir, ctx) = workspace(&[]);
    let crates = 2 * NO_PROGRESS_STOP as usize + 1;
    for n in 0..crates {
        let krate = dir.path().join(format!("crates/c{n}"));
        std::fs::create_dir_all(krate.join("src")).expect("make the crate");
        std::fs::write(krate.join("Cargo.toml"), "[package]\n").expect("write");
        std::fs::write(krate.join("src/lib.rs"), "\n").expect("write");
    }
    let mut turns: Vec<_> = (0..crates)
        .map(|n| {
            call_turn(
                &format!("d{n}"),
                "read",
                &read_args(&format!("crates/c{n}")),
            )
        })
        .collect();
    turns.push(text_turn("They are alike."));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("compare the crates"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("They are alike.".into()));
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), crates);
    assert!(
        results.iter().all(|body| body.contains("Cargo.toml")),
        "every listing ran: {:?}",
        results.iter().find(|body| !body.contains("Cargo.toml"))
    );
    let requests = requests.lock().unwrap();
    assert!(requests.iter().all(offers_read));
    assert!(requests.iter().all(|request| notices_in(request) == 0));
}
