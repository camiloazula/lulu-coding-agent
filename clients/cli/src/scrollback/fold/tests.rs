//! Reads and searches fold as the run goes (design spec §9.6): driven by the
//! agent's events through the real handler, printed through the real flush.

use agent::AgentEvent;
use ratatui::text::Line;

use crate::app::App;
use crate::events::agent_events::handle_agent_event;
use crate::turn::TurnBlock;

fn app() -> App {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        std::sync::Arc::new(agent::Config::default()),
        std::sync::Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    );
    app.start_stream();
    app
}

fn text(lines: &[Line<'_>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .filter(|row| !row.is_empty())
        .collect()
}

/// What one frame prints into scrollback, as text.
fn printed(app: &mut App) -> Vec<String> {
    text(&crate::scrollback::pending_lines(app, 60))
}

/// What the live area draws above the live line, as text.
fn live(app: &App) -> Vec<String> {
    text(&crate::tui::active::active_lines(app, 60))
}

async fn start(app: &mut App, id: &str, name: &str, args: serde_json::Value) {
    let event = AgentEvent::ToolStart {
        label: crate::registration::label_of(name, &args),
        call_id: id.to_string(),
        name: name.to_string(),
        args,
    };
    handle_agent_event(app, event).await;
}

async fn end(app: &mut App, id: &str) {
    let event = AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: r#"{"code":"ok","summary":"done"}"#.to_string(),
        held: None,
    };
    handle_agent_event(app, event).await;
}

async fn read(app: &mut App, path: &str) {
    start(app, path, "read", serde_json::json!({ "path": path })).await;
    end(app, path).await;
}

/// Reads wait in the live area while more may come; the third folds them,
/// and the run prints as one row when a step of another kind starts.
#[tokio::test]
async fn three_reads_in_a_row_print_as_one_row() {
    let mut app = app();
    read(&mut app, "a.rs").await;
    assert!(
        printed(&mut app).is_empty(),
        "held: another read may follow"
    );
    assert!(
        live(&app)[0].starts_with("  ✓ Read    a.rs"),
        "{:?}",
        live(&app)
    );

    read(&mut app, "b.rs").await;
    start(
        &mut app,
        "c.rs",
        "read",
        serde_json::json!({ "path": "c.rs" }),
    )
    .await;
    assert!(
        printed(&mut app).is_empty(),
        "the read running now may join"
    );
    let rows = live(&app);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[2].starts_with("  ⊙ Read    c.rs"), "{rows:?}");

    end(&mut app, "c.rs").await;
    assert!(printed(&mut app).is_empty());
    let rows = live(&app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("  ✓ Read    3 files  ▸"), "{rows:?}");

    start(&mut app, "e", "edit", serde_json::json!({ "path": "d.rs" })).await;
    let rows = printed(&mut app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("  ✓ Read    3 files  ▸"), "{rows:?}");
    assert!(app.conversation.transcript.held_steps.is_empty());
    assert!(matches!(
        app.conversation.transcript.transcript_cells.last().map(|cell| &cell.block),
        Some(TurnBlock::Steps { steps }) if steps.len() == 3
    ));
    assert!(
        live(&app)[0].starts_with("  ⊙ Edit    d.rs"),
        "{:?}",
        live(&app)
    );
}

/// Two reads stay two rows, printed once the model starts to answer.
#[tokio::test]
async fn fewer_than_three_print_one_row_each() {
    let mut app = app();
    read(&mut app, "a.rs").await;
    read(&mut app, "b.rs").await;
    assert!(printed(&mut app).is_empty());
    handle_agent_event(
        &mut app,
        AgentEvent::TextDelta {
            data: "Both files agree.".to_string(),
        },
    )
    .await;
    let rows = printed(&mut app);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].starts_with("  ✓ Read    a.rs"), "{rows:?}");
    assert!(rows[1].starts_with("  ✓ Read    b.rs"), "{rows:?}");
}

/// A search after reads ends the reads' run and starts its own; the end of
/// the turn prints what is held.
#[tokio::test]
async fn another_verb_or_the_end_of_the_turn_releases_the_run() {
    let mut app = app();
    for path in ["a.rs", "b.rs", "c.rs"] {
        read(&mut app, path).await;
    }
    start(
        &mut app,
        "s",
        "text_search",
        serde_json::json!({ "pattern": "fn main" }),
    )
    .await;
    end(&mut app, "s").await;
    let rows = printed(&mut app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("  ✓ Read    3 files  ▸"), "{rows:?}");
    assert!(
        live(&app)[0].starts_with("  ✓ Search  \"fn main\""),
        "{:?}",
        live(&app)
    );

    handle_agent_event(
        &mut app,
        AgentEvent::Done {
            input_tokens: 10,
            output_tokens: 2,
        },
    )
    .await;
    let rows = printed(&mut app);
    assert!(rows[0].starts_with("  ✓ Search  \"fn main\""), "{rows:?}");
    assert!(live(&app).is_empty());
}

/// A failed read is never folded away: it prints with its error.
#[tokio::test]
async fn a_failed_read_is_its_own_row() {
    let mut app = app();
    read(&mut app, "a.rs").await;
    start(
        &mut app,
        "b",
        "read",
        serde_json::json!({ "path": "gone.rs" }),
    )
    .await;
    handle_agent_event(
        &mut app,
        AgentEvent::ToolEnd {
            call_id: "b".to_string(),
            result: r#"{"code":"error","error":"gone.rs: no such file"}"#.to_string(),
            held: None,
        },
    )
    .await;
    let rows = printed(&mut app);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[0].starts_with("  ✓ Read    a.rs "), "{rows:?}");
    assert!(rows[1].starts_with("  ✗ Read    gone.rs "), "{rows:?}");
    assert_eq!(rows[2], "    └ gone.rs: no such file");
}
