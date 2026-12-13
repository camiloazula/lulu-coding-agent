//! The review pane against the real agent (`app.md` §14): a fake model
//! writes three files through the io capability's tools, then the pane's
//! Changes tab lists them from the io record; Revert file removes the file a
//! session created and shows as a step in the transcript; Commit commits only
//! the files checked, through the shell backend, and shows as a `Run` step.
//! It continues the live test's session (one agent per process).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use agent::turn::{Block, ToolStatus};
use capability_permission::Mode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, HeadlessAppContext};
use lulu_app::views::{SessionView, Tab};
use serde_json::json;

use super::live::LiveWindow;
use super::live::DEADLINE;

/// What the fake model does next in the review test.
#[derive(Clone, Copy)]
pub(crate) enum Step {
    /// Read the two files it will change.
    Read,
    /// Write three files.
    Write,
    /// Run a command that prints a line, waits, and prints another.
    Slow,
}

/// The step the fake model takes for `messages` when a message of the person's
/// asks for the slow command and no tool has answered it yet. (The agent adds
/// context after a tool's result, some of it quoting the message, so the first
/// message that asks is the one.)
pub(crate) fn slow_command_step(messages: &[serde_json::Value]) -> Option<Step> {
    let asked = messages.iter().position(|message| {
        message["role"] == "user"
            && message["content"]
                .as_str()
                .is_some_and(|text| text.contains("run the slow command"))
    })?;
    let answered = messages[asked..]
        .iter()
        .filter(|message| message["role"] == "tool")
        .count();
    (answered == 0).then_some(Step::Slow)
}

/// The fake model's answer for `step`: tool calls, streamed.
pub(crate) fn stream(step: Step) -> String {
    let call = |index: usize, id: &str, name: &str, args: serde_json::Value| {
        json!({
            "index": index,
            "id": id,
            "type": "function",
            "function": {"name": name, "arguments": args.to_string()},
        })
    };
    let write = |index: usize, id: &str, path: &str, content: &str| {
        call(
            index,
            id,
            "write",
            json!({"path": path, "content": content}),
        )
    };
    let calls = match step {
        Step::Read => vec![
            call(0, "call_ra", "read", json!({"path": "a.txt"})),
            call(1, "call_rd", "read", json!({"path": "d.txt"})),
        ],
        Step::Write => vec![
            write(0, "call_a", "a.txt", "two\n"),
            write(1, "call_d", "d.txt", "y\n"),
            write(2, "call_b", "b.txt", "new\n"),
        ],
        Step::Slow => vec![call(
            0,
            "call_slow",
            "bash",
            json!({"command": "echo first-line; sleep 4; echo last-line", "timeout": 20}),
        )],
    };
    let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
        json!({
            "id": "c",
            "object": "chat.completion.chunk",
            "model": "fake",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        })
    };
    let mut end = chunk(json!({}), json!("tool_calls"));
    end["usage"] = json!({"prompt_tokens": 0, "completion_tokens": 30, "total_tokens": 30});
    [chunk(json!({"tool_calls": calls}), json!(null)), end]
        .into_iter()
        .map(|event| format!("data: {event}\n\n"))
        .chain(["data: [DONE]\n\n".to_string()])
        .collect()
}

fn git(workspace: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Lulu Test",
            "-c",
            "user.email=test@lulu.invalid",
        ])
        .args(args)
        .current_dir(workspace)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn wait(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    what: &str,
    ws: &Entity<SessionView>,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        assert!(
            started.elapsed() < DEADLINE,
            "timed out waiting for {what}: {}",
            describe(cx, ws)
        );
    }
}

/// What the transcript and the record hold, for a timeout to say.
fn describe(cx: &mut HeadlessAppContext, ws: &Entity<SessionView>) -> String {
    cx.update(|cx| {
        let state = ws.read(cx);
        let turns = state.conversation.turns();
        let last: Vec<String> = turns
            .last()
            .map(|turn| {
                turn.blocks
                    .iter()
                    .map(|block| match block {
                        Block::ToolCall {
                            name,
                            status,
                            result,
                            ..
                        } => {
                            format!(
                                "{name} {status:?} {:?}",
                                result
                                    .as_deref()
                                    .map(|r| r.chars().take(160).collect::<String>())
                            )
                        }
                        other => format!("{other:?}").chars().take(120).collect(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        format!(
            "running {}, {} turns, {} change rows, last turn {last:#?}",
            state.conversation.running(),
            turns.len(),
            state.change_rows().len()
        )
    })
}

/// The last step the transcript holds named `name`, with its status.
fn step_named(
    cx: &mut HeadlessAppContext,
    ws: &Entity<SessionView>,
    name: &str,
) -> Option<ToolStatus> {
    cx.update(|cx| {
        ws.read(cx)
            .conversation
            .turns()
            .iter()
            .flat_map(|turn| turn.blocks.iter())
            .filter_map(|block| match block {
                Block::ToolCall {
                    name: step, status, ..
                } if step == name => Some(*status),
                _ => None,
            })
            .next_back()
    })
}

/// Let a setting just chosen reach the agent: the window sends it from a task
/// of its own (it may first reserve the session's id), and the next op must not
/// overtake it.
fn settle(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

/// Choose `path` and open its `…` menu, where Revert file… is.
fn menu_of(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    ws: &Entity<SessionView>,
    path: &str,
) {
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.choose_file(path, cx);
            ws.open_file_menu(path, None, cx);
        });
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn then_review_the_changes(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let ws = &live.ws;
    let workspace = live.workspace.as_path();
    // A repository holding two files the model will then change.
    git(workspace, &["init", "-q"]);
    // The commit the pane makes runs in this repository and uses its settings,
    // never the machine's identity or signing.
    for (key, value) in [
        ("user.name", "Lulu Test"),
        ("user.email", "test@lulu.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(workspace, &["config", key, value]);
    }
    std::fs::write(workspace.join("a.txt"), "one\n").unwrap();
    std::fs::write(workspace.join("d.txt"), "x\n").unwrap();
    git(workspace, &["add", "a.txt", "d.txt"]);
    git(workspace, &["commit", "-q", "-m", "start"]);

    // The agent asks nothing: Bypass never asks.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_mode(Mode::Bypass, cx)));
    let turns = cx.update(|cx| ws.read(cx).conversation.turns().len());
    // The meter's card the last step left open is closed first (the meter
    // toggles it), and the message is put in the composer as typing would, so it
    // does not depend on where the keyboard is.
    if cx.update(|cx| ws.read(cx).meter_card_open()) {
        click(cx, handle, "meter");
    }
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("write the files", window, cx);
        });
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, handle, "the files to be written and recorded", ws, {
        let ws = ws.clone();
        move |cx| {
            cx.update(|cx| {
                let state = ws.read(cx);
                !state.conversation.running()
                    && state.conversation.turns().len() == turns + 1
                    && state.change_rows().len() == 3
            })
        }
    });
    assert_eq!(
        std::fs::read_to_string(workspace.join("a.txt")).unwrap(),
        "two\n"
    );

    // The footer's link opens the Changes tab: the record's three files.
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    click(cx, handle, "files-changed");
    assert_eq!(cx.update(|cx| ws.read(cx).pane_tab()), Tab::Changes);
    let rows: Vec<(char, String)> = cx.update(|cx| {
        ws.read(cx)
            .change_rows()
            .iter()
            .map(|row| (row.letter, row.path.clone()))
            .collect()
    });
    assert!(rows.contains(&('A', "b.txt".to_string())), "{rows:?}");
    assert!(rows.contains(&('M', "a.txt".to_string())), "{rows:?}");
    wait(cx, handle, "the chosen file's diff", ws, |cx| {
        cx.update_window(handle, |_, window, _| {
            window.try_find(("pane-diff", 0usize)).is_some()
        })
        .unwrap()
    });

    // In manual mode the revert asks, and the question names the pane's step.
    // This window has no card to answer it with, so `esc` cancels it: nothing
    // is removed, and the window is not stuck.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_mode(Mode::Manual, cx)));
    settle(cx, handle);
    menu_of(cx, handle, ws, "b.txt");
    click(cx, handle, "revert-file");
    click(cx, handle, "revert-confirm");
    wait(cx, handle, "the revert's question", ws, {
        let ws = ws.clone();
        move |cx| cx.update(|cx| ws.read(cx).conversation.waiting.is_some())
    });
    assert_eq!(
        cx.update(|cx| ws.read(cx).conversation.waiting.clone()),
        Some("Revert b.txt".to_string()),
        "the question carries the id of the step the pane added"
    );
    // Each revert puts back a different file, so the question offers no
    // "allow for this session": the two choices only.
    assert_eq!(
        cx.update(|cx| ws
            .read(cx)
            .conversation
            .question
            .as_ref()
            .map(agent::question::Prompt::choices)),
        Some(vec![
            agent::question::Choice::AllowOnce,
            agent::question::Choice::Deny
        ]),
    );
    assert!(
        workspace.join("b.txt").exists(),
        "nothing runs before it is answered"
    );
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, handle, "the question to be cancelled", ws, {
        let ws = ws.clone();
        move |cx| {
            step_named(cx, &ws, "revert") == Some(ToolStatus::Error)
                && cx.update(|cx| ws.read(cx).conversation.waiting.is_none())
        }
    });
    assert!(
        workspace.join("b.txt").exists(),
        "a cancelled revert removes nothing"
    );

    // Allowed, it asks nothing: the file is gone, the transcript shows the
    // step and the record forgets the file.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_mode(Mode::Bypass, cx)));
    settle(cx, handle);
    menu_of(cx, handle, ws, "b.txt");
    click(cx, handle, "revert-file");
    click(cx, handle, "revert-confirm");
    wait(cx, handle, "the revert", ws, {
        let ws = ws.clone();
        move |cx| {
            step_named(cx, &ws, "revert") == Some(ToolStatus::Done)
                && cx.update(|cx| ws.read(cx).change_rows().len() == 2)
        }
    });
    assert!(
        !workspace.join("b.txt").exists(),
        "the created file is removed"
    );

    // Commit a.txt alone: d.txt is unchecked in the dialog.
    click(cx, handle, "commit");
    assert!(cx
        .update_window(handle, |_, window, _| window
            .try_find("commit-dialog")
            .is_some())
        .unwrap());
    let order: Vec<String> = cx.update(|cx| {
        ws.read(cx)
            .change_rows()
            .iter()
            .map(|row| row.path.clone())
            .collect()
    });
    let d = order.iter().position(|path| path == "d.txt").unwrap();
    click(cx, handle, ("commit-file", d));
    cx.update_window(handle, |_, window, cx| {
        window.input("Say two", cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(cx, handle, "commit-go");
    wait(cx, handle, "the commit", ws, {
        let ws = ws.clone();
        move |cx| step_named(cx, &ws, "bash") == Some(ToolStatus::Done)
    });
    assert_eq!(git(workspace, &["log", "-1", "--format=%s"]), "Say two");
    assert_eq!(
        git(workspace, &["show", "--name-only", "--format=", "HEAD"]),
        "a.txt",
        "only the chosen file is in the commit"
    );
    assert_eq!(
        git(
            workspace,
            &["status", "--porcelain", "--untracked-files=no"]
        ),
        "M d.txt",
        "the unchecked file is still changed"
    );
}

/// How many `revert` steps the transcript holds, and the status of the last.
fn reverts(cx: &mut HeadlessAppContext, ws: &Entity<SessionView>) -> (usize, Option<ToolStatus>) {
    cx.update(|cx| {
        let steps: Vec<ToolStatus> = ws
            .read(cx)
            .conversation
            .turns()
            .iter()
            .flat_map(|turn| turn.blocks.iter())
            .filter_map(|block| match block {
                Block::ToolCall { name, status, .. } if name == "revert" => Some(*status),
                _ => None,
            })
            .collect();
        (steps.len(), steps.last().copied())
    })
}

/// A revert asked while a model turn runs is held: its button says `Revert
/// queued`, nothing is touched, and when the turn has ended the revert runs
/// and lands after the turn's footer as a step of its own, settled `Done`
/// (a step added during the turn would have been settled as failed by it).
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn then_queue_a_revert_during_a_turn(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let ws = &live.ws;
    let workspace = live.workspace.as_path();
    // The commit left `d.txt` changed: the session wrote `y`, it first saw `x`.
    assert_eq!(
        std::fs::read_to_string(workspace.join("d.txt")).unwrap(),
        "y\n"
    );
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_mode(Mode::Bypass, cx)));
    settle(cx, handle);
    let (before, _) = reverts(cx, ws);
    let turns = cx.update(|cx| ws.read(cx).conversation.turns().len());

    // A turn that takes its time (the fake model waits before it answers).
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("a slow answer please", window, cx);
        });
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, handle, "the slow turn to start", ws, {
        let ws = ws.clone();
        move |cx| cx.update(|cx| ws.read(cx).conversation.running())
    });

    // Asked mid-turn: the question is the same, the answer queues it.
    menu_of(cx, handle, ws, "d.txt");
    click(cx, handle, "revert-file");
    click(cx, handle, "revert-confirm");
    assert_eq!(
        cx.update(|cx| ws.read(cx).queued_run()),
        Some("Revert d.txt".to_string()),
        "held for the end of the turn"
    );
    // Closing the session now asks, and says the held revert goes with it
    // (it is not run: nothing was touched on disk).
    let shell = cx.update(|cx| ws.read(cx).shell()).expect("in a window");
    cx.update_window(handle, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.close_front_session(window, cx));
    })
    .unwrap();
    cx.update(|cx| {
        let (_, body) = shell.read(cx).closing().asked().expect("it asks");
        assert!(
            body.ends_with("It also drops the queued Revert d.txt."),
            "{body}"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.answer_close(false, window, cx));
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| ws.read(cx).queued_run()),
        Some("Revert d.txt".to_string()),
        "kept: it is still held"
    );
    // `⌘Q` under the window's Help sheet goes through the session's quit
    // guard: it says the revert would be dropped, and the sheet is gone so
    // that the notice is seen. One tick each, not `settle`: the slow turn
    // answers 1.5 s after it was sent, and the revert must still be held
    // when `⌘Q` asks (Help opens on the next tick, `⌘Q` is handled at once).
    let tick = |cx: &mut HeadlessAppContext| {
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    };
    cx.update(lulu_app::keymap::bind);
    cx.update(|cx| lulu_app::views::help::open(lulu_app::help::Section::Keys, cx));
    tick(cx);
    cx.update(|cx| assert!(lulu_app::views::help::current(cx).is_some(), "Help is up"));
    cx.update_window(handle, |_, window, cx| window.press("cmd-q", cx))
        .unwrap();
    tick(cx);
    cx.update(|cx| {
        assert!(
            lulu_app::views::help::current(cx).is_none(),
            "the sheet went"
        );
        assert!(
            ws.read(cx)
                .notices
                .iter()
                .any(|notice| notice.contains("quitting drops it: quit again to quit")),
            "the guard spoke: {:?}",
            ws.read(cx).notices
        );
        assert_eq!(ws.read(cx).queued_run(), Some("Revert d.txt".to_string()));
    });
    // A message written after the revert was confirmed goes behind it: its
    // turn never runs on the file the person asked to have put back.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.queue_message("and then say hello".to_string(), cx);
        });
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let label = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(handle, |_, window, _| {
            window
                .try_find(id)
                .and_then(|found| found.label().map(ToString::to_string))
        })
        .unwrap()
    };
    assert_eq!(
        label(cx, "revert-all").as_deref(),
        Some("Revert queued"),
        "the toolbar says so"
    );
    assert_eq!(label(cx, "commit").as_deref(), Some("Commit 2 files…"));
    assert_eq!(
        std::fs::read_to_string(workspace.join("d.txt")).unwrap(),
        "y\n",
        "nothing is touched while the turn runs"
    );
    assert_eq!(
        reverts(cx, ws).0,
        before,
        "no step joins the turn that is running"
    );

    // The turn ends; then the revert runs.
    wait(
        cx,
        handle,
        "the queued revert and the message behind it",
        ws,
        {
            let ws = ws.clone();
            move |cx| {
                reverts(cx, &ws).0 == before + 1
                    && cx.update(|cx| ws.read(cx).queued_run().is_none())
                    && cx.update(|cx| ws.read(cx).conversation.turns().len() == turns + 2)
                    && !cx.update(|cx| ws.read(cx).conversation.running())
            }
        },
    );
    wait(cx, handle, "the revert to settle", ws, {
        let ws = ws.clone();
        move |cx| reverts(cx, &ws).1 == Some(ToolStatus::Done)
    });
    assert_eq!(
        std::fs::read_to_string(workspace.join("d.txt")).unwrap(),
        "x\n",
        "the file is back to what the session first saw"
    );
    cx.update(|cx| {
        let state = ws.read(cx);
        let turns_now = state.conversation.turns();
        assert_eq!(
            turns_now.len(),
            turns + 2,
            "the message, then the one written after the revert"
        );
        assert_eq!(
            turns_now.last().and_then(|turn| turn.message),
            Some("and then say hello"),
            "it ran after the revert"
        );
        let blocks = &turns_now[turns].blocks;
        let footer = blocks
            .iter()
            .position(|block| matches!(block, Block::Stats { .. }))
            .expect("the turn's footer");
        let revert = blocks
            .iter()
            .position(|block| matches!(block, Block::ToolCall { name, .. } if name == "revert"))
            .expect("the revert's step");
        assert!(revert > footer, "the step lands after the turn's own end");
    });
    assert_eq!(label(cx, "revert-all").as_deref(), Some("Revert all…"));
}

/// The pane's Steps rows that read exactly `text` now (the command's own row
/// names its lines too).
fn pane_rows_with(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, text: &str) -> usize {
    cx.update_window(handle, |_, window, _| {
        (0..40_usize)
            .filter(|ix| {
                window
                    .try_find(("pane-row", *ix))
                    .and_then(|found| found.label().map(|label| label == text))
                    .unwrap_or(false)
            })
            .count()
    })
    .unwrap()
}

/// A line a command printed before it ended is in the pane while it still
/// runs, and the result takes over when it ends: the real agent runs `echo
/// first-line; sleep 4; echo last-line`.
pub(crate) fn then_see_a_command_print_before_it_ends(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let ws = &live.ws;
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_mode(Mode::Bypass, cx)));
    settle(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("run the slow command", window, cx);
        });
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, handle, "the command to start", ws, {
        let ws = ws.clone();
        move |cx| step_named(cx, &ws, "bash") == Some(ToolStatus::Running)
    });
    // The Steps tab shows the last step: the command that runs.
    click(cx, handle, "tab-steps");
    wait(
        cx,
        handle,
        "the first line to reach the pane",
        ws,
        move |cx| pane_rows_with(cx, handle, "first-line") == 1,
    );
    assert_eq!(
        step_named(cx, ws, "bash"),
        Some(ToolStatus::Running),
        "the line is in the pane before the command ends"
    );
    assert_eq!(
        pane_rows_with(cx, handle, "last-line"),
        0,
        "and not the one it has not printed yet"
    );

    wait(cx, handle, "the command to end", ws, {
        let ws = ws.clone();
        move |cx| step_named(cx, &ws, "bash") == Some(ToolStatus::Done)
    });
    wait(cx, handle, "the result to reach the pane", ws, move |cx| {
        pane_rows_with(cx, handle, "last-line") == 1
    });
    assert_eq!(
        pane_rows_with(cx, handle, "first-line"),
        1,
        "the result holds the whole output"
    );
}

/// A commit asked while a model turn runs is held: its button says `Commit
/// queued`, and when the turn has ended it commits the files as they were
/// reviewed, as a step after the turn's footer.
pub(crate) fn then_queue_a_commit_during_a_turn(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let ws = &live.ws;
    let workspace = live.workspace.as_path();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_mode(Mode::Bypass, cx)));
    settle(cx, handle);
    let turns = cx.update(|cx| ws.read(cx).conversation.turns().len());
    let commits = git(workspace, &["rev-list", "--count", "HEAD"]);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("another slow answer please", window, cx);
        });
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, handle, "the slow turn to start", ws, {
        let ws = ws.clone();
        move |cx| cx.update(|cx| ws.read(cx).conversation.running())
    });

    // The dialog opens during the turn; `d.txt` alone is checked.
    click(cx, handle, "commit");
    assert!(cx
        .update_window(handle, |_, window, _| window
            .try_find("commit-dialog")
            .is_some())
        .unwrap());
    let order: Vec<String> = cx.update(|cx| {
        ws.read(cx)
            .change_rows()
            .iter()
            .map(|row| row.path.clone())
            .collect()
    });
    let a = order.iter().position(|path| path == "a.txt").unwrap();
    click(cx, handle, ("commit-file", a));
    cx.update_window(handle, |_, window, cx| {
        window.input("Queued commit", cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(cx, handle, "commit-go");
    assert_eq!(
        cx.update(|cx| ws.read(cx).queued_run()),
        Some("Commit 1 file".to_string())
    );
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let label = cx
        .update_window(handle, |_, window, _| {
            window
                .try_find("commit")
                .and_then(|found| found.label().map(ToString::to_string))
        })
        .unwrap();
    assert_eq!(label.as_deref(), Some("Commit queued"));
    assert_eq!(
        git(workspace, &["rev-list", "--count", "HEAD"]),
        commits,
        "nothing is committed while the turn runs"
    );

    let workspace_dir = workspace.to_path_buf();
    wait(cx, handle, "the queued commit", ws, {
        let ws = ws.clone();
        move |cx| {
            cx.update(|cx| {
                ws.read(cx).queued_run().is_none() && !ws.read(cx).conversation.running()
            }) && git(&workspace_dir, &["rev-list", "--count", "HEAD"]) != commits
                && step_named(cx, &ws, "bash") == Some(ToolStatus::Done)
        }
    });
    assert_eq!(
        git(workspace, &["log", "-1", "--format=%s"]),
        "Queued commit"
    );
    assert_eq!(
        git(workspace, &["show", "--name-only", "--format=", "HEAD"]),
        "d.txt",
        "the checked file, as it was reviewed"
    );
    cx.update(|cx| {
        let state = ws.read(cx);
        let turns_now = state.conversation.turns();
        assert_eq!(turns_now.len(), turns + 1, "no turn of its own");
        let blocks = &turns_now.last().unwrap().blocks;
        let footer = blocks
            .iter()
            .position(|block| matches!(block, Block::Stats { .. }))
            .expect("the turn's footer");
        let commit = blocks
            .iter()
            .position(|block| matches!(block, Block::ToolCall { name, .. } if name == "bash"))
            .expect("the commit's step");
        assert!(commit > footer, "the step lands after the turn's own end");
    });
}
