//! A loaded session printed (§9.4, Resume): what a flush prints of it, row
//! for row, and what a reflow prints again.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use agent::model::{Message, Part, Role};
use agent::turn::{Transcript, UserMessage};
use agent::{AgentErrorSource, AgentEvent};

use super::*;
use crate::app::App;

const WIDTH: u16 = 100;

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// The rows the next flush prints, as the terminal gets them.
fn printed(app: &mut App) -> Vec<String> {
    let lines = crate::scrollback::pending_lines(app, WIDTH as usize);
    crate::scrollback::wrap_rows(lines, WIDTH)
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect()
}

fn stamped(message: Message, run: &str) -> Message {
    message.stamped(Some(&Arc::from(run)), None)
}

/// A session of turns saved with their words alone: `q01` answered `a01`,
/// and so on.
fn words_only(turns: usize) -> Saved {
    let mut messages = Vec::new();
    for n in 1..=turns {
        messages.push(Message::user(format!("q{n:02}")));
        messages.push(Message::assistant_text(format!("a{n:02}")));
    }
    Saved {
        messages,
        recorded: Recorded::default(),
    }
}

/// A turn being scripted on a reducer of its own, as the session layer's
/// record keeps it.
struct Script {
    t: Transcript,
    at: Instant,
}

impl Script {
    fn new() -> Self {
        let mut t = Transcript::new();
        let at = Instant::now();
        t.set_clock_origin(
            at,
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_431_089),
        );
        Self { t, at }
    }

    fn ask(&mut self, text: &str) {
        self.t.begin_at(
            Some(UserMessage {
                text: text.to_string(),
                verb_len: None,
            }),
            self.at,
        );
    }

    fn on(&mut self, event: AgentEvent) {
        self.t.apply_at(&event, self.at);
    }

    fn wait(&mut self, ms: u64) {
        self.at += Duration::from_millis(ms);
    }

    /// A call to `name` with `args` that ends `result` after 8 seconds.
    fn step(&mut self, id: &str, name: &str, args: serde_json::Value, result: String) {
        self.on(AgentEvent::ToolStart {
            name: name.to_string(),
            label: agent::capabilities_core::tool_label(name, &args),
            args,
            call_id: id.to_string(),
        });
        self.wait(8_000);
        self.on(AgentEvent::ToolEnd {
            call_id: id.to_string(),
            result,
            held: None,
        });
    }

    /// The three steps of a turn of work: an edit that adds two lines and
    /// removes one, a read, a run.
    fn work(&mut self) {
        self.step(
            "e1",
            "edit",
            serde_json::json!({ "path": "src/a.rs" }),
            serde_json::json!({
                "code": "ok",
                "data": { "path": "src/a.rs", "before": "one\n", "after": "two\nthree\n" },
            })
            .to_string(),
        );
        self.step(
            "r1",
            "read",
            serde_json::json!({ "path": "src/b.rs" }),
            r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
        );
        self.step(
            "b1",
            "bash",
            serde_json::json!({ "command": "cargo test" }),
            r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"ok"}}"#.to_string(),
        );
    }

    fn answer(&mut self, text: &str) {
        self.on(AgentEvent::TextDelta {
            data: text.to_string(),
        });
        self.wait(800);
        self.on(AgentEvent::Done {
            input_tokens: 6_100,
            output_tokens: 412,
        });
        self.on(AgentEvent::TurnIdle);
    }

    fn fail(&mut self) {
        self.on(AgentEvent::Error {
            source: AgentErrorSource::Run,
            message: "connection refused".to_string(),
        });
        self.on(AgentEvent::TurnIdle);
    }
}

/// `print_saved` after the load's notice, as the load does it.
fn load(app: &mut App, saved: &Saved) -> Vec<String> {
    crate::slash::sys_msg(app, agent::present::session_loaded("3fa2c1"));
    print_saved(app, saved);
    printed(app)
}

/// A long session prints its last ten turns under one line for the rest,
/// after the load's notice, and the reducer holds every turn: `/copy` takes
/// the last answer and `/copy 12` the first.
#[test]
fn a_long_session_prints_its_last_ten_turns_under_one_line() {
    assert_eq!(RESUME_TURNS, 10);
    let mut app = test_app();
    let rows = load(&mut app, &words_only(12));
    assert_eq!(rows[0], "  → Session loaded: 3fa2c1.", "{rows:#?}");
    assert_eq!(rows[1], "  … 2 earlier turns", "{rows:#?}");
    assert_eq!(
        rows[2],
        format!("  → {}", agent::present::UNRECORDED),
        "said once over turns saved without their steps: {rows:#?}"
    );
    let messages: Vec<&String> = rows.iter().filter(|row| row.starts_with("  ▌ ")).collect();
    assert_eq!(messages.len(), RESUME_TURNS, "{rows:#?}");
    assert_eq!(messages[0], "  ▌ q03");
    assert_eq!(messages[9], "  ▌ q12");
    assert!(!rows
        .iter()
        .any(|row| row.contains("q01") || row.contains("a02")));
    let at = rows.iter().position(|row| row == "  ▌ q12").unwrap();
    // The answer's paragraph ends on its blank row, as a reflow prints it.
    assert_eq!(rows[at + 1..], ["", "  a12", ""], "{rows:#?}");

    let transcript = &app.conversation.transcript;
    assert_eq!(transcript.turn_count(), 12);
    assert_eq!(transcript.answer_back(1).as_deref(), Some("a12"));
    assert_eq!(transcript.answer_back(12).as_deref(), Some("a01"));
    assert!(printed(&mut app).is_empty(), "printed once");
}

/// A session of ten turns or fewer prints them all, and no line for
/// earlier turns; one with no turns prints its notice alone.
#[test]
fn a_short_session_prints_every_turn() {
    let mut app = test_app();
    let rows = load(&mut app, &words_only(3));
    assert!(!rows.iter().any(|row| row.contains("earlier")), "{rows:#?}");
    assert_eq!(rows.iter().filter(|row| row.starts_with("  ▌ ")).count(), 3);

    let mut app = test_app();
    let rows = load(&mut app, &Saved::default());
    assert_eq!(rows, ["  → Session loaded: 3fa2c1."]);
}

/// A recorded turn of three steps prints folded: your message, its work as
/// one row in the SDK's words, the answer, and the footer with its time and
/// tokens, the steps being the row's to say. The last turn, one step,
/// prints its step and its footer says it.
#[test]
fn a_recorded_turn_prints_its_work_as_one_row() {
    let mut script = Script::new();
    script.ask("fix the bridge");
    script.work();
    script.answer("Fixed it.");
    script.ask("and run it");
    script.step(
        "b2",
        "bash",
        serde_json::json!({ "command": "cargo run" }),
        r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"ran"}}"#.to_string(),
    );
    script.answer("It runs.");
    let saved = Saved {
        messages: vec![
            stamped(Message::user("fix the bridge"), "r1"),
            stamped(Message::assistant_text("Fixed it."), "r1"),
            stamped(Message::user("and run it"), "r2"),
            stamped(Message::assistant_text("It runs."), "r2"),
        ],
        recorded: Recorded::of(&script.t, &["r1", "r2"]),
    };
    let mut app = test_app();
    let rows = load(&mut app, &saved);
    let first: Vec<&str> = rows[..9].iter().map(String::as_str).collect();
    assert_eq!(
        first,
        [
            "  → Session loaded: 3fa2c1.",
            "",
            "  ▌ fix the bridge",
            "",
            "  ▸ 3 steps · +2 −1 · 24.8s",
            "",
            "  Fixed it.",
            "",
            "  24.8s · 6.1k in · 412 out",
        ],
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("src/b.rs")),
        "the folded work prints no step: {rows:#?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.starts_with("  ✓ Run") && row.contains("cargo run")),
        "one step is left as it is: {rows:#?}"
    );
    assert_eq!(rows.last().unwrap(), "  1 step · 8.8s · 6.1k in · 412 out");
    assert!(!rows.iter().any(|row| row.contains("Saved without")));

    // The detail view's turns still hold every step.
    let turns = app.conversation.transcript.turns();
    assert_eq!(turns[0].steps, 3);
}

/// The last turn, ended in a failure, prints its steps and its problem, so
/// what went wrong is read; an earlier turn that failed folds its work and
/// keeps its problem in view.
#[test]
fn a_failed_turn_prints_its_problem_and_its_steps_while_it_is_last() {
    let mut script = Script::new();
    script.ask("first try");
    script.work();
    script.fail();
    script.ask("second try");
    script.work();
    script.fail();
    let saved = Saved {
        messages: vec![
            stamped(Message::user("first try"), "r1"),
            stamped(Message::user("second try"), "r2"),
        ],
        recorded: Recorded::of(&script.t, &["r1", "r2"]),
    };
    let mut app = test_app();
    let rows = load(&mut app, &saved);
    let second = rows
        .iter()
        .position(|row| row == "  ▌ second try")
        .unwrap_or_else(|| panic!("{rows:#?}"));
    let (before, after) = rows.split_at(second);
    assert!(
        before.iter().any(|row| row.starts_with("  ▸ 3 steps")),
        "{before:#?}"
    );
    assert!(before.iter().any(|row| row.contains("The turn failed")));
    assert!(!before.iter().any(|row| row.contains("src/b.rs")));
    assert!(
        !after.iter().any(|row| row.starts_with("  ▸ ")),
        "{after:#?}"
    );
    assert!(after.iter().any(|row| row.contains("src/b.rs")));
    assert!(after.iter().any(|row| row.contains("The turn failed")));
}

/// A `!cmd` saved into a message prints as the step it was live, before the
/// message, and is no part of your words.
#[test]
fn a_saved_cmd_prints_as_its_step_before_the_message() {
    let run = "The user ran a shell command before this message; it succeeded.\n\
               $ ls\n```text\na.rs\n```";
    let saved = Saved {
        messages: vec![
            Message::new(
                Role::User,
                vec![
                    Part::Text {
                        content: "what is in src?".into(),
                    },
                    Part::Text {
                        content: run.into(),
                    },
                ],
            ),
            Message::assistant_text("One file."),
        ],
        recorded: Recorded::default(),
    };
    let mut app = test_app();
    let rows = load(&mut app, &saved);
    let step = rows
        .iter()
        .position(|row| row.starts_with("  ✓ Run") && row.contains("ls"))
        .unwrap_or_else(|| panic!("{rows:#?}"));
    let message = rows.iter().position(|row| row.starts_with("  ▌ ")).unwrap();
    assert!(step < message, "{rows:#?}");
    assert_eq!(rows[message], "  ▌ what is in src?");
    assert!(!rows.iter().any(|row| row.contains("The user ran")));
}

/// A second load forgets what the first printed, and prints its own.
#[test]
fn a_cleared_conversation_forgets_what_it_folded() {
    let mut app = test_app();
    load(&mut app, &words_only(12));
    app.forget_conversation();
    assert!(app.conversation.folds.hidden.is_empty());
    assert!(app.conversation.folds.before.is_empty());
    let rows = load(&mut app, &words_only(2));
    assert_eq!(rows.iter().filter(|row| row.starts_with("  ▌ ")).count(), 2);
}
