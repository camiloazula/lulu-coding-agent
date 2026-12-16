//! The pane beside the transcript: a job's wait, the Working and Done panes, a narrow pane.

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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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

    // A click on the running Run opens it in the pane.
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    click_on(&mut cx, handle, ("step", steps[2]));
    assert!(cx.update(|cx| session_view.read(cx).pane_open()));
    assert!(has(&mut cx, handle, "pane"));
    assert!(
        has(&mut cx, handle, "transcript"),
        "beside the transcript at 1440 px"
    );
    assert_eq!(
        value_of(&mut cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "the step row and its place among the steps"
    );
    assert_eq!(value_of(&mut cx, handle, "tab-steps"), "17");
    assert_eq!(value_of(&mut cx, handle, "tab-changes"), "0");
    // The command's line and what it has printed, under it: the lines are
    // there while it runs.
    let printing = pane_lines(&mut cx, handle);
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
    assert!(!has(&mut cx, handle, "pane-not-streamed"));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("step", steps[2]))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the row open in the pane is marked in the transcript"
    );
    render_twice(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-working-pane", dark),
    );

    // ← steps back to the edit before it, whose content is its whole diff.
    press(&mut cx, handle, "left");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "16 of 17 · turn 3");
    assert!(
        has(&mut cx, handle, "pane-diff"),
        "an edit shows its whole diff"
    );
    press(&mut cx, handle, "right");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "17 of 17 · turn 3");
    press(&mut cx, handle, "right");
    assert_eq!(
        value_of(&mut cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "no step after the last"
    );

    // The toolbar does the same with buttons you can see: no key is named.
    assert!(has(&mut cx, handle, "pane-toolbar"), "the Steps toolbar");
    assert!(!has(&mut cx, handle, "pane-keys"), "no row of keys");
    click_on(&mut cx, handle, "pane-previous");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "16 of 17 · turn 3");
    click_on(&mut cx, handle, "pane-next");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "17 of 17 · turn 3");
    click_on(&mut cx, handle, "pane-next");
    assert_eq!(
        value_of(&mut cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "Next step does nothing on the last"
    );
    assert!(
        has(&mut cx, handle, "pane-find"),
        "the search field is always there, with no button to open it"
    );
    assert!(!has(&mut cx, handle, "pane-search"));
    assert!(
        !has(&mut cx, handle, "pane-place"),
        "no place while it is empty"
    );

    // The run ends: its result takes the place of the lines, to read and to
    // search.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![run_end("c6")], cx);
        });
    });
    render_twice(&mut cx, handle);
    let lines = pane_lines(&mut cx, handle);
    assert!(
        lines.iter().any(|line| line.contains("test result: ok")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("running 3 tests")),
        "the result replaced what it had printed: {lines:?}"
    );
    press(&mut cx, handle, "/");
    assert!(
        has(&mut cx, handle, "pane-find"),
        "/ puts the keyboard in the search"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("TEST", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, "pane-place"),
        "its place among the matches"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(
        value_of(&mut cx, handle, "pane-find"),
        "",
        "esc clears the search first"
    );
    assert!(!has(&mut cx, handle, "pane-place"));
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and not the pane"
    );

    // y copies the content as plain text.
    press(&mut cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(copied.is_some_and(|text| text.contains("test result: ok")));
    assert!(has(&mut cx, handle, "pane-notice"), "and says so");
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
    click_on(&mut cx, handle, "pane-copy");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(
        copied.is_some_and(|text| text.contains("test result: ok")),
        "Copy this step copies it too"
    );

    // Under 1280 px the pane takes the transcript's place.
    press(&mut cx, handle, "escape");
    assert!(
        !cx.update(|cx| session_view.read(cx).pane_open()),
        "esc closes it"
    );
    assert!(!has(&mut cx, handle, "pane"));
}

/// The Done board's pane (§14): the footer's `2
/// files changed` opens the Changes tab on the first file, its diff against
/// the base under the rows, and Open in editor, Revert file and Commit 2
/// files…. Revert asks first; Commit opens its dialog with the files checked.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn done_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    let (handle, session_view) = session_at(&mut cx, 1440., repo(), beats, &[]);
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_changes(
                vec![
                    changed("clients/cli/src/tui/shell.rs", 1, 1),
                    changed("clients/cli/src/tui/tests.rs", 2, 2),
                ],
                cx,
            );
            session_view.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "clients/cli/src/tui/shell.rs".to_string(),
                    base: Some(KEYS_BEFORE.as_bytes().to_vec()),
                    current: Some(KEYS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside::default(),
                },
                cx,
            );
        });
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!has(&mut cx, handle, "pane"));

    click_on(&mut cx, handle, "files-changed");
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "the footer's link opens the pane"
    );
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_tab()),
        lulu_app::views::Tab::Changes
    );
    assert_eq!(value_of(&mut cx, handle, "tab-changes"), "2");
    assert_eq!(value_of(&mut cx, handle, ("change", 0usize)), "M +1 −1");
    assert_eq!(value_of(&mut cx, handle, ("change", 1usize)), "M +2 −2");
    assert!(
        has(&mut cx, handle, ("pane-diff", 0usize)),
        "the first file opens with its diff"
    );
    assert!(
        !has(&mut cx, handle, ("pane-diff", 1usize)),
        "the others are shut"
    );
    // What is done to every file is on the toolbar; what is done to one, in
    // its row's `…` menu, shut until asked.
    assert!(has(&mut cx, handle, "pane-toolbar"), "the Changes toolbar");
    for button in ["revert-all", "commit"] {
        assert!(has(&mut cx, handle, button), "{button}");
    }
    assert!(has(&mut cx, handle, ("change-menu", 1usize)));
    assert!(!has(&mut cx, handle, "revert-file"), "no menu yet");
    render_twice(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        if dark {
            "app-done-pane-dark"
        } else {
            "app-done-pane-light"
        },
    );

    // A press on a row opens its diff too: two at once; again, it shuts.
    click_on(&mut cx, handle, ("change", 1usize));
    assert!(has(&mut cx, handle, ("change", 1usize)));
    assert!(cx.update(|cx| session_view
        .read(cx)
        .file_expanded("clients/cli/src/tui/tests.rs")));
    assert!(cx.update(|cx| session_view
        .read(cx)
        .file_expanded("clients/cli/src/tui/shell.rs")));
    click_on(&mut cx, handle, ("change", 1usize));
    assert!(!cx.update(|cx| session_view
        .read(cx)
        .file_expanded("clients/cli/src/tui/tests.rs")));

    // ↓ chooses the next file for the keys and the menu.
    press(&mut cx, handle, "down");
    assert_eq!(
        cx.update(|cx| session_view.read(cx).chosen_file().map(ToString::to_string)),
        Some("clients/cli/src/tui/tests.rs".to_string())
    );
    press(&mut cx, handle, "up");

    // The filter, drawn as the sessions' search, narrows the files: `/` puts
    // the keyboard in it, `esc` clears it and gives every file back.
    assert!(has(&mut cx, handle, "changes-filter"), "always there");
    assert!(
        !has(&mut cx, handle, "changes-place"),
        "nothing counted yet"
    );
    press(&mut cx, handle, "/");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("TESTS", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(value_of(&mut cx, handle, "changes-place"), "1 of 2");
    assert!(
        !has(&mut cx, handle, ("change", 0usize)),
        "shell.rs left out"
    );
    assert!(has(&mut cx, handle, ("change", 1usize)), "tests.rs kept");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("x", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, "changes-none"),
        "it says when none match"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(value_of(&mut cx, handle, "changes-filter"), "");
    assert!(
        has(&mut cx, handle, ("change", 0usize)),
        "every file is back"
    );
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and the pane stays"
    );

    // The `…` menu holds Open in editor, Revert file… and Copy path.
    click_on(&mut cx, handle, ("change-menu", 0usize));
    for item in ["open-in-editor", "revert-file", "copy-path"] {
        assert!(has(&mut cx, handle, item), "{item}");
    }
    // Revert asks before it does anything.
    click_on(&mut cx, handle, "revert-file");
    assert!(has(&mut cx, handle, "revert-confirm"), "it asks");
    assert!(!has(&mut cx, handle, "revert-file"), "the menu shut");
    assert!(
        !has(&mut cx, handle, "revert-discards"),
        "only the session's own changes are put back: nothing to warn of"
    );
    click_on(&mut cx, handle, "revert-cancel");
    assert!(
        !has(&mut cx, handle, "revert-ask"),
        "cancelled: nothing happened"
    );
    // A change made in an editor between the session's read and its first
    // write goes with the revert: the question says so before it asks.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "clients/cli/src/tui/shell.rs".to_string(),
                    base: Some(KEYS_BEFORE.as_bytes().to_vec()),
                    current: Some(KEYS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside {
                        before_first_write: true,
                        since_last_write: false,
                    },
                },
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    click_on(&mut cx, handle, ("change-menu", 0usize));
    click_on(&mut cx, handle, "revert-file");
    assert!(has(&mut cx, handle, "revert-discards"), "it says what goes");
    assert!(has(&mut cx, handle, "revert-confirm"));
    click_on(&mut cx, handle, "revert-cancel");
    // Revert all asks too, and names what each file would also lose.
    click_on(&mut cx, handle, "revert-all");
    assert!(has(&mut cx, handle, "revert-confirm"), "it asks");
    assert!(has(&mut cx, handle, "revert-discards"), "it says what goes");
    click_on(&mut cx, handle, "revert-cancel");

    // Commit opens its dialog, every file checked.
    click_on(&mut cx, handle, "commit");
    assert!(has(&mut cx, handle, "commit-dialog"));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("commit-file", 1usize))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true)
    );
    click_on(&mut cx, handle, ("commit-file", 1usize));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("commit-file", 1usize))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(false),
        "a file can be left out"
    );
    // Without a message nothing is committed, and it says why.
    click_on(&mut cx, handle, "commit-go");
    assert!(has(&mut cx, handle, "commit-error"));
    capture(
        &mut cx,
        handle,
        out,
        if dark {
            "app-commit-dialog-dark"
        } else {
            "app-commit-dialog-light"
        },
    );
    press(&mut cx, handle, "escape");
    assert!(
        !has(&mut cx, handle, "commit-dialog"),
        "esc cancels the dialog"
    );
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and leaves the pane"
    );

    // ⇧⌘O closes the pane, and opens it again where it was.
    cx.update(lulu_app::keymap::bind);
    press(&mut cx, handle, "cmd-shift-o");
    assert!(!cx.update(|cx| session_view.read(cx).pane_open()));
    press(&mut cx, handle, "cmd-shift-o");
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_tab()),
        lulu_app::views::Tab::Changes
    );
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
