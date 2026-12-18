//! The pane beside the transcript: a job's wait, the Working pane, a narrow pane.

use super::*;

/// The text of the pane's lines, in order.
fn pane_lines(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> Vec<String> {
    cx.update_window(handle.into(), |_, window, _| {
        (0..200usize)
            .map_while(|index| window.try_find(("pane-row", index)))
            .map(|row| row.label().unwrap_or_default().to_string())
            .collect()
    })
    .unwrap()
}

/// The third turn, up to a `wait` on a background job: the thought, a `Run`
/// that sent `just verify` to the background and came back with its job, and
/// a `Wait` that has blocked for 14 s and has heard two stretches of the job's
/// output. The run gives the `Wait` its label as the call starts: it names
/// the job's command.
fn job_wait_turn() -> Vec<Beat> {
    let mut start = run("c1", "just verify");
    if let AgentEvent::ToolStart { args, .. } = &mut start {
        *args = json!({ "command": "just verify", "background": true });
    }
    vec![
        Beat::Events(vec![thought("The edits are in; the gate decides. ")]),
        wait(2_000),
        Beat::Events(vec![start]),
        wait(2_000),
        Beat::Events(vec![AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: json!({
                "code": "ok",
                "summary": "still running as job 1 after 2s, no new output",
                "data": { "job": 1, "output": "" },
            })
            .to_string(),
            held: None,
        }]),
        wait(1_000),
        Beat::Events(vec![
            AgentEvent::ToolStart {
                name: "wait".to_string(),
                label: ToolLabel {
                    verb: "Wait".to_string(),
                    target: agent::model::LabelTarget::Text("for just verify".to_string()),
                },
                args: json!({}),
                call_id: "c2".to_string(),
            },
            AgentEvent::UsageUpdate {
                input_tokens: 6_100,
                output_tokens: 3_100,
            },
        ]),
        wait(9_000),
        Beat::Events(vec![printed(
            "c2",
            "cargo fmt --all --check\n    Checking lulu v0.1.0 (clients/cli)\n    Finished `dev` profile in 6.41s\n",
        )]),
        wait(5_000),
        Beat::Events(vec![printed(
            "c2",
            "cargo clippy --workspace --all-targets\n    Checking lulu-app v0.1.0 (clients/app)\n",
        )]),
    ]
}

/// The job board (§9.6): a `Run` that sent its command to the background
/// wears the `background` tag, and the `Wait` after it names the command,
/// `Wait for just verify`, in the face a `Run`'s command has, with the pane
/// the lines come to.
pub(crate) fn job_wait(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = session(&mut cx, job_wait_turn());
    render_twice(&mut cx, handle);
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    assert_eq!(steps.len(), 2, "the run and the wait: {steps:?}");
    assert_eq!(
        label_of(&mut cx, handle, ("step", steps[0])),
        "Run just verify"
    );
    assert_eq!(
        label_of(&mut cx, handle, ("step", steps[1])),
        "Wait for just verify",
        "the wait names the job it waits for"
    );
    assert!(
        has(&mut cx, handle, ("background-tag", steps[0])),
        "the run that started the job is tagged"
    );
    assert!(
        !has(&mut cx, handle, ("background-tag", steps[1])),
        "the wait is not"
    );
    assert_eq!(
        value_of(&mut cx, handle, ("step", steps[1])),
        "running 14s · output in the pane",
        "a wait sends its output to the pane, as a run does"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-job-wait", dark),
    );
}

/// The job board's pane (§14): 1440 px wide, on the running `Wait`: the
/// job's command at the top of the content, the lines the job has printed
/// since the model last saw its output under it, and a row that opens the
/// `Run` that started the job; that `Run`'s pane in turn links back to the
/// wait.
pub(crate) fn job_wait_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = session_at(&mut cx, 1440., repo(), job_wait_turn(), &[]);
    render_twice(&mut cx, handle);
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    click_on(&mut cx, handle, ("step", steps[1]));
    assert!(cx.update(|cx| session_view.read(cx).pane_open()));
    assert!(
        value_of(&mut cx, handle, "pane-head").ends_with("· turn 3"),
        "the wait is the last step of the third turn"
    );
    let printing = pane_lines(&mut cx, handle);
    assert_eq!(
        printing.first().map(String::as_str),
        Some("$ just verify"),
        "the command of the job the wait is about: {printing:?}"
    );
    assert!(
        printing
            .iter()
            .any(|line| line.contains("Checking lulu-app")),
        "the job's lines stream into the wait's pane: {printing:?}"
    );
    assert!(
        !printing.iter().any(|line| line.contains("No output yet")),
        "{printing:?}"
    );
    assert!(has(&mut cx, handle, "pane-job"), "the link to the run");
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 0usize)),
        "Run: just verify",
        "it names the run that started the job"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-job-wait-pane", dark),
    );

    // The link opens the run, which links back to the wait.
    click_on(&mut cx, handle, ("pane-call", 0usize));
    let started = pane_lines(&mut cx, handle);
    assert_eq!(started.first().map(String::as_str), Some("$ just verify"));
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 0usize)),
        "Wait: for just verify",
        "the run lists the waits on its job"
    );
}

/// The Working board's pane (§14): 1440 px wide,
/// so the pane sits beside the transcript, on the running `Run`: its command
/// and the lines it has printed so far, which the result replaces once the
/// command ends.
pub(crate) fn working_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.push(Beat::Events(vec![
        run("c6", "cargo test -p lulu shell_card"),
        AgentEvent::UsageUpdate {
            input_tokens: 6_100,
            output_tokens: 3_100,
        },
    ]));
    // What the command has printed by the 14th second.
    beats.push(wait(9_000));
    beats.push(Beat::Events(vec![printed(
        "c6",
        "   Compiling lulu v0.1.0 (clients/cli)\n    Finished `test` profile [unoptimized + debuginfo] in 8.62s\n     Running unittests src/main.rs\n",
    )]));
    beats.push(wait(5_000));
    beats.push(Beat::Events(vec![printed(
        "c6",
        "\nrunning 3 tests\ntest tui::shell::tests::shell_card_keys_row ... ok\ntest tui::shell::tests::shell_card_title ... ok\n",
    )]));
    let (handle, session_view) = session_at(&mut cx, 1440., repo(), beats, &[]);
    render_twice(&mut cx, handle);
    assert!(!has(&mut cx, handle, "pane"), "closed until asked");

    a_click_opens_the_running_run(&mut cx, handle, &session_view, out, dark);
    the_arrows_step(&mut cx, handle);
    the_toolbar_steps(&mut cx, handle);
    the_result_replaces_the_lines(&mut cx, handle, &session_view);
    y_copies(&mut cx, handle);
    esc_closes_the_pane(&mut cx, handle, &session_view);
}

/// A click on the running Run opens it in the pane, its printed lines
/// under its command.
fn a_click_opens_the_running_run(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    out: &Path,
    dark: bool,
) {
    // A click on the running Run opens it in the pane.
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let steps = rows_of(cx, handle, "step", count);
    click_on(cx, handle, ("step", steps[2]));
    assert!(cx.update(|cx| session_view.read(cx).pane_open()));
    assert!(has(cx, handle, "pane"));
    assert!(
        has(cx, handle, "transcript"),
        "beside the transcript at 1440 px"
    );
    assert_eq!(
        value_of(cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "the step row and its place among the steps"
    );
    assert_eq!(value_of(cx, handle, "tab-steps"), "17");
    assert_eq!(value_of(cx, handle, "tab-changes"), "0");
    // The command's line and what it has printed, under it: the lines are
    // there while it runs.
    let printing = pane_lines(cx, handle);
    assert_eq!(
        printing.first().map(String::as_str),
        Some("$ cargo test -p lulu shell_card")
    );
    assert!(
        printing.iter().any(|line| line.contains("running 3 tests")),
        "{printing:?}"
    );
    assert!(
        printing
            .iter()
            .any(|line| line.contains("shell_card_title ... ok")),
        "{printing:?}"
    );
    assert!(
        !printing.iter().any(|line| line.contains("test result")),
        "not what it has not printed: {printing:?}"
    );
    assert!(!has(cx, handle, "pane-not-streamed"));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("step", steps[2]))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the row open in the pane is marked in the transcript"
    );
    render_twice(cx, handle);
    capture(
        cx,
        handle,
        out,
        &crate::golden::named("app-working-pane", dark),
    );
}

/// `←` and `→` step along the steps, nothing after the last.
fn the_arrows_step(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    // ← steps back to the edit before it, whose content is its whole diff.
    press(cx, handle, "left");
    assert_eq!(value_of(cx, handle, "pane-head"), "16 of 17 · turn 3");
    assert!(has(cx, handle, "pane-diff"), "an edit shows its whole diff");
    press(cx, handle, "right");
    assert_eq!(value_of(cx, handle, "pane-head"), "17 of 17 · turn 3");
    press(cx, handle, "right");
    assert_eq!(
        value_of(cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "no step after the last"
    );
}

/// The toolbar steps with buttons; the search field is always there.
fn the_toolbar_steps(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    // The toolbar does the same with buttons you can see: no key is named.
    assert!(has(cx, handle, "pane-toolbar"), "the Steps toolbar");
    assert!(!has(cx, handle, "pane-keys"), "no row of keys");
    click_on(cx, handle, "pane-previous");
    assert_eq!(value_of(cx, handle, "pane-head"), "16 of 17 · turn 3");
    click_on(cx, handle, "pane-next");
    assert_eq!(value_of(cx, handle, "pane-head"), "17 of 17 · turn 3");
    click_on(cx, handle, "pane-next");
    assert_eq!(
        value_of(cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "Next step does nothing on the last"
    );
    assert!(
        has(cx, handle, "pane-find"),
        "the search field is always there, with no button to open it"
    );
    assert!(!has(cx, handle, "pane-search"));
    assert!(!has(cx, handle, "pane-place"), "no place while it is empty");
}

/// The run ends: its result takes the lines' place, to read and to search.
fn the_result_replaces_the_lines(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The run ends: its result takes the place of the lines, to read and to
    // search.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![run_end("c6")], cx);
        });
    });
    render_twice(cx, handle);
    let lines = pane_lines(cx, handle);
    assert!(
        lines.iter().any(|line| line.contains("test result: ok")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("running 3 tests")),
        "the result replaced what it had printed: {lines:?}"
    );
    press(cx, handle, "/");
    assert!(
        has(cx, handle, "pane-find"),
        "/ puts the keyboard in the search"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("TEST", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(has(cx, handle, "pane-place"), "its place among the matches");
    press(cx, handle, "escape");
    assert_eq!(
        value_of(cx, handle, "pane-find"),
        "",
        "esc clears the search first"
    );
    assert!(!has(cx, handle, "pane-place"));
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and not the pane"
    );
}

/// `y` and Copy this step copy the content as plain text.
fn y_copies(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    // y copies the content as plain text.
    press(cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(copied.is_some_and(|text| text.contains("test result: ok")));
    assert!(has(cx, handle, "pane-notice"), "and says so");
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
    click_on(cx, handle, "pane-copy");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(
        copied.is_some_and(|text| text.contains("test result: ok")),
        "Copy this step copies it too"
    );
}

/// `esc` closes the pane.
fn esc_closes_the_pane(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // Under 1280 px the pane takes the transcript's place.
    press(cx, handle, "escape");
    assert!(
        !cx.update(|cx| session_view.read(cx).pane_open()),
        "esc closes it"
    );
    assert!(!has(cx, handle, "pane"));
}

/// Expanded, the pane replaces the transcript.
pub(crate) fn narrow_pane(mut cx: HeadlessAppContext) {
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    let (handle, session_view) = session_at(&mut cx, 1100., repo(), beats, &[]);
    render_twice(&mut cx, handle);
    assert!(has(&mut cx, handle, "transcript"));
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.expand(window, cx);
            session_view.set_pane_expanded(true, window, cx);
        });
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(has(&mut cx, handle, "pane"));
    assert!(
        !has(&mut cx, handle, "transcript"),
        "the pane took its place"
    );
    assert!(
        !has(&mut cx, handle, "composer"),
        "expanded, it takes the composer's place too"
    );
}
