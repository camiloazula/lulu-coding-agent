use super::*;
use crate::app::Attachment;
use agent::config::Provider;
use agent::Part;
use capability_permission::PermissionConfigExt;

fn img(id: usize) -> Attachment {
    Attachment {
        id,
        part: Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        },
    }
}

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(Provider::OpenAi, "test-model")),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

fn unique_tmp_path() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("lulu-app-config-{pid}-{nanos}-{n}.yaml"))
}

#[test]
fn runtime_save_persists_global_doc_not_project_merged_view() {
    let global = agent::Config {
        model: Some("anthropic:global".parse().unwrap()),
        ..agent::Config::default()
    };

    let mut merged = global.clone();
    merged.model = Some("openai:project".parse().unwrap());
    merged
        .providers
        .entry(Provider::OpenAi)
        .or_default()
        .base_url = Some("http://project-only.invalid/v1".into());

    let mut app = App::new(
        Some("openai:project".parse().unwrap()),
        Arc::new(merged),
        Arc::new(global),
        None,
        Vec::new(),
    );
    let path = unique_tmp_path();
    app.settings.config_writer = crate::config_writer::ConfigWriter::new(path.clone());

    app.persist_config("permission mode", |cfg| cfg.set_permission_mode("bypass"));

    assert_eq!(
        app.settings.config.model,
        Some("openai:project".parse().unwrap()),
        "runtime merged view keeps the project model"
    );
    assert_eq!(
        app.settings.global_config.model,
        Some("anthropic:global".parse().unwrap()),
        "global write authority must not adopt the project model"
    );
    assert!(
        app.settings
            .global_config
            .providers
            .get(&Provider::OpenAi)
            .and_then(|p| p.base_url.as_deref())
            .is_none(),
        "project provider base_url must not leak into global doc"
    );
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("bypass"),
        "the touched setting is still persisted to the global doc"
    );
    let raw = std::fs::read_to_string(&path).expect("global config written");
    assert!(raw.contains("bypass"));
    assert!(!raw.contains("openai:project"));
    assert!(!raw.contains("project-only.invalid"));
    std::fs::remove_file(path).ok();
}

#[test]
fn take_attachments_keeps_only_surviving_chips_and_clears() {
    let mut app = test_app();
    app.composer.attachments = vec![img(1), img(2), img(10)];
    // The user kept chips #1 and #10 but deleted #2's chip from the text.
    let parts = app.take_attachments_for("look at [Image #1] and [Image #10]");
    assert_eq!(
        parts.len(),
        2,
        "only attachments whose chip survives attach"
    );
    assert!(
        app.composer.attachments.is_empty(),
        "submit consumes the composer"
    );
}

#[test]
fn chip_one_is_not_matched_inside_chip_ten() {
    // The `]` anchors the chip: `[Image #1]` must not match in `[Image #10]`.
    let mut app = test_app();
    app.composer.attachments = vec![img(1)];
    let parts = app.take_attachments_for("only [Image #10] is here");
    assert!(parts.is_empty(), "#1 must not match inside #10");
}

#[test]
fn no_chips_in_text_drops_all_attachments() {
    let mut app = test_app();
    app.composer.attachments = vec![img(1), img(2)];
    let parts = app.take_attachments_for("plain message, chips were deleted");
    assert!(parts.is_empty());
    assert!(app.composer.attachments.is_empty());
}

fn thinking(text: &str, expanded: bool) -> TurnBlock {
    TurnBlock::Thinking {
        text: text.to_string(),
        elapsed_ms: Some(1),
        expanded,
    }
}

fn thinking_states(app: &App) -> Vec<bool> {
    app.conversation
        .transcript_cells
        .iter()
        .filter_map(|c| match &c.block {
            TurnBlock::Thinking { expanded, .. } => Some(*expanded),
            _ => None,
        })
        .collect()
}

#[test]
fn toggle_thinking_expands_then_collapses_the_whole_turn() {
    let mut app = test_app();
    // Prior turn — must stay untouched.
    app.push_transcript_cell(thinking("prior", false));
    app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
    // Current turn — two thinking segments split by a tool call.
    app.push_transcript_cell(thinking("a", false));
    app.push_transcript_cell(TurnBlock::ToolCall {
        call_id: "c".into(),
        name: "bash".into(),
        args: serde_json::Value::Null,
        status: crate::turn::ToolStatus::Done,
        result: None,
        elapsed_ms: Some(5),
    });
    app.push_transcript_cell(thinking("b", false));

    // First press: expand every thinking block in the current turn only.
    assert!(app.toggle_current_turn_thinking());
    assert_eq!(
        thinking_states(&app),
        vec![false, true, true],
        "prior-turn block stays collapsed; both current-turn blocks expand"
    );

    // Second press: collapse them all again.
    assert!(app.toggle_current_turn_thinking());
    assert_eq!(thinking_states(&app), vec![false, false, false]);
}

#[test]
fn toggle_thinking_from_mixed_state_forces_one_unified_state() {
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
    app.push_transcript_cell(thinking("a", false));
    app.push_transcript_cell(thinking("b", true));
    // First press flips the (false) turn intent to expanded and forces
    // every block to it — no per-block flip that would leave segments out
    // of sync.
    assert!(app.toggle_current_turn_thinking());
    assert_eq!(thinking_states(&app), vec![true, true]);
}

#[test]
fn toggle_thinking_is_a_noop_without_thinking_blocks() {
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
    assert!(!app.toggle_current_turn_thinking());
}

#[test]
fn thinking_settling_after_expand_inherits_the_expanded_state() {
    // The reported bug: Ctrl+R mid-turn expanded the settled blocks, but a
    // thinking segment that settled *afterwards* came in collapsed.
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
    app.push_transcript_cell(thinking("a", false));
    assert!(app.toggle_current_turn_thinking(), "user expands the turn");

    // A later thinking segment streams in and settles.
    app.append_thinking("later reasoning");
    app.flush_active();

    match app.conversation.pending_blocks.last() {
        Some(TurnBlock::Thinking { expanded, text, .. }) => {
            assert_eq!(text.as_str(), "later reasoning");
            assert!(*expanded, "a late block inherits the turn's expanded state");
        }
        other => panic!("expected a settled thinking block, got {other:?}"),
    }
}

#[test]
fn new_turn_resets_thinking_to_collapsed() {
    let mut app = test_app();
    app.turn.thinking_expanded = true;
    app.start_stream();
    assert!(
        !app.turn.thinking_expanded,
        "each turn starts with reasoning collapsed by default"
    );
}
