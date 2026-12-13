//! The Approval and States boards (`app.md` §11, §9.10, §9.11, §9.17,
//! §9.18), headless, from scripted sessions; and what the cards do: a
//! question answered through the permission capability's op, a denied edit
//! settled as `Denied by you`, a saved `!cmd` going with the next message as
//! the TUI sends it, an aside kept or dismissed, the esc ladder in the spec's
//! order, and the buttons after a problem.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::theme::Part as Ink;
use agent::turn::Block;
use agent::{AgentErrorSource, AgentEvent, AgentOp, ApprovalAnswer, IncompleteReason, Part};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::settings::Saver;
use lulu_app::theme::Role;
use lulu_app::views::{Link, SessionView};
use serde_json::json;

use super::boards::{
    capture, edit, has, open, play, read, read_end, repo, rows_of, session_in, text, value_of,
    wait, Beat, KEYS_BEFORE,
};

/// The file the Approval board's edit is about, relative to the workspace.
pub(crate) const SHELL_RS: &str = "clients/cli/src/tui/shell.rs";

/// Longest anything may take before it counts as hung.
const DEADLINE: Duration = Duration::from_secs(30);

/// The call the permission capability would ask about: the edit of the
/// board, its session rule the one the capability itself would name.
pub(crate) fn approval(id: u64, call: &str) -> AgentEvent {
    let args = json!({
        "path": SHELL_RS,
        "old_str": "hint(\"esc\", \"leave out\")",
        "new_str": "hint(\"esc\", \"skip\")",
    });
    let session_rule = agent::capabilities_core::SessionRule::for_call("edit", &args)
        .map(|rule| rule.words().to_string());
    AgentEvent::ApprovalRequest {
        approval_id: id,
        tool_name: "edit".to_string(),
        label: agent::capabilities_core::tool_label("edit", &args),
        args,
        call_id: call.to_string(),
        session_rule,
        findings: Vec::new(),
    }
}

/// The board's third turn up to the edit it asks about.
pub(crate) fn beats_to_the_question() -> Vec<Beat> {
    vec![
        Beat::Events(vec![super::boards::thought(
            "The card says leave out where the rule says skip. ",
        )]),
        wait(3_000),
        Beat::Events(vec![read("c1", SHELL_RS)]),
        wait(10),
        Beat::Events(vec![read_end("c1", 212)]),
        Beat::Events(vec![read("c2", "clients/cli/src/tui/keys_row.rs")]),
        wait(10),
        Beat::Events(vec![read_end("c2", 41)]),
        Beat::Events(vec![read("c3", "docs/design/tui.md")]),
        wait(11),
        Beat::Events(vec![read_end("c3", 900)]),
        Beat::Events(vec![edit("c4", SHELL_RS), approval(7, "c4")]),
    ]
}

pub(crate) fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn label_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<String> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
    })
    .unwrap()
}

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

pub(crate) fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    render(cx, handle);
}

pub(crate) fn click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
}

/// A click on the element `id` with `keys` held: the support's `click` sends
/// none, so the press and the release are sent here with them.
pub(crate) fn click_holding(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
    keys: gpui_kit::Modifiers,
) {
    use gpui_kit::{InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let position = window.find(id).bounds().center();
        window.dispatch_event(
            MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: keys,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: keys,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: keys,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
}

/// `⌘`-click.
pub(crate) fn cmd_click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    click_holding(cx, handle, id, gpui_kit::Modifiers::command());
}

/// `⇧`-click.
pub(crate) fn shift_click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    click_holding(cx, handle, id, gpui_kit::Modifiers::shift());
}

/// Keep rendering and running what is parked until `ready`.
pub(crate) fn wait_for(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    what: &str,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        std::thread::sleep(Duration::from_millis(15));
        cx.settle();
        render(cx, handle);
        assert!(started.elapsed() < DEADLINE, "timed out waiting for {what}");
    }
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
    let (handle, ws) = session_in(&mut cx, lulu, beats_to_the_question());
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
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    let waiting: Vec<_> = steps
        .iter()
        .filter(|ix| value_of(&mut cx, handle, ("step", **ix)) == "waiting on you")
        .collect();
    assert_eq!(waiting.len(), 1, "one step waits on you: {steps:?}");
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(
            ws.composer_placeholder(cx),
            "Answer the question above to continue",
            "the composer waits for the answer"
        );
        assert!(ws.question().is_some());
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
        &super::golden::named("app-approval", dark),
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
        let ws = ws.read(cx);
        assert!(ws.question().is_none(), "answered");
        assert_eq!(
            ws.composer_placeholder(cx),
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
    let (handle, ws) = session_in(
        &mut cx,
        repo(),
        vec![Beat::Events(vec![
            super::boards::run("c9", command),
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
        &super::golden::named("app-approval-risky", dark),
    );
    // `a` is not offered: it answers nothing.
    press(&mut cx, handle, "a");
    cx.update(|cx| assert!(ws.read(cx).question().is_some(), "still asking"));
}

// -- answers reach the agent --------------------------------------------------

/// A part, as it is written.
fn parts(part: &Part) -> String {
    format!("{part:?}")
}

/// What the stand-in agent saw.
#[derive(Debug, Clone, PartialEq)]
enum Seen {
    /// The parts as they are written, since a part has no equality.
    Chat {
        text: String,
        images: Vec<String>,
    },
    Answer(u64, ApprovalAnswer),
    Cancel,
    /// The stop a deny sends after its answer.
    CancelDenied,
    Retry,
    Compact,
}

/// A window linked to a stand-in for the agent: it answers the session
/// reservation and the compaction and writes down everything else.
struct Linked {
    handle: WindowHandle<Root>,
    ws: Entity<SessionView>,
    seen: Arc<Mutex<Vec<Seen>>>,
    _bridge: Bridge,
    _dir: tempfile::TempDir,
}

fn linked(cx: &mut HeadlessAppContext, workspace: PathBuf) -> Linked {
    let dir = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    drop(bridge.run(async move {
        while let Some(op) = op_rx.recv().await {
            let note = match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    let _ = reply.send(Ok("s-1".to_string()));
                    continue;
                }
                AgentOp::Chat { text, images, .. } => Seen::Chat {
                    text,
                    images: images.iter().map(parts).collect(),
                },
                AgentOp::ApprovalResponse {
                    approval_id,
                    answer,
                } => Seen::Answer(approval_id, answer),
                AgentOp::Compact { reply, .. } => {
                    let _ = reply.send(Ok((42, 6)));
                    Seen::Compact
                }
                AgentOp::Cancel => Seen::Cancel,
                AgentOp::CancelDenied => Seen::CancelDenied,
                AgentOp::Retry { .. } => Seen::Retry,
                _ => continue,
            };
            log.lock().unwrap().push(note);
        }
    }));
    let memory =
        capability_memory::MemoryCapability::with_file_backend(dir.path().join("sessions"));
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory: memory.handle(),
        saver: Arc::new(Saver::new(
            agent::Config::default(),
            agent::Config::default(),
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        )),
    };
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1100.), px(900.)), |window, cx| {
            let ws = cx.new(|cx| {
                let mut ws = SessionView::new(Some(link), None, facts, workspace, window, cx);
                ws.hold_clock_still();
                ws
            });
            entity = Some(ws.clone());
            let shell = lulu_app::views::Shell::over(ws, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(cx, handle);
    Linked {
        handle,
        ws: entity.unwrap(),
        seen,
        _bridge: bridge,
        _dir: dir,
    }
}

impl Linked {
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn apply(&self, cx: &mut HeadlessAppContext, events: Vec<AgentEvent>) {
        cx.update(|cx| self.ws.update(cx, |ws, cx| ws.apply_events(events, cx)));
        render(cx, self.handle);
    }

    fn begin(&self, cx: &mut HeadlessAppContext, prompt: &str) {
        cx.update(|cx| self.ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        render(cx, self.handle);
    }

    /// Wait until the stand-in has seen `count` things.
    fn wait_for_seen(&self, cx: &mut HeadlessAppContext, count: usize) -> Vec<Seen> {
        let handle = self.handle;
        wait_for(cx, handle, "the agent to be told", |_| {
            self.seen.lock().unwrap().len() >= count
        });
        self.seen()
    }

    /// The reducer's blocks of every turn, after each message.
    fn blocks(&self, cx: &mut HeadlessAppContext) -> Vec<Block> {
        cx.update(|cx| {
            self.ws
                .read(cx)
                .conversation
                .turns()
                .iter()
                .flat_map(|turn| turn.blocks.iter().map(|block| (*block).clone()))
                .collect()
        })
    }
}

/// A call lulu held back (lulu's guard, `agent::Held`) is a notice,
/// not a failure: the block carries the typed outcome, the step row says
/// `held by lulu` and the row under it is lulu's one honest line.
fn a_held_call_is_a_notice_not_a_failure(mut cx: HeadlessAppContext) {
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
    let count = cx.update(|cx| agent.ws.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, agent.handle, "step", count);
    let metas: Vec<_> = steps
        .iter()
        .map(|ix| value_of(&mut cx, agent.handle, ("step", *ix)))
        .collect();
    assert!(
        metas.iter().any(|meta| meta == agent::present::HELD_META),
        "the step row says `held by lulu`: {metas:?}"
    );
    let outputs = rows_of(&mut cx, agent.handle, "output", count);
    let lines: Vec<_> = outputs
        .iter()
        .map(|ix| value_of(&mut cx, agent.handle, ("output", *ix)))
        .collect();
    assert!(
        lines
            .iter()
            .any(|line| *line == agent::Held::NoProgress.notice()),
        "the row under the step is lulu's line: {lines:?}"
    );

    // Everywhere the call is drawn it is the notice's `muted`, never the
    // cross's `err`: its step's icon in the transcript, ...
    super::theme::drawn_in_roles(
        &mut cx,
        agent.handle,
        &[(("step", steps[0]).into(), Ink::Left(22.), Role::Muted)],
    );
    // ... the icon in the pane's head, ...
    click(&mut cx, agent.handle, ("step", steps[0]));
    assert!(cx.update(|cx| agent.ws.read(cx).pane_open()));
    super::theme::drawn_in_roles(
        &mut cx,
        agent.handle,
        &[("pane-head".into(), Ink::Corner(32., 40.), Role::Muted)],
    );
    press(&mut cx, agent.handle, "escape");
    // ... and the glyph at the right end of its card on the Trace plane,
    // where it has no edge (`views/trace/node.rs`) and its bar in the lanes
    // is `muted` (`views/trace/lanes.rs`; both pinned beside their code).
    cx.update(|cx| {
        agent
            .ws
            .update(cx, |ws, cx| ws.set_view(lulu_app::views::View::Trace, cx));
    });
    render(&mut cx, agent.handle);
    let held_nodes: Vec<usize> = rows_of(&mut cx, agent.handle, "trace-node", 64)
        .into_iter()
        .filter(|ix| value_of(&mut cx, agent.handle, ("trace-node", *ix)) == "Held by lulu")
        .collect();
    assert_eq!(held_nodes.len(), 1, "the held call's card: {held_nodes:?}");
    super::theme::drawn_in_roles(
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
fn answers_reach_the_agent(mut cx: HeadlessAppContext) {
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
    let count = cx.update(|cx| agent.ws.read(cx).transcript.row_count());
    let outputs = rows_of(&mut cx, agent.handle, "output", count);
    let reasons: Vec<_> = outputs
        .iter()
        .map(|ix| value_of(&mut cx, agent.handle, ("output", *ix)))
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
        let ws = agent.ws.read(cx);
        assert!(ws.question().is_none());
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn shell_runs_go_with_the_next_message(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ws = &agent.ws;

    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!printf 'one\\ntwo\\n'", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    wait_for(&mut cx, agent.handle, "the run's card", |cx| {
        cx.update(|cx| ws.read(cx).shell_runs().is_asking())
    });
    assert!(has(&mut cx, agent.handle, "shell-card"));
    assert_eq!(
        value_of(&mut cx, agent.handle, ("shell-run", 0_usize)),
        "2 lines"
    );
    assert!(has(&mut cx, agent.handle, "save-shell"));
    assert!(has(&mut cx, agent.handle, "skip-shell"));
    // Between turns the run's row is in the conversation already, and the card
    // still shows the output the choice is made on: a printed step is one row
    // without it.
    assert!(has(&mut cx, agent.handle, "shell-output"));
    assert_eq!(
        label_of(&mut cx, agent.handle, ("shell-output-row", 0_usize)).as_deref(),
        Some("one")
    );
    assert_eq!(
        label_of(&mut cx, agent.handle, ("shell-output-row", 1_usize)).as_deref(),
        Some("two")
    );
    assert!(!has(&mut cx, agent.handle, ("shell-output-row", 2_usize)));
    // The run's row is in the conversation.
    let block = cx.update(|cx| ws.read(cx).shell_runs().asking()[0].block.clone());
    assert!(agent.blocks(&mut cx).iter().any(|b| matches!(
        b,
        Block::ToolCall { name, .. } if name == "run"
    )));

    // Sending a message with the card up saves it: the run goes after the
    // words, as the TUI sends it.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("fix it", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    let sent = agent.wait_for_seen(&mut cx, 1);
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
        let state = ws.read(cx);
        assert!(!state.shell_runs().is_asking(), "sending is saving");
        assert_eq!(
            state.conversation.turns().last().unwrap().message,
            Some("fix it"),
            "the message shows only the words typed"
        );
    });
    agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);

    // `esc` skips: a notice says so, and nothing goes with the next message.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo secret", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    wait_for(&mut cx, agent.handle, "the second run", |cx| {
        cx.update(|cx| ws.read(cx).shell_runs().is_asking())
    });
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| assert!(!ws.read(cx).shell_runs().is_asking()));
    assert!(agent.blocks(&mut cx).iter().any(|b| matches!(
        b,
        Block::System { text } if text == "!echo secret skipped, not saved into the conversation"
    )));
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("and now?", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    let sent = agent.wait_for_seen(&mut cx, 2);
    assert_eq!(
        sent[1],
        Seen::Chat {
            text: "and now?".to_string(),
            images: Vec::new(),
        },
        "a skipped run is never sent"
    );
    agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);

    // `enter` on an empty composer saves.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo kept", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    wait_for(&mut cx, agent.handle, "the third run", |cx| {
        cx.update(|cx| ws.read(cx).shell_runs().is_asking())
    });
    press(&mut cx, agent.handle, "enter");
    cx.update(|cx| {
        let runs = ws.read(cx).shell_runs();
        assert!(!runs.is_asking());
        assert_eq!(runs.saved().len(), 1, "saved for the next message");
    });

    // A run that ends during a turn waits in the card, never between the
    // agent's own steps, and is printed once the turn is over.
    agent.begin(&mut cx, "work");
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo late", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    wait_for(&mut cx, agent.handle, "the run during the turn", |cx| {
        cx.update(|cx| ws.read(cx).shell_runs().asking().len() == 1)
    });
    let runs_in_conversation = |cx: &mut HeadlessAppContext| {
        agent
            .blocks(cx)
            .iter()
            .filter(|b| matches!(b, Block::ToolCall { name, .. } if name == "run"))
            .count()
    };
    // The earlier two (the first and the third run) are there; this one is not.
    let before = runs_in_conversation(&mut cx);
    click(&mut cx, agent.handle, "save-shell");
    assert_eq!(runs_in_conversation(&mut cx), before, "the turn still runs");
    agent.apply(
        &mut cx,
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
        runs_in_conversation(&mut cx),
        before + 1,
        "printed after the turn's rows"
    );
    let order: Vec<&'static str> = agent
        .blocks(&mut cx)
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

    // Queued behind a turn, a message saves the card too.
    agent.begin(&mut cx, "again");
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("!echo q", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    wait_for(&mut cx, agent.handle, "the queued run", |cx| {
        cx.update(|cx| ws.read(cx).shell_runs().is_asking())
    });
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("then this", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "enter");
    cx.update(|cx| {
        let state = ws.read(cx);
        assert!(!state.shell_runs().is_asking(), "queueing is sending");
        assert_eq!(state.queued_messages(), ["then this"]);
    });
}

// -- the aside ------------------------------------------------------------

/// `/aside`: the card opens at once, the answer lands on the card it names,
/// is kept as a notice and the answer as text, or dismissed.
fn the_aside_is_kept_or_dismissed(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ws = &agent.ws;
    let ask = |cx: &mut HeadlessAppContext, question: &str| {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.ask_aside(question, question.to_string(), cx);
            });
        });
        render(cx, agent.handle);
        cx.update(|cx| ws.read(cx).aside_card().map(|card| card.id).unwrap())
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
        ws.update(cx, |ws, cx| {
            ws.aside_replied(first, Ok("late".to_string()), cx);
        });
    });
    render(&mut cx, agent.handle);
    assert!(has(&mut cx, agent.handle, "aside-thinking"));
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.aside_replied(second, Ok("It rewrites the last commit.".to_string()), cx);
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
        ws.update(cx, |ws, cx| {
            ws.aside_replied(third, Err("The model gave no answer.".to_string()), cx);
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

// -- the esc ladder ---------------------------------------------------------

/// `esc` does the first of tui.md §6.2's rungs that applies: a popover, the
/// question's safe choice, the shell card, the aside card, the turn, the
/// text. One press never cancels a turn by accident.
fn esc_walks_the_ladder(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ws = &agent.ws;
    agent.begin(&mut cx, "work");
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    let run = agent::shell::local_tool_block(
        "run",
        json!({"value": "ls"}),
        agent::turn::ToolStatus::Done,
        "a\nb",
        Some(4),
    );
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.shell_finished(run, cx);
            ws.ask_aside("what is a hook?", "what is a hook?".to_string(), cx);
        });
    });
    render(&mut cx, agent.handle);
    assert!(has(&mut cx, agent.handle, "question"));
    assert!(has(&mut cx, agent.handle, "shell-card"));
    assert!(has(&mut cx, agent.handle, "aside-card"));

    // 1. The question first: its safe choice. The turn is stopped by the deny.
    press(&mut cx, agent.handle, "escape");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2),
        [Seen::Answer(1, ApprovalAnswer::Deny), Seen::CancelDenied]
    );
    assert!(!has(&mut cx, agent.handle, "question"));
    assert!(has(&mut cx, agent.handle, "shell-card"), "not yet");
    // 2. The shell card's runs are left out; the turn goes on.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("a draft", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "escape");
    assert!(!has(&mut cx, agent.handle, "shell-card"));
    assert!(has(&mut cx, agent.handle, "aside-card"));
    assert_eq!(agent.seen().len(), 2, "no stop yet");
    // 3. Then the aside.
    press(&mut cx, agent.handle, "escape");
    assert!(!has(&mut cx, agent.handle, "aside-card"));
    assert_eq!(agent.seen().len(), 2, "no stop yet");
    // 4. Then the turn (the typed text stays).
    press(&mut cx, agent.handle, "escape");
    assert_eq!(agent.wait_for_seen(&mut cx, 3)[2], Seen::Cancel);
    cx.update(|cx| assert_eq!(ws.read(cx).draft(cx), "a draft"));
    // 5. Then the text, on the second press.
    agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| assert_eq!(ws.read(cx).draft(cx), "a draft", "the first only arms"));
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| assert_eq!(ws.read(cx).draft(cx), ""));
}

// -- the keyboard under a question -------------------------------------------

/// A key typed into the palette or a popover never answers a question that
/// arrives while it is open; `esc` closes it first; and once it is closed the
/// card has the keyboard back, whichever way it was closed.
fn the_keyboard_is_never_the_questions_while_something_is_open(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ws = &agent.ws;
    cx.update(lulu_app::keymap::bind);
    agent.begin(&mut cx, "work");

    // The palette is open; the question arrives; keys typed there do nothing
    // to it, and `enter` picks nothing for it.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_palette(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    for key in ["y", "a", "n", "enter"] {
        press(&mut cx, agent.handle, key);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(agent.seen().is_empty(), "nothing reached the agent");
    cx.update(|cx| {
        assert!(ws.read(cx).question().is_some(), "still waiting");
    });
    // `esc` closes the palette before it answers anything: the first clears
    // the filter the letters went into, the second closes it.
    press(&mut cx, agent.handle, "escape");
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(ws.palette().is_none(), "closed first");
        assert!(ws.question().is_some(), "not denied");
    });
    assert!(agent.seen().is_empty());
    // Closed, the card has the keyboard back: a letter answers.
    render(&mut cx, agent.handle);
    render(&mut cx, agent.handle);
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 1),
        [Seen::Answer(1, ApprovalAnswer::AllowOnce)]
    );

    // A popover opened from the card's own `why am I asked?` advice, then
    // closed by `esc`, leaves the keys working.
    agent.apply(&mut cx, vec![edit("e2", SHELL_RS), approval(2, "e2")]);
    cx.update_window(agent.handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_popover(lulu_app::views::Which::Mode, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.seen().len(),
        1,
        "a letter in the popover answers nothing"
    );
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| assert!(ws.read(cx).open_popover_kind().is_none()));
    render(&mut cx, agent.handle);
    render(&mut cx, agent.handle);
    press(&mut cx, agent.handle, "n");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 3)[1..],
        [Seen::Answer(2, ApprovalAnswer::Deny), Seen::CancelDenied]
    );
}

/// A question that arrives while Settings or Help is up does not take the
/// keyboard from the sheet: a letter typed there answers nothing, `esc` closes
/// the sheet before it answers anything, and the card has the keys back after.
fn a_question_never_takes_the_keyboard_from_a_sheet(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ws = &agent.ws;
    cx.update(lulu_app::keymap::bind);
    agent.begin(&mut cx, "work");
    for help in [false, true] {
        // The review pane is open under the sheet, and gives way to the
        // question: it must not take the keyboard from the sheet on its way out.
        cx.update_window(agent.handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open_pane(lulu_app::views::Tab::Steps, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.update(|cx| assert!(ws.read(cx).pane_open(), "the pane is open"));
        // The sheet goes up with the turn running; the question arrives under it.
        cx.update(|cx| {
            if help {
                lulu_app::views::help::open(lulu_app::help::Section::Keys, cx);
            } else {
                lulu_app::views::settings::open(lulu_app::views::settings::Show::default(), cx);
            }
        });
        render(&mut cx, agent.handle);
        let id = if help { 3 } else { 1 };
        agent.apply(
            &mut cx,
            vec![
                edit(&format!("e{id}"), SHELL_RS),
                approval(id, &format!("e{id}")),
            ],
        );
        render(&mut cx, agent.handle);
        render(&mut cx, agent.handle);
        for key in ["y", "a", "n", "enter"] {
            press(&mut cx, agent.handle, key);
        }
        std::thread::sleep(Duration::from_millis(100));
        let before = agent.seen().len();
        cx.update(|cx| {
            assert!(ws.read(cx).question().is_some(), "still waiting");
            assert!(!ws.read(cx).pane_open(), "the pane gave way");
            assert_eq!(
                ws.read(cx).composer_text(cx),
                "",
                "the composer took no letters"
            );
            assert!(
                lulu_app::views::settings::current(cx).is_some() != help
                    && lulu_app::views::help::current(cx).is_some() == help,
                "the sheet is still up"
            );
        });
        // `esc` closes the sheet, not the question (Help's first clears the
        // filter the letters went into); then the card answers.
        for _ in 0..3 {
            let up = cx.update(|cx| {
                lulu_app::views::settings::current(cx).is_some()
                    || lulu_app::views::help::current(cx).is_some()
            });
            if !up {
                break;
            }
            press(&mut cx, agent.handle, "escape");
        }
        cx.update(|cx| {
            assert!(lulu_app::views::settings::current(cx).is_none());
            assert!(lulu_app::views::help::current(cx).is_none());
        });
        cx.update(|cx| assert!(ws.read(cx).question().is_some(), "not denied"));
        assert_eq!(agent.seen().len(), before, "nothing reached the agent");
        render(&mut cx, agent.handle);
        render(&mut cx, agent.handle);
        press(&mut cx, agent.handle, "y");
        agent.wait_for_seen(&mut cx, before + 1);
    }
}

// -- outside a turn, and the pane ----------------------------------------------

/// A question outside a turn (the pane's own revert or commit asks the same
/// way) shows on the card, and a deny there sends the answer and the stop but
/// settles no step of a turn, since none runs. A question of the agent's
/// closes the pane, as the TUI closes its detail view; a reopened pane is
/// closed by `esc` before the question is answered.
fn a_question_outside_a_turn_and_the_pane(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ws = &agent.ws;
    agent.apply(&mut cx, vec![edit("p1", SHELL_RS), approval(1, "p1")]);
    assert!(has(&mut cx, agent.handle, "question"), "shown on the card");
    cx.update(|cx| assert!(!ws.read(cx).conversation.running()));
    press(&mut cx, agent.handle, "n");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2),
        [Seen::Answer(1, ApprovalAnswer::Deny), Seen::CancelDenied]
    );
    let settled = agent.blocks(&mut cx).into_iter().any(|block| {
        matches!(
            block,
            Block::ToolCall { call_id, status, .. }
                if call_id == "p1" && status != agent::turn::ToolStatus::Running
        )
    });
    assert!(!settled, "no turn runs, so no step is marked denied");

    // The pane gives way to an agent's question, and esc closes it first when
    // it is reopened over one.
    agent.begin(&mut cx, "work");
    cx.update_window(agent.handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_pane(lulu_app::views::Tab::Steps, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    agent.apply(&mut cx, vec![edit("p2", SHELL_RS), approval(2, "p2")]);
    cx.update(|cx| assert!(!ws.read(cx).pane_open(), "the pane gave way"));
    cx.update_window(agent.handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_pane(lulu_app::views::Tab::Steps, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert!(ws.read(cx).pane_open(), "reopened"));
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.seen().len(),
        2,
        "a key in the pane answers nothing: {:?}",
        agent.seen()
    );
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(!ws.pane_open(), "esc closed the pane first");
        assert!(ws.question().is_some(), "and did not deny");
    });
}

// -- problems --------------------------------------------------------------

fn stalled(spent: bool) -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: agent::TurnIncomplete {
            reason: IncompleteReason::MaxTokens,
            promised: String::new(),
            recovery_spent: spent,
        },
    }
}

/// The buttons after a problem: the first is primary and is what `enter`
/// does on an empty composer; the rest are the TUI's commands.
fn problem_buttons_do_what_the_tui_offers(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ways = |cx: &mut HeadlessAppContext| -> Vec<String> {
        (0..4_usize)
            .filter_map(|at| {
                (0..8_usize).find_map(|ix| label_of(cx, agent.handle, ("way", ix * 8 + at)))
            })
            .collect()
    };

    // Stopped early: Resume / Start over / Try another model…
    agent.begin(&mut cx, "run the suite");
    agent.apply(
        &mut cx,
        vec![
            stalled(false),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 3,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(
        ways(&mut cx),
        ["Resume", "Start over", "Try another model…"]
    );
    // `enter` on an empty composer is the first button: any message resumes.
    press(&mut cx, agent.handle, "enter");
    let seen = agent.wait_for_seen(&mut cx, 1);
    assert_eq!(
        seen[0],
        Seen::Chat {
            text: "continue".to_string(),
            images: Vec::new()
        }
    );
    // Once a turn runs again the problem has been answered: no buttons.
    assert!(ways(&mut cx).is_empty());

    // Out of memory: Try again / Compact the conversation / Cap the window…
    agent.apply(
        &mut cx,
        vec![AgentEvent::Error {
            message: "[prefill] 9,412 tokens exceed the 8,192-token guard".to_string(),
            source: AgentErrorSource::OutOfMemory,
        }],
    );
    assert_eq!(
        ways(&mut cx),
        [
            "Try again",
            "Compact the conversation",
            "Cap the context window…"
        ]
    );
    // Compact the conversation goes through the command dispatcher, as a
    // typed `/compact` does: one implementation, whose notice is the reducer's
    // `Compacted` event (the button adds none of its own).
    let base = way_base(&mut cx, &agent).expect("the buttons");
    click(&mut cx, agent.handle, ("way", base + 1));
    assert_eq!(agent.wait_for_seen(&mut cx, 2)[1], Seen::Compact);
    assert!(
        !agent.blocks(&mut cx).iter().any(|block| matches!(
            block,
            Block::System { text } if text.starts_with("Compacted")
        )),
        "no notice of the button's own"
    );
    // Try again: the question is run again, from scratch, as a turn nobody
    // asked for; the notice says so.
    let base = way_base(&mut cx, &agent).expect("the buttons are still there");
    click(&mut cx, agent.handle, ("way", base));
    assert_eq!(agent.wait_for_seen(&mut cx, 3)[2], Seen::Retry);
    cx.update(|cx| assert!(agent.ws.read(cx).conversation.running()));
    assert!(agent.blocks(&mut cx).iter().any(|block| matches!(
        block,
        Block::System { text } if text == agent::present::RETRYING
    )));
    assert!(ways(&mut cx).is_empty(), "answered by the turn that began");

    // The second stall: nothing resumes it any more. Start over / Try another
    // model…; the second opens the picker over the composer.
    agent.apply(
        &mut cx,
        vec![
            stalled(true),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 3,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(ways(&mut cx), ["Start over", "Try another model…"]);
    // Where the TUI has no `enter` (a second stall), neither has the app.
    press(&mut cx, agent.handle, "enter");
    assert_eq!(agent.seen().len(), 3, "enter does nothing here");
    let base = way_base(&mut cx, &agent).expect("the buttons");
    click(&mut cx, agent.handle, ("way", base + 1));
    cx.update(|cx| {
        assert_eq!(
            agent.ws.read(cx).open_popover_kind(),
            Some(lulu_app::views::Which::Model)
        );
    });
}

/// The id every button of the latest problem is numbered from.
fn way_base(cx: &mut HeadlessAppContext, agent: &Linked) -> Option<usize> {
    let handle = agent.handle;
    cx.update_window(handle.into(), |_, window, _| {
        (0..400_usize)
            .map(|ix| ix * 8)
            .find(|base| window.try_find(("way", *base)).is_some())
    })
    .unwrap()
}

// -- the States board -------------------------------------------------------

/// Past a scrollbar's fade-in (gpui-component's `SCROLLBAR_ENTER`, 300 ms),
/// with room to spare.
const SCROLLBAR_SHOWN: Duration = Duration::from_millis(1_000);

/// The States board: notices, a turn that ended stopped early, one stopped by
/// you, a server out of memory with its buttons, the shell and aside cards
/// with theirs, two attachments in the composer, bypass in the tray.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn states_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut entity = None;
    let handle = open(&mut cx, 1100., repo(), &mut entity);
    let ws = entity.unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.notices = vec![
                "Permission mode is bypass for this session".to_string(),
                "Compacted 42 messages → 6".to_string(),
                "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn"
                    .to_string(),
            ];
            ws.set_mode(capability_permission::Mode::Bypass, cx);
            ws.begin_turn("/retry", cx);
        });
    });
    play(
        &mut cx,
        handle,
        &ws,
        vec![
            Beat::Events(vec![read("s1", "clients/cli/src/tui/shell.rs")]),
            wait(4),
            Beat::Events(vec![read_end("s1", 212)]),
            Beat::Events(vec![super::boards::run("s2", "cargo test -p lulu shell_card")]),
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
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("keep going", cx)));
    play(
        &mut cx,
        handle,
        &ws,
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
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("run the whole suite", cx)));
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
        ws.update(cx, |ws, cx| {
            ws.shell_finished(run, cx);
            let question = "what does --no-verify do?";
            ws.ask_aside(question, question.to_string(), cx);
        });
    });
    play(
        &mut cx,
        handle,
        &ws,
        vec![Beat::Events(vec![AgentEvent::Error {
            message: "[prefill] 9,412 tokens exceed the 8,192-token guard".to_string(),
            source: AgentErrorSource::OutOfMemory,
        }])],
    );
    render(&mut cx, handle);
    let id = cx.update(|cx| ws.read(cx).aside_card().map(|card| card.id).unwrap());
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.aside_replied(
                id,
                Ok("It skips the pre-commit and commit-msg hooks, so a commit goes through even when a check would have failed.".to_string()),
                cx,
            );
        });
    });
    // The composer: typed words, two images, a long paste.
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("failing-test.png");
    std::fs::write(
        &shot,
        super::composer::png(160, 112, |x, y| {
            [(x * 255 / 160) as u8, 112, (y * 255 / 112) as u8]
        }),
    )
    .unwrap();
    let log = "error[E0599]: no method named `layout`\n".repeat(110);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("this is what I see when it fails", cx);
        ws.update(cx, |ws, cx| {
            ws.attach_paths(std::slice::from_ref(&shot), window, cx);
            assert!(ws.paste_text(&log, window, cx), "a long paste is held");
        });
        window.render_frame(cx);
    })
    .unwrap();
    render(&mut cx, handle);

    // The icons and words are painted in their roles in either theme: the
    // bypass mode in the tray, a problem's title, a failed run's icon and a
    // stopped turn's notice (§5).
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let problems = rows_of(&mut cx, handle, "problem", count);
    super::theme::drawn_in_roles(
        &mut cx,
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

    // The last press left the pointer over the list, so its scrollbar shows
    // (the boards' scrollbars show under the pointer, `context()`), and it
    // fades in on the wall clock, not the board's held one: wait the fade
    // out, so the board never catches the thumb part of the way in.
    std::thread::sleep(SCROLLBAR_SHOWN);
    render(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-states", dark),
    );

    // The problems say what happened, and only the latest has buttons.
    let base = way_base_of(&mut cx, handle).expect("the buttons");
    for (at, label) in [
        "Try again",
        "Compact the conversation",
        "Cap the context window…",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            label_of(&mut cx, handle, ("way", base + at)).as_deref(),
            Some(*label)
        );
    }
    assert!(
        !has(&mut cx, handle, ("way", base + 3)),
        "three buttons for the memory problem"
    );
    // The earlier turns keep their message and answer, so the earlier
    // stop's problem is above the window: look over the whole list.
    let row_count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let with_buttons = super::boards::found_anywhere(&mut cx, handle, &ws, row_count, |cx| {
        (0..row_count)
            .filter(|ix| has(cx, handle, ("way", ix * 8)))
            .collect()
    });
    assert_eq!(
        with_buttons.len(),
        1,
        "the earlier stop was answered by what came after it: {with_buttons:?}"
    );
    // The shell card: the run's row, its tail, Save (primary) and Skip.
    assert_eq!(
        value_of(&mut cx, handle, ("shell-run", 0_usize)),
        "31 lines"
    );
    assert!(has(&mut cx, handle, "shell-output"));
    assert!(has(&mut cx, handle, "save-shell"));
    assert!(has(&mut cx, handle, "skip-shell"));
    // The aside card: the question, the answer, Keep and Dismiss.
    assert!(has(&mut cx, handle, "aside-question"));
    assert!(has(&mut cx, handle, "aside-answer"));
    assert!(has(&mut cx, handle, "keep-aside"));
    assert!(has(&mut cx, handle, "dismiss-aside"));
    // The composer, with its attachments and bypass in the tray.
    assert!(has(&mut cx, handle, "attached-1"));
    cx.update(|cx| {
        assert_eq!(
            ws.read(cx).facts.mode(),
            capability_permission::Mode::Bypass
        );
    });
    // The stopped turn's notice: the turns above the last keep their
    // messages and answers, so it is above the window now. Scroll to it (the
    // last notice; the start's three come first).
    let notices = super::boards::rows_anywhere(&mut cx, handle, &ws, "notice", count);
    assert_eq!(
        notices.len(),
        4,
        "the start's three and the stop's: {notices:?}"
    );
    let stopped = *notices.last().unwrap();
    let list = cx.update(|cx| ws.read(cx).transcript.list().clone());
    cx.update(|cx| list.update(cx, |list, cx| list.scroll_to_item(stopped, cx)));
    render(&mut cx, handle);
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[(("notice", stopped).into(), Ink::Whole, Role::Hint)],
    );
}

fn way_base_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> Option<usize> {
    cx.update_window(handle.into(), |_, window, _| {
        (0..400_usize)
            .map(|ix| ix * 8)
            .find(|base| window.try_find(("way", *base)).is_some())
    })
    .unwrap()
}

/// What a `!cmd` printed, from the step that ended it.
fn shell_output(block: &Block) -> String {
    let Block::ToolCall {
        result: Some(result),
        ..
    } = block
    else {
        unreachable!("a run ends as a step with a result: {block:?}");
    };
    serde_json::from_str::<serde_json::Value>(result).unwrap()["summary"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// A `!cmd` runs in the folder of the session it was typed in: the window has
/// a folder for each workspace, so two sessions print two folders, and neither
/// is the one the app was started in (the Finder starts an app in `/`).
fn a_shell_command_runs_in_the_sessions_own_folder(mut cx: HeadlessAppContext) {
    let started_in = std::env::current_dir().unwrap().canonicalize().unwrap();
    for _ in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let agent = linked(&mut cx, dir.path().to_path_buf());
        let ws = &agent.ws;
        cx.update_window(agent.handle.into(), |_, window, cx| {
            window.input("!pwd", cx);
            window.render_frame(cx);
        })
        .unwrap();
        press(&mut cx, agent.handle, "enter");
        wait_for(&mut cx, agent.handle, "the run's card", |cx| {
            cx.update(|cx| ws.read(cx).shell_runs().is_asking())
        });
        let block = cx.update(|cx| ws.read(cx).shell_runs().asking()[0].block.clone());
        let printed = PathBuf::from(shell_output(&block));
        assert_eq!(printed, dir.path().canonicalize().unwrap());
        assert_ne!(printed, started_in, "not the folder the app started in");
    }
}

/// Whether process `pid` is alive (`kill -0`).
fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The pid `file` holds, once it holds one.
fn pid_in(file: &Path) -> Option<String> {
    std::fs::read_to_string(file)
        .ok()
        .map(|pid| pid.trim().to_string())
        .filter(|pid| !pid.is_empty())
}

/// The running line has no Stop of its own: the composer's send button is a
/// square Stop while a turn runs, in the transcript and under Trace alike, and
/// a press on it asks the agent to cancel the turn.
fn the_composers_stop_ends_a_running_turn_in_both_views(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    agent.begin(&mut cx, "work");
    for (n, view) in [lulu_app::views::View::Chat, lulu_app::views::View::Trace]
        .into_iter()
        .enumerate()
    {
        cx.update(|cx| agent.ws.update(cx, |ws, cx| ws.set_view(view, cx)));
        render(&mut cx, agent.handle);
        assert!(
            has(&mut cx, agent.handle, "liveline"),
            "{view:?}: a turn runs"
        );
        assert!(
            !has(&mut cx, agent.handle, "stop"),
            "{view:?}: no Stop on the line"
        );
        click(&mut cx, agent.handle, "send");
        let seen = agent.wait_for_seen(&mut cx, n + 1);
        assert_eq!(
            seen,
            vec![Seen::Cancel; n + 1],
            "{view:?}: the composer's Stop cancels the turn"
        );
        agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);
        cx.update(|cx| assert!(!agent.ws.read(cx).conversation.running()));
        // The next turn, for the other view.
        agent.begin(&mut cx, "again");
    }
}

/// The Stop button and `esc` stop a running `!cmd` (tui.md §6.2, §9.18): the
/// shell and the `sleep` it started are killed, and the run ends as the
/// stopped step, which asks nothing. While a turn runs the first press stops
/// the command and the turn goes on; the next stops the turn.
fn stop_stops_a_running_command(mut cx: HeadlessAppContext) {
    for (stop, turn) in [
        ("send", false),
        ("escape", false),
        ("send", true),
        ("escape", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let agent = linked(&mut cx, dir.path().to_path_buf());
        let ws = &agent.ws;
        let press_stop = |cx: &mut HeadlessAppContext| {
            if stop == "send" {
                click(cx, agent.handle, "send");
            } else {
                press(cx, agent.handle, "escape");
            }
        };
        if turn {
            agent.begin(&mut cx, "work");
        }
        cx.update_window(agent.handle.into(), |_, window, cx| {
            window.input("!echo $$ > shell; sleep 30 & echo $! > child; wait", cx);
            window.render_frame(cx);
        })
        .unwrap();
        press(&mut cx, agent.handle, "enter");
        wait_for(&mut cx, agent.handle, "the command to start", |_| {
            pid_in(&dir.path().join("shell")).is_some()
                && pid_in(&dir.path().join("child")).is_some()
        });
        let shell = pid_in(&dir.path().join("shell")).unwrap();
        let child = pid_in(&dir.path().join("child")).unwrap();
        cx.update(|cx| assert!(ws.read(cx).shell_running()));

        press_stop(&mut cx);
        // A run is going until its end is handed in, so this is the stopped
        // step delivered: what follows is about where it was put.
        wait_for(
            &mut cx,
            agent.handle,
            "the stopped step to be delivered",
            |cx| cx.update(|cx| !ws.read(cx).shell_running()),
        );
        wait_for(
            &mut cx,
            agent.handle,
            "the shell and its child to die",
            |_| !alive(&shell) && !alive(&child),
        );
        let stopped_rows = |cx: &mut HeadlessAppContext| {
            agent
                .blocks(cx)
                .iter()
                .filter(|block| {
                    matches!(
                        block,
                        Block::ToolCall { name, result: Some(result), .. }
                            if name == "run" && agent::present::is_unfinished_step(result)
                    )
                })
                .count()
        };
        if turn {
            // The turn goes on, nothing was sent to the agent, and the run
            // waits out the turn instead of landing between its steps (it was
            // delivered above).
            cx.update(|cx| assert!(ws.read(cx).conversation.running()));
            assert!(agent.seen().is_empty(), "{:?}", agent.seen());
            assert_eq!(stopped_rows(&mut cx), 0);
            press_stop(&mut cx);
            assert_eq!(agent.wait_for_seen(&mut cx, 1)[0], Seen::Cancel);
            agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);
        } else {
            wait_for(&mut cx, agent.handle, "the stopped step", |cx| {
                stopped_rows(cx) == 1
            });
        }
        wait_for(&mut cx, agent.handle, "the stopped step", |cx| {
            stopped_rows(cx) == 1
        });
        cx.update(|cx| assert!(!ws.read(cx).shell_runs().is_asking(), "nothing to save"));
    }
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    answers_reach_the_agent(context());
    a_held_call_is_a_notice_not_a_failure(context());
    the_composers_stop_ends_a_running_turn_in_both_views(context());
    the_trace_plane_hears_esc_and_leaves_the_question_its_keys(context());
    shell_runs_go_with_the_next_message(context());
    a_shell_command_runs_in_the_sessions_own_folder(context());
    stop_stops_a_running_command(context());
    the_aside_is_kept_or_dismissed(context());
    esc_walks_the_ladder(context());
    the_keyboard_is_never_the_questions_while_something_is_open(context());
    a_question_never_takes_the_keyboard_from_a_sheet(context());
    a_question_outside_a_turn_and_the_pane(context());
    problem_buttons_do_what_the_tui_offers(context());
}

/// The Trace view's plane and the keys: a press on it takes the keyboard
/// and `esc` there walks the composer's ladder (it stops the running turn);
/// while a question waits, a press on the plane still pans but leaves the
/// keyboard with the question card, so `n` denies.
pub(crate) fn the_trace_plane_hears_esc_and_leaves_the_question_its_keys(
    mut cx: HeadlessAppContext,
) {
    let lulu = repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS_BEFORE).unwrap();
    let agent = linked(&mut cx, lulu);
    agent.begin(&mut cx, "read the card");
    agent.apply(
        &mut cx,
        vec![
            AgentEvent::RequestStart {
                n: 1,
                model: "m".to_string(),
                sent: super::trace::sent(),
            },
            read("r1", SHELL_RS),
        ],
    );
    cx.update(|cx| {
        agent
            .ws
            .update(cx, |ws, cx| ws.set_view(lulu_app::views::View::Trace, cx));
    });
    render(&mut cx, agent.handle);
    let ground = |cx: &mut HeadlessAppContext| {
        let plane = cx
            .update_window(agent.handle.into(), |_, window, _| {
                window.find("trace-plane").bounds()
            })
            .unwrap();
        gpui_kit::point(plane.left() + px(12.), plane.bottom() - px(12.))
    };
    let at = ground(&mut cx);
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.drag(at, gpui_kit::point(at.x, at.y - px(30.)), cx);
    })
    .unwrap();
    render(&mut cx, agent.handle);
    press(&mut cx, agent.handle, "escape");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 1),
        [Seen::Cancel],
        "esc on the plane stops the turn"
    );

    // A question: a drag on the plane pans, and `n` still denies.
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    assert!(has(&mut cx, agent.handle, "question"));
    let pan = cx
        .update(|cx| agent.ws.read(cx).trace_state().pan())
        .unwrap();
    let at = ground(&mut cx);
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.drag(at, gpui_kit::point(at.x + px(40.), at.y - px(40.)), cx);
    })
    .unwrap();
    render(&mut cx, agent.handle);
    assert_ne!(
        cx.update(|cx| agent.ws.read(cx).trace_state().pan())
            .unwrap(),
        pan,
        "the press pans"
    );
    press(&mut cx, agent.handle, "n");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2)[1],
        Seen::Answer(1, ApprovalAnswer::Deny),
        "the question kept the keyboard"
    );
}
