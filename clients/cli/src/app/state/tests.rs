use super::*;
use crate::app::Attachment;
use agent::config::ProviderName;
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
        Some(agent::ModelRef::new(ProviderName::openai(), "test-model")),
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
        .entry(ProviderName::openai())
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
            .get(&ProviderName::openai())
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

/// The live document takes what each save wrote: a key entered here, another
/// process re-pointing the provider and entering its own key, then two more
/// saves of anything. The first of those drops this document's mark (the file
/// says another address) and the second must not bring it back.
#[test]
fn a_mark_the_writer_dropped_does_not_come_back_with_the_next_save() {
    use agent::credentials::SecretString;
    let y = ProviderName::new("Y").unwrap();
    let section = |port: u16| agent::config::schema::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some(format!("http://localhost:{port}/v1")),
        ..Default::default()
    };
    let path = unique_tmp_path();
    let mut seed = agent::Config::default();
    seed.providers.insert(y.clone(), section(2));
    agent::config::save_config_to_path(&path, &seed).unwrap();
    let global = agent::config::read_config_file(&path).unwrap();
    let mut app = App::new(
        None,
        Arc::new(global.clone()),
        Arc::new(global),
        None,
        Vec::new(),
    );
    app.settings.config_writer = crate::config_writer::ConfigWriter::new(path.clone());

    app.persist_config("key", |cfg| {
        cfg.apply_key_change(&y, Some(SecretString::from("k2".to_string())));
    });
    assert_eq!(
        app.settings.global_config.changed_this_session,
        agent::config::schema::SessionChanges::default(),
        "a save ends the claims it acted on"
    );

    // Another process moves Y to :3 and enters its own key.
    let mut other = agent::config::read_config_file(&path).unwrap();
    other.claim_key_mark(&y);
    other.provider_mut(&y).base_url = Some("http://localhost:3/v1".to_string());
    other.apply_key_change(&y, Some(SecretString::from("k3".to_string())));
    agent::config::save_config_to_path(&path, &other).unwrap();

    for mode in ["bypass", "default"] {
        app.persist_config("mode", |cfg| cfg.set_permission_mode(mode));
        let saved = agent::config::read_config_file(&path).unwrap();
        assert!(
            !saved.providers[&y].has_keyring_secret,
            "{mode}: the file says :2, the keyring holds the key for :3"
        );
        assert!(!app.settings.global_config.providers[&y].has_keyring_secret);
    }
    std::fs::remove_file(path).ok();
}

fn app_over(path: &std::path::Path, global: agent::Config) -> App {
    let mut app = App::new(
        None,
        Arc::new(global.clone()),
        Arc::new(global),
        None,
        Vec::new(),
    );
    app.settings.config_writer = crate::config_writer::ConfigWriter::new(path.to_path_buf());
    app
}

fn y_at(port: u16) -> agent::config::schema::ProviderConfig {
    agent::config::schema::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some(format!("http://localhost:{port}/v1")),
        ..Default::default()
    }
}

/// A reload replaces the live documents with what the file says; the panel key
/// that follows (`record_config_mtime`, which runs after every key, a write or
/// not) must not put the previous write's marks over them.
#[test]
fn a_reload_is_not_overwritten_by_an_old_settlement() {
    use agent::credentials::SecretString;
    let y = ProviderName::new("Y").unwrap();
    let path = unique_tmp_path();
    let mut seed = agent::Config::default();
    seed.providers.insert(y.clone(), y_at(2));
    agent::config::save_config_to_path(&path, &seed).unwrap();
    let mut app = app_over(&path, agent::config::read_config_file(&path).unwrap());

    // This process saves something: that write said Y has no mark.
    app.persist_config("mode", |cfg| cfg.set_permission_mode("bypass"));
    // Another process enters Y's key; this process reloads from the file.
    let mut other = agent::config::read_config_file(&path).unwrap();
    other.apply_key_change(&y, Some(SecretString::from("k".to_string())));
    agent::config::save_config_to_path(&path, &other).unwrap();
    let fresh = Arc::new(agent::config::read_config_file(&path).unwrap());
    app.settings.global_config = Arc::clone(&fresh);
    app.settings.config = fresh;

    // A key in a panel: a flush that wrote nothing.
    app.record_config_mtime();
    assert!(app.settings.global_config.providers[&y].has_keyring_secret);
    assert!(app.settings.config.providers[&y].has_keyring_secret);
    std::fs::remove_file(path).ok();
}

/// A save that FAILED keeps no claims: this process re-pointed Y holding a key
/// and the write failed; another process, whose view is right (the file still
/// says `:2`), entered a key for `:2`; the next save, which works, must not mark
/// `:3`.
#[test]
fn a_failed_save_leaves_no_claim_to_license_a_mark_later() {
    use agent::credentials::SecretString;
    let y = ProviderName::new("Y").unwrap();
    let good = unique_tmp_path();
    let mut seed = agent::Config::default();
    seed.providers.insert(y.clone(), y_at(2));
    agent::config::save_config_to_path(&good, &seed).unwrap();
    let mut app = app_over(&good, agent::config::read_config_file(&good).unwrap());
    // A writer whose directory is not there: every write fails.
    let bad = std::env::temp_dir()
        .join(format!("lulu-no-such-dir-{}", std::process::id()))
        .join("config.yaml");
    app.settings.config_writer = crate::config_writer::ConfigWriter::new(bad);

    app.persist_config("key and address", |cfg| {
        cfg.claim_key_mark(&y);
        cfg.provider_mut(&y).base_url = Some("http://localhost:3/v1".to_string());
        cfg.apply_key_change(&y, Some(SecretString::from("k3".to_string())));
    });
    assert_eq!(
        app.settings.global_config.changed_this_session,
        agent::config::schema::SessionChanges::default(),
        "a failed save ends its claims"
    );

    // Another process enters a key for :2; this one saves, and it works.
    let mut other = agent::config::read_config_file(&good).unwrap();
    other.apply_key_change(&y, Some(SecretString::from("k2".to_string())));
    agent::config::save_config_to_path(&good, &other).unwrap();
    app.settings.config_writer = crate::config_writer::ConfigWriter::new(good.clone());
    app.persist_config("mode", |cfg| cfg.set_permission_mode("bypass"));

    let saved = agent::config::read_config_file(&good).unwrap();
    assert_eq!(
        saved.provider_base_url(&y).as_deref(),
        Some("http://localhost:3/v1")
    );
    assert!(
        !saved.providers[&y].has_keyring_secret,
        "the key at the keyring was entered for :2"
    );
    std::fs::remove_file(good).ok();
}
