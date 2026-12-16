//! The guide guard. The system prompt only names the project guide, and a weak
//! model skips a prompt rule to read it, so the first change of a session is
//! refused until the guide has been read. The refusal names the file and never
//! carries its text.

use super::stable_prefix::workspace_with_a_guide;
use super::*;

const GUIDE_MARKER: &str = "Guide-marker";

fn write_args() -> String {
    serde_json::json!({ "path": "out.txt", "content": "done\n" }).to_string()
}

#[tokio::test]
async fn the_first_write_waits_for_the_guide_and_then_runs() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        call_turn("r1", "read", &read_args("CLAUDE.md")),
        call_turn("w2", "write", &write_args()),
        text_turn("written"),
    ]);
    let requests = model.requests.clone();

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(
        results[0].contains("denied: read the project guide `CLAUDE.md`"),
        "{}",
        results[0]
    );
    assert!(
        !results[0].contains(GUIDE_MARKER),
        "the refusal names the file, not its text: {}",
        results[0]
    );
    assert!(
        results[1].contains(GUIDE_MARKER),
        "the guide reaches the model as its own read: {}",
        results[1]
    );
    assert!(
        dir.path().join("out.txt").exists(),
        "the write after the read ran: {}",
        results[2]
    );
    // The guide is never in the system message, before or after the guard.
    for request in requests.lock().expect("requests").iter() {
        assert!(
            !request.messages[0].text_content().contains(GUIDE_MARKER),
            "the system message holds no guide text"
        );
    }
}

#[tokio::test]
async fn reading_the_guide_through_bash_does_not_unlock_a_write() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        // A line that is only `cat CLAUDE.md` is run as a `read` of it; a
        // pipe keeps it a shell line.
        call_turn("b1", "bash", r#"{"command":"cat CLAUDE.md | head -n 50"}"#),
        call_turn("w1", "write", &write_args()),
        text_turn("could not write"),
    ]);

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[1].contains("denied: read the project guide"),
        "{}",
        results[1]
    );
    assert!(!dir.path().join("out.txt").exists());
}

#[tokio::test]
async fn a_second_turn_of_the_session_is_not_asked_again() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let first = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("CLAUDE.md")),
        text_turn("read it"),
    ]);
    let history = runner_with(first, &dir, vec![capability.clone()])
        .run_request(ctx.clone(), RunRequest::prompt("look at the guide"))
        .await
        .expect("the run ends")
        .new_messages;
    let second = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        text_turn("written"),
    ]);

    let result = runner_with(second, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt").history(&history))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(dir.path().join("out.txt").exists(), "{results:?}");
}

#[tokio::test]
async fn a_workspace_with_no_guide_writes_at_once() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let capability = capability_workspace_context::register();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    capability.configure(&config::Config::default());
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        text_turn("written"),
    ]);

    runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt"))
        .await
        .expect("the run ends");

    assert!(dir.path().join("out.txt").exists());
}

/// A guide hold still counts as a call: the same write sent again with
/// nothing between is stopped as a repeat, as any refused call is.
#[tokio::test]
async fn a_write_held_for_the_guide_and_resent_unchanged_is_still_a_repeat() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        call_turn("w2", "write", &write_args()),
        text_turn("could not write"),
    ]);

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[0].contains("denied: read the project guide"),
        "{results:?}"
    );
    assert!(repeated(&results[1]), "{results:?}");
    assert!(!dir.path().join("out.txt").exists());
}

/// Held edits do not build the streak that asks for a read of the file: after
/// the guide is read the edit runs.
#[tokio::test]
async fn edits_held_for_the_guide_do_not_make_an_edit_retry() {
    let (dir, ctx) = workspace(&[
        ("CLAUDE.md", "Guide-marker: be careful.\n"),
        ("notes.md", "alpha-marker\n"),
    ]);
    set_session_mode(&ctx, Mode::Bypass);
    let capability = capability_workspace_context::register();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    capability.configure(&cfg);
    let edit = |new: &str| {
        serde_json::json!({
            "path": "notes.md",
            "old_str": "alpha-marker",
            "new_str": new,
        })
        .to_string()
    };
    let model = ScriptedModel::new(vec![
        call_turn("r0", "read", &read_args("notes.md")),
        call_turn("e1", "edit", &edit("one-marker")),
        call_turn("e2", "edit", &edit("two-marker")),
        call_turn("e3", "edit", &edit("three-marker")),
        call_turn("r1", "read", &read_args("CLAUDE.md")),
        call_turn("e4", "edit", &edit("beta-marker")),
        text_turn("changed"),
    ]);

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("change alpha to beta in notes.md"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    for held in &results[1..4] {
        assert!(held.contains("denied: read the project guide"), "{held}");
        assert!(!repeated(held), "{held}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).expect("fixture"),
        "beta-marker\n",
        "{results:?}"
    );
}

/// A change under a folder with its own guide is held for both the root guide
/// and the nearer one, in one refusal that names them; reading the two lets it
/// run.
#[tokio::test]
async fn a_nested_guide_is_asked_for_with_the_root_one_in_one_refusal() {
    let (dir, ctx) = workspace(&[("CLAUDE.md", "Root-marker.\n")]);
    std::fs::create_dir(dir.path().join("svc")).expect("a subfolder");
    std::fs::write(dir.path().join("svc/CLAUDE.md"), "Nested-marker.\n").expect("its guide");
    set_session_mode(&ctx, Mode::Bypass);
    let capability = capability_workspace_context::register();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    capability.configure(&cfg);
    let args = serde_json::json!({ "path": "svc/out.txt", "content": "done\n" }).to_string();
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &args),
        call_turn("r1", "read", &read_args("CLAUDE.md")),
        call_turn("w2", "write", &args),
        call_turn("r2", "read", &read_args("svc/CLAUDE.md")),
        call_turn("w3", "write", &args),
        text_turn("written"),
    ]);

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create svc/out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[0].contains("`CLAUDE.md` and `svc/CLAUDE.md`"),
        "{}",
        results[0]
    );
    assert!(
        results[2].contains("svc/CLAUDE.md") && !results[2].contains("`CLAUDE.md` and"),
        "only the nested one is left: {}",
        results[2]
    );
    assert!(dir.path().join("svc/out.txt").exists(), "{results:?}");
}

/// A refusal that the model fixes by reading is not a repeat when the same call
/// comes again: the grounding read-before-edit gate is the same case.
#[tokio::test]
async fn an_edit_refused_until_the_file_is_read_runs_when_sent_again_after_the_read() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let edit = serde_json::json!({
        "path": "notes.md",
        "old_str": "alpha-marker",
        "new_str": "beta-marker",
    })
    .to_string();
    let model = ScriptedModel::new(vec![
        call_turn("e1", "edit", &edit),
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("e2", "edit", &edit),
        text_turn("changed"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("change alpha to beta in notes.md"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[0].contains("denied: read `notes.md`"),
        "{results:?}"
    );
    assert!(!repeated(&results[2]), "{results:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).expect("fixture"),
        "beta-marker\n"
    );
}

/// A name the model borrows from its training (`create_file`) runs as `write`,
/// so the guard must see it as `write` too.
#[tokio::test]
async fn a_write_under_a_borrowed_name_is_refused_like_a_write() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "create_file", &write_args()),
        text_turn("could not write"),
    ]);

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[0].contains("denied: read the project guide"),
        "{results:?}"
    );
    assert!(!dir.path().join("out.txt").exists());
}

/// A model whose reading has been stopped (a streak of calls that found
/// nothing new) is told to make its change, and the guard asks it to read the
/// guide first: that one read must still be possible, offered and run.
#[tokio::test]
async fn a_stopped_gathering_still_lets_the_guide_be_read() {
    let guide = format!("{GUIDE_MARKER}: gates first.\n");
    let (dir, ctx) = seen_workspace(&[("CLAUDE.md", &guide)]);
    set_session_mode(&ctx, Mode::Bypass);
    let capability = capability_workspace_context::register();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    capability.configure(&cfg);
    let stop = NO_PROGRESS_STOP as usize;
    let mut turns = stuck_turns("read", stop);
    turns.push(call_turn("w1", "write", &write_args()));
    turns.push(call_turn("g1", "read", &read_args("CLAUDE.md")));
    turns.push(call_turn("w2", "write", &write_args()));
    turns.push(text_turn("written"));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("summarise, then create out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), stop + 4, "{results:?}");
    assert!(
        results[stop + 1].contains("denied: read the project guide"),
        "{}",
        results[stop + 1]
    );
    assert!(
        results[stop + 2].contains(GUIDE_MARKER),
        "the guide was read although gathering was stopped: {}",
        results[stop + 2]
    );
    assert!(dir.path().join("out.txt").exists(), "{results:?}");
    // The request after the refusal still offers `read`, the one before it
    // did not; the guide was something new, so the one after it offers it too.
    let sent = requests.lock().expect("requests").clone();
    assert!(!offers_read(&sent[stop + 1]), "the streak closed gathering");
    assert!(offers_read(&sent[stop + 2]), "a refusal reopens it");
    assert!(offers_read(&sent[stop + 3]), "the guide was new");
}

/// The `off` profile: a workspace with a guide gets no guide in its prompt and
/// no guide guard, so the first write runs at once and the guide text never
/// reaches the model.
#[tokio::test]
async fn the_off_profile_holds_no_write_and_names_no_guide() {
    let (dir, ctx) = workspace(&[("CLAUDE.md", &format!("{GUIDE_MARKER}: gates first.\n"))]);
    set_session_mode(&ctx, Mode::Bypass);
    let capability = capability_workspace_context::register();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Off);
    capability.configure(&cfg);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        text_turn("written"),
    ]);
    let requests = model.requests.clone();

    let result = runner_with(model, &dir, vec![capability])
        .run_request(ctx, RunRequest::prompt("create out.txt"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(dir.path().join("out.txt").exists(), "{results:?}");
    for request in requests.lock().expect("requests").iter() {
        let system = request.messages[0].text_content();
        assert!(system.contains("# Workspace context"), "{system}");
        assert!(!system.to_lowercase().contains("project guide"), "{system}");
        assert!(!system.contains(GUIDE_MARKER), "{system}");
    }
}
