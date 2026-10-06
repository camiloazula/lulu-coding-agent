use super::*;
use crate::app::Attachment;
use agent::config::BackendProtocol;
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
        Some(agent::ModelRef::new(BackendProtocol::OpenAi, "test-model")),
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
        .entry(BackendProtocol::OpenAi)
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
            .get(&BackendProtocol::OpenAi)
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

/// A thought settles as one row with its time, and keeps its whole text for
/// the detail view (`ctrl+o`, §9.5): no key unfolds it in scrollback.
#[test]
fn a_settled_thought_keeps_its_text_and_time() {
    let mut app = test_app();
    app.append_thinking("later ");
    app.append_thinking("reasoning");
    app.flush_active();
    match app.conversation.pending_blocks.last() {
        Some(TurnBlock::Thinking { text, elapsed_ms }) => {
            assert_eq!(text.as_str(), "later reasoning");
            assert!(elapsed_ms.is_some(), "stamped when it settles");
        }
        other => panic!("expected a settled thinking block, got {other:?}"),
    }
    let rows = crate::turn::render::block_to_lines(&app.conversation.pending_blocks[0], 80);
    assert_eq!(rows.len(), 1, "one row in scrollback: {rows:?}");
}
