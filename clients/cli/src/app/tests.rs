use super::App;
use crate::app::Attachment;
use crate::turn::TurnBlock;
use agent::config::ProviderName;
use agent::Part;
use capability_permission::PermissionConfigExt;
use std::sync::Arc;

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
        .map_or(0, |since_epoch| since_epoch.as_nanos());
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
    app.settings.config_writer = agent::config_writer::ConfigWriter::new(path.clone());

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
            .and_then(|provider| provider.base_url.as_deref())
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
    // The user kept chips `#1` and `#10` but deleted `#2`'s chip from the text.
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
fn recalling_a_history_entry_brings_its_images_back_once() {
    let mut app = test_app();
    app.keep_images_in_history("look [Image #4]", vec![img(4)]);
    assert_eq!(app.composer.history.entries(), ["look [Image #4]"]);

    app.history_up();
    app.history_up();
    assert_eq!(app.composer.input_buf, "look [Image #4]");
    assert_eq!(app.composer.attachments.len(), 1, "once, not per recall");
    assert_eq!(app.take_attachments_for("look [Image #4]").len(), 1);
}

#[test]
fn the_history_cap_forgets_the_images_of_the_entries_it_drops() {
    let mut app = test_app();
    app.keep_images_in_history("look [Image #4]", vec![img(4)]);
    app.seed_input_history((0..2_000).map(|n| format!("prompt {n}")).collect());
    assert!(!app
        .composer
        .history
        .entries()
        .contains(&"look [Image #4]".to_string()));
    assert!(!app.composer.history.has_attachments());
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
/// the detail view (`ctrl+o`): no key unfolds it in scrollback.
#[test]
fn a_settled_thought_keeps_its_text_and_time() {
    let mut app = test_app();
    app.append_thinking("later ");
    app.append_thinking("reasoning");
    app.flush_active();
    match app.conversation.transcript.pending_blocks.last() {
        Some(TurnBlock::Thinking { text, elapsed_ms }) => {
            assert_eq!(text.as_str(), "later reasoning");
            assert!(elapsed_ms.is_some(), "stamped when it settles");
        }
        other => panic!("expected a settled thinking block, got {other:?}"),
    }
    let rows =
        crate::turn::render::block_to_lines(&app.conversation.transcript.pending_blocks[0], 80);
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
    app.settings.config_writer = agent::config_writer::ConfigWriter::new(path.clone());

    app.persist_config("key", |cfg| {
        cfg.apply_key_change(&y, Some(SecretString::from("k2".to_string())));
    });
    assert_eq!(
        app.settings.global_config.save_base.changed_this_session,
        agent::config::schema::SessionChanges::default(),
        "a save ends the claims it acted on"
    );

    // Another process moves Y to :3 and enters its own key.
    let mut other = agent::config::read_config_file(&path).unwrap();
    other.claim_key_mark(&y);
    other.provider_mut(&y).base_url = Some("http://localhost:3/v1".to_string());
    other.apply_key_change(&y, Some(SecretString::from("k3".to_string())));
    agent::config::save_config_to_path(&path, &other).unwrap();

    for mode in ["bypass", "manual"] {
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

fn app_over(path: &std::path::Path, global_cfg: agent::Config) -> App {
    let mut app = App::new(
        None,
        Arc::new(global_cfg.clone()),
        Arc::new(global_cfg),
        None,
        Vec::new(),
    );
    app.settings.config_writer = agent::config_writer::ConfigWriter::new(path.to_path_buf());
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
/// that follows (`record_config_stamp`, which runs after every key, a write or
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
    app.record_config_stamp();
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
    app.settings.config_writer = agent::config_writer::ConfigWriter::new(bad);

    app.persist_config("key and address", |cfg| {
        cfg.claim_key_mark(&y);
        cfg.provider_mut(&y).base_url = Some("http://localhost:3/v1".to_string());
        cfg.apply_key_change(&y, Some(SecretString::from("k3".to_string())));
    });
    assert_eq!(
        app.settings.global_config.save_base.changed_this_session,
        agent::config::schema::SessionChanges::default(),
        "a failed save ends its claims"
    );

    // Another process enters a key for :2; this one saves, and it works.
    let mut other = agent::config::read_config_file(&good).unwrap();
    other.apply_key_change(&y, Some(SecretString::from("k2".to_string())));
    agent::config::save_config_to_path(&good, &other).unwrap();
    app.settings.config_writer = agent::config_writer::ConfigWriter::new(good.clone());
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

/// Sets the modification time of `path` to `secs` after the epoch, and gives
/// the stamp the file has then.
fn stamp(path: &std::path::Path, secs: u64) -> agent::config::FileStamp {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    crate::app::file_stamp(path).unwrap()
}

/// The file as the watcher last saw it: saved, at a time of its own.
fn seen_file(app_secs: u64) -> (std::path::PathBuf, App, agent::config::FileStamp) {
    let path = unique_tmp_path();
    let mut seed = agent::Config::default();
    seed.providers
        .insert(ProviderName::new("Y").unwrap(), y_at(2));
    agent::config::save_config_to_path(&path, &seed).unwrap();
    let seen = stamp(&path, app_secs);
    let mut app = app_over(&path, agent::config::read_config_file(&path).unwrap());
    app.settings.config_stamp = Some(seen);
    (path, app, seen)
}

/// Another process adds a provider to the file, at a time of its own.
fn external_edit(path: &std::path::Path, secs: u64) {
    let mut other = agent::config::read_config_file(path).unwrap();
    other
        .providers
        .insert(ProviderName::new("Z").unwrap(), y_at(9));
    agent::config::save_config_to_path(path, &other).unwrap();
    stamp(path, secs);
}

/// The watcher's own test: the file's time is not the baseline.
fn watcher_would_reload(app: &App, path: &std::path::Path) -> bool {
    crate::app::file_stamp(path) != app.settings.config_stamp
}

/// The process's own save moves the baseline to the time it left the file
/// at, so the watcher does not reload what we wrote (single-process use).
#[test]
fn our_own_save_is_not_taken_for_an_external_edit() {
    let (path, mut app, seen) = seen_file(500);
    app.persist_config("mode", |cfg| cfg.set_permission_mode("bypass"));
    assert_ne!(app.settings.config_stamp, Some(seen), "moved");
    assert!(!watcher_would_reload(&app, &path));
    // And again: each save follows the last.
    app.persist_config("mode", |cfg| cfg.set_permission_mode("manual"));
    assert!(!watcher_would_reload(&app, &path));
    std::fs::remove_file(path).ok();
}

/// Another process wrote between the last time the file was seen and our save
/// (it can be a whole turn: the watcher does not run while one streams): the
/// save must not take the edit for its own, or this process never reloads it.
/// The baseline stays, and the watcher, once the turn is over, sees a file that
/// is not the one it saw.
#[test]
fn an_edit_by_another_process_before_our_save_is_not_swallowed() {
    let (path, mut app, seen) = seen_file(500);
    app.turn.is_streaming = true;
    external_edit(&path, 900);
    app.persist_config("mode", |cfg| cfg.set_permission_mode("bypass"));
    assert_eq!(app.settings.config_stamp, Some(seen), "the baseline stays");
    assert!(watcher_would_reload(&app, &path));
    // What the reload reads: the provider the other process added is kept.
    let on_disk = agent::config::read_config_file(&path).unwrap();
    assert!(on_disk
        .providers
        .contains_key(&ProviderName::new("Z").unwrap()));
    std::fs::remove_file(path).ok();
}

/// The same edit, then a second save of ours: the second finds the file as the
/// first left it, but the baseline is still the old one, and stays.
#[test]
fn a_later_save_of_ours_does_not_hide_an_edit_either() {
    let (path, mut app, seen) = seen_file(500);
    external_edit(&path, 900);
    app.persist_config("mode", |cfg| cfg.set_permission_mode("bypass"));
    app.persist_config("mode", |cfg| cfg.set_permission_mode("manual"));
    assert_eq!(app.settings.config_stamp, Some(seen));
    assert!(watcher_would_reload(&app, &path));
    std::fs::remove_file(path).ok();
}

/// Every panel key calls `record_config_stamp`, a write or not: a key that
/// wrote nothing must not take the file's time as the baseline.
#[test]
fn a_key_that_wrote_nothing_does_not_swallow_an_edit() {
    let (path, mut app, seen) = seen_file(500);
    external_edit(&path, 900);
    app.record_config_stamp();
    assert_eq!(app.settings.config_stamp, Some(seen));
    assert!(watcher_would_reload(&app, &path));
    std::fs::remove_file(path).ok();
}

fn trace(lines: usize) -> String {
    (1..=lines)
        .map(|n| format!("  at frame {n}\n"))
        .collect::<Vec<_>>()
        .concat()
}

/// The text of the paste chip in the input, from the first `[` to the `]`.
fn chip_in(app: &App) -> String {
    let buf = &app.composer.input_buf;
    let start = buf.find('[').expect("a chip");
    buf[start..=buf.find(']').expect("a chip")].to_string()
}

#[test]
fn a_short_paste_goes_in_as_it_is() {
    let mut app = test_app();
    app.paste_into_input("one\ntwo\nthree");
    assert_eq!(app.composer.input_buf, "one\ntwo\nthree");
    assert!(app.composer.pastes.is_empty());
}

#[test]
fn a_long_paste_shows_a_chip_and_keeps_the_text() {
    let mut app = test_app();
    let pasted = trace(212);
    app.paste_into_input(&pasted);
    assert_eq!(app.composer.input_buf, "[Pasted text #1 · 212 lines]");
    assert_eq!(
        app.composer.cursor_pos,
        app.composer.input_buf.chars().count()
    );
    assert_eq!(app.expand_pastes(&app.composer.input_buf), pasted);
}

#[test]
fn a_paste_with_windows_line_ends_is_held_with_unix_ones() {
    let mut app = test_app();
    app.paste_into_input(&"row\r\n".repeat(10));
    assert_eq!(app.expand_pastes(&chip_in(&app)), "row\n".repeat(10));
}

#[test]
fn the_text_lands_where_the_chip_sits() {
    let mut app = test_app();
    app.paste_into_input(&"x".repeat(900));
    let chip = chip_in(&app);
    let message = format!("look at {chip}, then fix it");
    assert_eq!(
        app.expand_pastes(&message),
        format!("look at {}, then fix it", "x".repeat(900))
    );
}

#[test]
fn each_paste_has_its_own_chip_even_for_the_same_text() {
    let mut app = test_app();
    app.paste_into_input(&trace(5));
    app.insert_str(" ");
    app.paste_into_input(&trace(5));
    assert_eq!(
        app.composer.input_buf,
        "[Pasted text #1 · 5 lines] [Pasted text #2 · 5 lines]"
    );
    assert_eq!(
        app.expand_pastes(&app.composer.input_buf),
        format!("{} {}", trace(5), trace(5))
    );
}

#[test]
fn chips_share_their_numbers_with_images() {
    let mut app = test_app();
    app.composer.next_attachment_id = 4;
    app.paste_into_input(&trace(9));
    assert_eq!(app.composer.input_buf, "[Pasted text #4 · 9 lines]");
    assert_eq!(app.composer.next_attachment_id, 5);
}

#[test]
fn an_edited_chip_is_text_again() {
    let mut app = test_app();
    app.paste_into_input(&trace(9));
    let edited = chip_in(&app).replace("9 lines", "8 lines");
    assert_eq!(app.expand_pastes(&edited), edited);
    let unknown = "[Pasted text #7 · 9 lines]";
    assert_eq!(app.expand_pastes(unknown), unknown);
}

#[test]
fn a_chip_inside_a_pasted_text_is_that_text_not_another_paste() {
    let mut app = test_app();
    app.paste_into_input(&trace(9));
    let first = chip_in(&app);
    // A second paste that quotes the first one's chip.
    let quoting = format!("{first}\n{}", trace(9));
    app.paste_into_input(&quoting);
    let second = app.composer.input_buf[app.composer.input_buf.rfind('[').unwrap()..].to_string();
    assert_eq!(app.expand_pastes(&second), quoting);
}

#[test]
fn backspace_after_a_chip_removes_all_of_it() {
    let mut app = test_app();
    app.insert_str("why ");
    app.paste_into_input(&trace(9));
    app.delete_before();
    assert_eq!(app.composer.input_buf, "why ");
    assert_eq!(app.composer.cursor_pos, 4);
}

#[test]
fn delete_before_a_chip_removes_all_of_it() {
    let mut app = test_app();
    app.insert_str("why ");
    app.paste_into_input(&trace(9));
    app.insert_str(" now");
    app.composer.cursor_pos = 4;
    app.delete_after();
    assert_eq!(app.composer.input_buf, "why  now");
    assert_eq!(app.composer.cursor_pos, 4);
}

#[test]
fn backspace_inside_a_chip_takes_a_char_and_the_chip_is_text_again() {
    let mut app = test_app();
    app.paste_into_input(&trace(9));
    app.composer.cursor_pos = app.composer.input_buf.chars().count() - 1;
    app.delete_before();
    assert!(app
        .paste_chip_ranges(&app.composer.input_buf.chars().collect::<Vec<_>>())
        .is_empty());
}

#[test]
fn a_chip_recalled_from_history_still_names_its_text() {
    let mut app = test_app();
    app.paste_into_input(&trace(9));
    app.insert_str(" fix it");
    let sent = app.take_input();
    app.history_up();
    assert_eq!(app.composer.input_buf, sent);
    assert_eq!(
        app.expand_pastes(&app.composer.input_buf),
        format!("{} fix it", trace(9))
    );
}

#[test]
fn a_short_paste_leaves_the_held_attachments_alone() {
    let mut app = test_app();
    app.composer.attachments.push(img(1));
    app.composer.next_attachment_id = 2;
    app.paste_into_input("no image here, only a few words");
    assert_eq!(app.composer.input_buf, "no image here, only a few words");
    assert_eq!(app.composer.attachments.len(), 1);
}

#[test]
fn clearing_the_input_drops_the_chip_but_a_sent_one_keeps_its_text() {
    let mut app = test_app();
    app.paste_into_input(&trace(9));
    let sent = app.take_input();
    app.paste_into_input(&trace(7));
    app.clear_input();
    assert!(app.composer.input_buf.is_empty());
    app.history_up();
    assert_eq!(app.composer.input_buf, sent);
    assert_eq!(app.expand_pastes(&sent), trace(9));
}

/// `@` lists the files of every folder the session works in: one only in a
/// source folder is found, listed under the folder's name, and written by its
/// absolute path, which the mention loader reads from the primary's folder.
#[test]
fn the_at_picker_lists_the_files_of_the_projects_other_folders() {
    let parent = tempfile::tempdir().unwrap();
    let (primary, library) = (parent.path().join("app"), parent.path().join("lib"));
    std::fs::create_dir_all(&primary).unwrap();
    std::fs::write(primary.join("main.rs"), "fn main() {}").unwrap();
    std::fs::create_dir_all(library.join("src")).unwrap();
    std::fs::write(library.join("src/parser.rs"), "pub fn parse() {}").unwrap();
    let (primary, library) = (
        dunce::canonicalize(&primary).unwrap(),
        dunce::canonicalize(&library).unwrap(),
    );
    let mut app = App::new_with_workspace_dirs(
        Some(agent::ModelRef::new(ProviderName::openai(), "test-model")),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
        Arc::from(vec![primary.clone(), library.clone()]),
    );
    app.composer.input_buf = "@pars".to_string();
    app.composer.cursor_pos = 5;
    let started = std::time::Instant::now();
    while !app.composer.picker.has_index() {
        app.refresh_file_picker();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the scan finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.composer.cursor_pos = 5;
    app.composer.picker.follow("@pars", 5);
    let rows: Vec<&str> = app
        .composer
        .picker
        .rows()
        .iter()
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(rows, ["lib/src/parser.rs"]);
    let wanted = library.join("src").join("parser.rs");
    // A mention writes an absolute path with `/` on Windows too.
    let mentioned = if cfg!(windows) {
        wanted.display().to_string().replace('\\', "/")
    } else {
        wanted.display().to_string()
    };
    assert_eq!(app.composer.picker.focused(), Some(mentioned.as_str()));
    let done = app.composer.picker.choose("@pars", 5, true).unwrap();
    assert_eq!(done.text, format!("@{mentioned} "));
    let (expanded, _) = agent::at_expand::expand_at_refs(&done.text, &primary);
    assert!(expanded.contains("pub fn parse() {}"), "{expanded}");
}

mod composer_calls;
mod shell;
