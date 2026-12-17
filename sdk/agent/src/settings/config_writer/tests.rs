//! Tests of the config writer: coalesced saves, kept marks, and whose write the file holds.

use super::*;
use capability_permission::PermissionConfigExt;

fn unique_tmp_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since_epoch| since_epoch.as_nanos());
    std::env::temp_dir().join(format!("lulu-writer-{pid}-{nanos}-{n}.yaml"))
}

fn read_config(path: &Path) -> Config {
    serde_yaml::from_str(&std::fs::read_to_string(path).expect("read config"))
        .expect("parse config")
}

/// A save that chooses `env` tells the servers' key book, so no server key
/// is written to the keyring this run still has; a save that chooses the
/// keyring again lifts it.
#[test]
fn saving_key_store_env_stops_server_keys_being_written() {
    use capabilities_core::{SecretFromStore, ServerSecrets};

    let path = unique_tmp_path();
    let writer = ConfigWriter::new(path.clone());
    let servers = [ServerSecrets::of_plugin(
        "p",
        "p",
        [SecretFromStore {
            env: "P_KEY".to_string(),
            label: "P key".to_string(),
            url: None,
            optional: false,
        }],
    )
    .expect("a usable declaration")];
    let row = crate::bundle::server_keys::key_rows(
        &servers,
        writer.server_keys(),
        &capabilities_core::SecretEnv::default(),
    )
    .remove(0);
    let edit = |typed: &str| {
        let book = writer.server_keys().clone();
        let row = row.clone();
        let typed = typed.to_string();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(async move { book.edit(&row, &typed).await })
    };

    let mut cfg = Config::default();
    cfg.set_key_store(config::KeyStore::Env);
    writer.save(cfg.clone());
    let said = edit("sk-typed");
    assert!(
        said.failed && said.text.contains("key_store: env is chosen"),
        "{said:?}"
    );

    cfg.set_key_store(config::KeyStore::Keyring);
    writer.save(cfg);
    assert!(!edit("sk-typed").failed);

    writer.flush().expect("flush config writer");
    std::fs::remove_file(path).ok();
}

#[test]
fn rapid_sequential_changes_land_as_latest_cumulative_doc() {
    let path = unique_tmp_path();
    let writer = ConfigWriter::new(path.clone());

    let first = Config {
        model: Some("anthropic:first".parse().unwrap()),
        ..Config::default()
    };
    writer.save(first.clone());

    let mut second = first;
    second.set_permission_mode("bypass");
    writer.save(second);
    writer.flush().expect("flush config writer");

    let saved = read_config(&path);
    assert_eq!(saved.model, Some("anthropic:first".parse().unwrap()));
    assert_eq!(saved.permission_mode().as_deref(), Some("bypass"));

    std::fs::remove_file(path).ok();
}

/// A removal's leave survives a plain save coalesced behind it: the user
/// deleted the last provider, and the next change must not lose that.
#[test]
fn a_removals_leave_survives_the_saves_coalesced_behind_it() {
    let path = unique_tmp_path();
    let mut with_provider = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    with_provider.providers.insert(
        crate::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    let writer = ConfigWriter::new(path.clone());
    writer.save(with_provider.clone());
    writer.flush().expect("the first write lands");

    let mut gone = with_provider;
    gone.remove_provider(&crate::ProviderName::new("Groq").unwrap());
    gone.model = None;
    writer.save_removing(
        gone.clone(),
        Removal {
            every_provider: true,
            model: true,
        },
    );
    let mut later = gone;
    later.set_permission_mode("bypass");
    writer.save(later);
    writer
        .flush()
        .expect("an empty document passes after a removal");
    let saved = read_config(&path);
    assert!(saved.providers.is_empty() && saved.model.is_none());
    assert_eq!(saved.permission_mode().as_deref(), Some("bypass"));

    // A plain save on its own is still refused.
    let mut again = Config::default();
    again.providers.insert(
        crate::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    writer.save(again);
    writer.flush().unwrap();
    writer.save(Config::default());
    assert!(
        writer.flush().is_err(),
        "a lost-state write is still refused"
    );
    std::fs::remove_file(path).ok();
}

/// The documented fate of an ignored `api_key:` line in the global file: the
/// next save the user asks for (a model pick through the writer) writes the
/// file from lulu's settings, and the line is gone.
#[test]
fn a_save_through_the_writer_drops_an_api_key_line_from_the_file() {
    let path = unique_tmp_path();
    let text = "providers:\n  Groq:\n    protocol: openai-compatible\n    api_key: sk-line\n\
                    model:\n  provider: Groq\n  id: first\n";
    std::fs::write(&path, text).unwrap();
    let writer = ConfigWriter::new(path.clone());
    let mut cfg = config::read_config_file(&path).unwrap();
    cfg.model = Some("Groq:second".parse().unwrap());
    writer.save(cfg);
    writer.flush().expect("the save lands");

    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        !saved.contains("sk-line") && !saved.contains("api_key"),
        "{saved}"
    );
    assert!(
        saved.contains("second") && saved.contains("Groq"),
        "{saved}"
    );
    std::fs::remove_file(path).ok();
}

/// Two processes, each with its own writer on the one file: the second
/// saves an unrelated setting from a document loaded before the first
/// saved a key, and the key's mark (and the provider the first added)
/// survives it.
#[test]
fn a_stale_process_does_not_drop_the_mark_or_provider_another_saved() {
    let path = unique_tmp_path();
    let groq = crate::ProviderName::new("Groq").unwrap();
    let section = || config::schema::ProviderConfig {
        protocol: Some(crate::BackendProtocol::OpenAi),
        ..Default::default()
    };
    let mut seed = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    seed.providers.insert(groq.clone(), section());
    let first = ConfigWriter::new(path.clone());
    first.save(seed);
    first.flush().unwrap();

    let mut first_config = config::read_config_file(&path).unwrap();
    let mut second_config = config::read_config_file(&path).unwrap();
    first_config
        .providers
        .insert(crate::ProviderName::new("Fast").unwrap(), section());
    first_config.apply_key_change(&groq, Some(crate::credentials::SecretString::from("k")));
    first.save(first_config);
    first.flush().unwrap();

    let second = ConfigWriter::new(path.clone());
    second_config.set_permission_mode("bypass");
    second.save(second_config);
    second.flush().unwrap();

    let saved = read_config(&path);
    assert!(saved.providers[&groq].has_keyring_secret, "the mark");
    assert!(saved.providers.len() == 2, "the provider the other added");
    assert_eq!(saved.permission_mode().as_deref(), Some("bypass"));
    std::fs::remove_file(path).ok();
}

/// What a write settled is used once: the documents take it, a later flush
/// that wrote nothing settles nothing, and a discarded settlement (a reload
/// replaced the documents) is never applied.
#[test]
fn a_settlement_is_single_use_and_can_be_discarded() {
    let path = unique_tmp_path();
    let y = crate::ProviderName::new("Y").unwrap();
    let mut doc = Config::default();
    doc.providers.insert(
        y.clone(),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    doc.claim_key_mark(&y);
    let writer = ConfigWriter::new(path.clone());
    // The file has Y unmarked: the write drops the mark the document holds.
    let mut seed = doc.clone();
    seed.providers.get_mut(&y).unwrap().has_keyring_secret = false;
    config::save_config_to_path(&path, &seed).unwrap();
    writer.save(doc.clone());
    writer.flush().unwrap();

    let (mut global, mut runtime) = (Arc::new(doc.clone()), Arc::new(doc.clone()));
    writer.settle_documents(&mut global, &mut runtime);
    for document in [&global, &runtime] {
        assert!(!document.providers[&y].has_keyring_secret, "as written");
        assert_eq!(
            document.save_base.changed_this_session,
            SessionChanges::default()
        );
    }
    // Used: a second settle (a flush that wrote nothing) leaves a document
    // read from the file since alone.
    let mut reloaded = Arc::new(doc.clone());
    let mut runtime = Arc::clone(&reloaded);
    writer.settle_documents(&mut reloaded, &mut runtime);
    assert!(reloaded.providers[&y].has_keyring_secret);

    // Discarded: a write's settlement the documents must not take.
    writer.save(doc.clone());
    writer.flush().unwrap();
    writer.discard_settlement();
    let mut again = Arc::new(doc.clone());
    let mut runtime = Arc::clone(&again);
    writer.settle_documents(&mut again, &mut runtime);
    assert!(again.providers[&y].has_keyring_secret);
    drop(writer);
    std::fs::remove_file(path).ok();
}

/// Sets the modification time of `path` to `secs` after the epoch, and
/// gives the stamp the file has then.
fn stamp(path: &Path, secs: u64) -> FileStamp {
    let time = std::time::UNIX_EPOCH + Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    stamp_of(path).unwrap()
}

fn stamp_of(path: &Path) -> Option<FileStamp> {
    FileStamp::of_path(path)
}

/// The saves since the baseline was taken follow it only while the file was
/// theirs: two saves in a row do, and another process's write between two
/// of them (or before the first) does not, so the watcher still reloads.
#[test]
fn writes_follow_the_baseline_only_while_the_file_was_ours() {
    let path = unique_tmp_path();
    let writer = ConfigWriter::new(path.clone());
    let mut cfg = Config::default();
    cfg.set_permission_mode("manual");
    writer.save(cfg.clone());
    writer.flush().unwrap();
    let seen = stamp(&path, 500);
    let _ = writer.take_writes();

    // Two saves of ours, nothing between them.
    cfg.set_permission_mode("bypass");
    writer.save(cfg.clone());
    writer.flush().unwrap();
    cfg.set_permission_mode("manual");
    writer.save(cfg.clone());
    writer.flush().unwrap();
    let ours = writer.take_writes().expect("two writes");
    assert!(ours.follow(Some(seen)));
    assert_eq!(ours.last_written, stamp_of(&path));
    assert!(writer.take_writes().is_none(), "taken once");

    // Another process writes between two of ours.
    stamp(&path, 500);
    cfg.set_permission_mode("bypass");
    writer.save(cfg.clone());
    writer.flush().unwrap();
    stamp(&path, 900);
    cfg.set_permission_mode("manual");
    writer.save(cfg.clone());
    writer.flush().unwrap();
    let between = writer.take_writes().expect("two writes");
    assert!(!between.follow(Some(seen)), "an edit went by between them");

    // Or before the first: the file is not as the baseline saw it.
    stamp(&path, 700);
    writer.save(cfg);
    writer.flush().unwrap();
    let before = writer.take_writes().expect("one write");
    assert!(!before.follow(Some(seen)));
    assert!(
        before.follow(None),
        "a baseline not taken has nothing to guard"
    );

    // A reload discards what it covers.
    writer.save(Config::default());
    writer.flush().ok();
    writer.discard_settlement();
    assert!(writer.take_writes().is_none());
    drop(writer);
    std::fs::remove_file(path).ok();
}

/// A flush that failed ends the claims of the documents swapped in before
/// it, and what the last write said.
#[test]
fn abandoning_claims_ends_them_in_both_documents() {
    let path = unique_tmp_path();
    let y = crate::ProviderName::new("Y").unwrap();
    let mut doc = Config::default();
    doc.claim_key_mark(&y);
    let writer = ConfigWriter::new(path.clone());
    let (mut global, mut runtime) = (Arc::new(doc.clone()), Arc::new(doc));
    writer.abandon_claims(&mut global, &mut runtime);
    for document in [&global, &runtime] {
        assert_eq!(
            document.save_base.changed_this_session,
            SessionChanges::default()
        );
    }
    drop(writer);
    std::fs::remove_file(path).ok();
}

/// A stamp with a fixed time (`secs` after the epoch) and inode.
fn at(secs: u64, inode: u64) -> FileStamp {
    FileStamp::new(
        Some(std::time::UNIX_EPOCH + Duration::from_secs(secs)),
        Some(inode),
    )
}

fn writes(first_read: FileStamp, last_written: FileStamp) -> Writes {
    Writes {
        first_read: Some(first_read),
        last_written: Some(last_written),
        interleaved: false,
    }
}

/// A write by another process in the clock tick of ours has our time and
/// another inode: the stamps tell it from ours where the times alone could
/// not, between two of our saves and between the baseline and the first.
#[test]
fn a_write_in_the_same_tick_by_another_file_is_not_ours() {
    let first = writes(at(500, 1), at(600, 2));
    // The next save found the file we left (time and inode): ours.
    assert!(!writes(at(600, 2), at(700, 3)).after(first).interleaved);
    // It found the time we left, on another file: another writer's.
    assert!(writes(at(600, 9), at(700, 3)).after(first).interleaved);
    assert!(first.follow(Some(at(500, 1))));
    assert!(
        !first.follow(Some(at(500, 9))),
        "the baseline saw another file of that time"
    );
}

/// A save whose stamp could not be read leaves the baseline as it was: it
/// never becomes `None`, which the watcher seeds from the file as it is.
#[test]
fn a_save_whose_stamp_cannot_be_read_keeps_the_baseline() {
    let seen = at(500, 1);
    let unreadable = Writes {
        last_written: None,
        ..writes(seen, seen)
    };
    assert_eq!(unreadable.baseline_after(Some(seen)), Some(seen));
    // One that was read moves it; one that found another file does not.
    assert_eq!(
        writes(seen, at(600, 2)).baseline_after(Some(seen)),
        Some(at(600, 2))
    );
    assert_eq!(
        writes(at(500, 9), at(600, 2)).baseline_after(Some(seen)),
        Some(seen)
    );
    // No baseline yet: nothing to guard, the save's stamp is the first.
    assert_eq!(
        writes(seen, at(600, 2)).baseline_after(None),
        Some(at(600, 2))
    );
    assert_eq!(unreadable.baseline_after(None), None);
}

/// A flush that gave up (its write held up by another process's save) does
/// not leave its write's outcome for a later flush to report: the write
/// lands after the documents were told to forget its claims, and what it
/// settled must not go over a document read from the file since.
#[test]
fn a_write_that_lands_after_its_flush_gave_up_settles_nothing() {
    let path = unique_tmp_path();
    let y = crate::ProviderName::new("Y").unwrap();
    let mut seed = Config::default();
    seed.providers.insert(
        y.clone(),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    config::save_config_to_path(&path, &seed).unwrap();
    // The document believes in a mark the file does not confirm: its write
    // drops it, and settles that.
    let mut doc = seed.clone();
    doc.providers.get_mut(&y).unwrap().has_keyring_secret = true;
    doc.claim_key_mark(&y);

    let writer = ConfigWriter::new(path.clone()).with_response_timeout(Duration::from_millis(50));
    // Another process is saving: the write waits for its lock.
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(config::lock_path(&path))
        .unwrap();
    lock.lock().unwrap();
    writer.save(doc.clone());
    assert!(matches!(writer.flush(), Err(FlushError::TimedOut { .. })));
    let (mut stale_global, mut stale_runtime) = (Arc::new(doc.clone()), Arc::new(doc.clone()));
    writer.abandon_claims(&mut stale_global, &mut stale_runtime);

    // The write lands now; a flush after it is answered once it has.
    drop(lock);
    writer.flush_within(Duration::from_secs(30)).unwrap();
    assert!(
        !read_config(&path).providers[&y].has_keyring_secret,
        "the late write landed"
    );

    // A document read from the file since is not settled by it, and the
    // baseline is not told of it either.
    let (mut global, mut runtime) = (Arc::new(doc.clone()), Arc::new(doc));
    writer.settle_documents(&mut global, &mut runtime);
    for document in [&global, &runtime] {
        assert!(document.providers[&y].has_keyring_secret);
    }
    assert!(writer.take_writes().is_none());
    drop(writer);
    std::fs::remove_file(path).ok();
}

/// The control: a flush that is answered reports its write.
#[test]
fn a_flush_that_is_answered_reports_its_write() {
    let path = unique_tmp_path();
    let writer = ConfigWriter::new(path.clone());
    let mut cfg = Config::default();
    cfg.set_permission_mode("bypass");
    writer.save(cfg);
    writer.flush().unwrap();
    assert!(writer.take_writes().is_some());
    assert_eq!(writer.saves(), 1);
    drop(writer);
    std::fs::remove_file(path).ok();
}

#[test]
fn pending_write_flushes_on_drop() {
    let path = unique_tmp_path();
    {
        let writer = ConfigWriter::new(path.clone());
        let cfg = Config {
            model: Some("openai:pending".parse().unwrap()),
            ..Config::default()
        };
        writer.save(cfg);
    }

    let saved = read_config(&path);
    assert_eq!(saved.model, Some("openai:pending".parse().unwrap()));

    std::fs::remove_file(path).ok();
}
