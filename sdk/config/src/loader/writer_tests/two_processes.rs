//! Two processes deleting, renaming and selecting providers in one file.

use super::*;

/// A file with `Groq`, `Slow` and `Fast`, each in a section of its own.
fn seeded_with_three() -> Home {
    let home = seeded();
    let mut cfg = home.load();
    cfg.add_provider(named("Slow"), section_at(2));
    cfg.add_provider(named("Fast"), section_at(3));
    persist(&home, &mut cfg);
    home
}

fn provider_names(home: &Home) -> Vec<String> {
    home.load()
        .providers
        .keys()
        .map(|name| name.as_str().to_string())
        .collect()
}

/// Two processes load the file; one deletes `Slow` and saves; the other, whose
/// document still holds it, saves an unrelated setting, and then again: the
/// deletion stands, and the other's own change (and its own new provider) land.
#[test]
fn a_stale_writer_does_not_put_back_a_provider_another_process_deleted() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    let mut stale = home.load();

    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);
    assert_eq!(provider_names(&home), ["Fast", "Groq"]);

    stale.profile = Some("claude".to_string());
    stale.providers.insert(named("Mine"), section_at(4));
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine"]);
    assert_eq!(home.load().profile.as_deref(), Some("claude"));

    // The document still holds `Slow` (until it is reloaded), and every later
    // save keeps it out of the file.
    assert!(stale.providers.contains_key(&named("Slow")));
    stale.profile = Some("other".to_string());
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine"]);
}

/// A rename elsewhere is a deletion and an addition: the old name stays gone
/// from a stale writer's save, the new one is kept.
#[test]
fn a_stale_writer_does_not_put_back_a_name_another_process_renamed_away() {
    let home = seeded_with_three();
    let mut renamer = home.load();
    let mut stale = home.load();

    assert!(renamer.rename_provider(&named("Slow"), &named("Steady")));
    persist(&home, &mut renamer);
    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Steady"]);
}

/// What the process did itself since it last read or saved wins over a deletion
/// elsewhere: a provider it created, re-pointed, keyed, or deleted and made
/// again is its own change, and stays in the file. No mark comes with it unless
/// this process entered the key.
#[test]
fn a_provider_this_process_changed_stays_though_another_deleted_it() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    deleter.remove_provider(&named("Slow"));
    deleter.remove_provider(&named("Fast"));
    deleter.remove_provider(&named("Groq"));
    deleter.add_provider(named("Other"), section_at(9));
    deleter.model = Some("Other:m".parse().unwrap());
    persist(&home, &mut deleter);

    let mut mine = {
        // The document of a process that read the file before the deletion.
        let mut cfg = Config {
            model: Some("Groq:m".parse().unwrap()),
            ..Config::default()
        };
        cfg.providers.insert(named("Groq"), section());
        cfg.providers.insert(named("Slow"), section_at(2));
        cfg.providers.insert(named("Fast"), section_at(3));
        cfg.providers_in_file = Some(cfg.providers.keys().cloned().collect());
        cfg
    };
    mine.claim_key_mark(&named("Slow"));
    mine.provider_mut(&named("Slow")).base_url = Some("http://localhost:7/v1".to_string());
    mine.apply_key_change(&named("Fast"), Some(key()));
    persist(&home, &mut mine);

    let saved = home.load();
    assert_eq!(provider_names(&home), ["Fast", "Other", "Slow"]);
    assert!(
        saved.providers[&named("Fast")].has_keyring_secret,
        "entered"
    );
    assert!(!saved.providers[&named("Slow")].has_keyring_secret);
    assert_eq!(
        saved.provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:7/v1")
    );
}

/// The selection in a provider that another process deleted is not written
/// back: the file's stands.
#[test]
fn a_selection_in_a_provider_deleted_elsewhere_gives_way_to_the_files() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    let mut stale = home.load();
    stale.model = Some("Slow:m".parse().unwrap());
    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    let saved = home.load();
    assert_eq!(saved.model, Some("Groq:m".parse().unwrap()));
    assert!(!saved.providers.contains_key(&named("Slow")));
}

/// Where the merge cannot tell a deletion from lost state it deletes nothing: a
/// document built in code (no record of the file), a file that is gone, and a
/// file with no provider at all (emptied, or torn) leave the document's
/// providers as they always were.
#[test]
fn nothing_is_deleted_without_a_record_of_the_file_or_a_provider_in_it() {
    let home = seeded_with_three();
    // No record: the providers are all this process's own.
    let mut built = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    built.providers.insert(named("Groq"), section());
    built.providers.insert(named("Mine"), section_at(4));
    assert!(built.providers_in_file.is_none());
    persist(&home, &mut built);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine", "Slow"]);

    // A file with no provider: the document restores its own.
    let mut stale = home.load();
    std::fs::write(home.file(), "profile: claude\n").unwrap();
    stale.model = Some("Groq:m".parse().unwrap());
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine", "Slow"]);

    // No file: the document is written whole.
    let mut again = home.load();
    std::fs::remove_file(home.file()).unwrap();
    persist(&home, &mut again);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine", "Slow"]);
}

/// A document remembers what the file had when it was read, and after each
/// save: the providers another process added in between are in the base too, so
/// their later deletion elsewhere counts as one.
#[test]
fn a_document_remembers_the_providers_the_file_had() {
    let home = seeded_with_three();
    let doc = home.load();
    let names = |doc: &Config| -> Vec<String> {
        doc.providers_in_file
            .iter()
            .flatten()
            .map(|name| name.as_str().to_string())
            .collect()
    };
    assert_eq!(names(&doc), ["Fast", "Groq", "Slow"]);

    // After a save: what the file has now, other processes' additions too.
    let mut adder = home.load();
    adder.add_provider(named("Added"), section_at(5));
    persist(&home, &mut adder);
    let mut mine = doc;
    persist(&home, &mut mine);
    assert_eq!(names(&mine), ["Added", "Fast", "Groq", "Slow"]);
}

/// The stamp tells two writes of one clock tick apart: the next save's
/// `merged_over` is the stamp the last one left only while nobody wrote in
/// between, though the time is the same.
#[cfg(unix)]
#[test]
fn a_save_tells_another_write_in_the_same_tick_from_the_one_it_left() {
    let home = seeded();
    let mut doc = home.load();
    doc.profile = Some("a".to_string());
    let first = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    let tick = std::time::UNIX_EPOCH + Duration::from_secs(1000);
    let set_tick = |path: &PathBuf| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(tick)
            .unwrap();
    };
    set_tick(&home.file());
    let left = stamp_of(&home.file());
    assert_ne!(left, first.written(), "the time was set");

    // Nobody wrote since: the next save found what the last one left.
    doc.profile = Some("b".to_string());
    let second = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(second.merged_over(), left);

    // Another writer replaced the file within the same tick.
    set_tick(&home.file());
    let ours = stamp_of(&home.file());
    let mut other = home.load();
    other.profile = Some("theirs".to_string());
    save_config_to_path(&home.file(), &other).unwrap();
    set_tick(&home.file());
    doc.profile = Some("c".to_string());
    let third = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(
        third.merged_over().and_then(|stamp| stamp.modified()),
        ours.and_then(|stamp| stamp.modified()),
        "the same time"
    );
    assert_ne!(third.merged_over(), ours, "another file");
}

/// A provider this process deleted and made again, by whatever path (even one
/// that claims nothing), is its own change: another process's deletion does not
/// take it out.
#[test]
fn a_provider_deleted_and_made_again_here_is_kept_though_another_deleted_it() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    let mut mine = home.load();
    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);

    mine.remove_provider(&named("Slow"));
    mine.providers.insert(named("Slow"), section_at(8));
    persist(&home, &mut mine);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Slow"]);
    assert_eq!(
        home.load().provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:8/v1")
    );
}

/// A file with `providers` (each in a section of its own) and `model`.
fn seeded_with(providers: &[&str], model: &str) -> Home {
    let home = Home::new();
    let mut cfg = Config {
        model: Some(model.parse().unwrap()),
        ..Config::default()
    };
    for (i, name) in providers.iter().enumerate() {
        cfg.providers
            .insert(named(name), section_at(2 + u16::try_from(i).unwrap()));
    }
    persist(&home, &mut cfg);
    home
}

/// What every saved file has: a provider for its model (one that resolves by
/// its legacy name needs no section), and a provider at all.
fn assert_loads_back(home: &Home) {
    let saved = home.load();
    assert!(!saved.providers.is_empty(), "no provider is left");
    if let Some(model) = saved.model {
        assert!(
            saved.providers.contains_key(&model.provider)
                || model.provider.legacy_protocol().is_some(),
            "the model {model} has no provider"
        );
    }
}

/// The fail-safes look at the document before the merge: two processes deleting
/// one provider each, from their own views, must not empty the file between
/// them. The deletion by the other is not applied then, and the provider the
/// model names stays (this is what a save did before deletions were merged).
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn deletions_by_two_processes_never_empty_the_file() {
    let home = seeded_with(&["P", "Q"], "P:m");
    let mut a = home.load();
    let mut b = home.load();

    b.remove_provider(&named("P"));
    b.model = Some("Q:m".parse().unwrap());
    persist(&home, &mut b);
    assert_eq!(provider_names(&home), ["Q"]);

    // From A's view this is an ordinary deletion of a provider that is not the
    // model's.
    a.remove_provider(&named("Q"));
    persist(&home, &mut a);
    assert_loads_back(&home);
    assert_eq!(provider_names(&home), ["P"]);
    assert_eq!(home.load().model, Some("P:m".parse().unwrap()));
}

/// The file's model gives way only to a provider that will exist: A picks `P`,
/// B deletes `P` and picks `Q`, A deletes `Q`. `P` stays with A's pick.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn a_selection_is_not_replaced_by_a_model_whose_provider_this_save_deletes() {
    let home = seeded_with(&["Groq", "P", "Q"], "Groq:m");
    let mut a = home.load();
    let mut b = home.load();

    a.model = Some("P:m".parse().unwrap());
    persist(&home, &mut a);
    b.remove_provider(&named("P"));
    b.model = Some("Q:m".parse().unwrap());
    persist(&home, &mut b);
    a.remove_provider(&named("Q"));
    persist(&home, &mut a);

    assert_loads_back(&home);
    assert_eq!(provider_names(&home), ["Groq", "P"]);
    assert_eq!(home.load().model, Some("P:m".parse().unwrap()));
}

/// A provider that resolves without a section (`anthropic`) is still there
/// when another process deletes its section: this process's pick of it is kept.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn a_selection_of_a_provider_that_needs_no_section_is_kept() {
    let home = Home::new();
    let mut cfg = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers.insert(named("Groq"), section());
    cfg.providers.insert(
        named("anthropic"),
        ProviderConfig {
            protocol: Some(model::BackendProtocol::Anthropic),
            ..ProviderConfig::default()
        },
    );
    persist(&home, &mut cfg);
    let mut a = home.load();
    let mut b = home.load();

    a.model = Some("anthropic:x".parse().unwrap());
    b.remove_provider(&named("anthropic"));
    persist(&home, &mut b);
    persist(&home, &mut a);

    assert_loads_back(&home);
    assert_eq!(home.load().model, Some("anthropic:x".parse().unwrap()));
}

/// A file that kept changing in place while it was read (an editor saving) may
/// be torn: the save is refused, and the file is left as it is. A later save,
/// of a file that reads whole, works.
#[test]
fn a_file_that_kept_changing_while_it_was_read_is_not_written_over() {
    let home = seeded_with_three();
    let mut stale = home.load();
    let mut deleter = home.load();
    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);
    let before = std::fs::read_to_string(home.file()).unwrap();

    stale.profile = Some("claude".to_string());
    let refused = save_reading(
        &home.file(),
        &stale,
        Removal::NONE,
        Duration::from_secs(1),
        |path| Ok((std::fs::read_to_string(path)?, None)),
    );
    assert!(
        matches!(refused, Err(ConfigError::Io { .. })),
        "{refused:?}"
    );
    assert_eq!(std::fs::read_to_string(home.file()).unwrap(), before);

    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq"]);
    assert_eq!(home.load().profile.as_deref(), Some("claude"));
}

/// A document that never reloads (a long-running `lulu acp`) holds a provider
/// another process deleted; when that process makes the name anew, at another
/// address and with a key, every later save keeps the file's provider whole,
/// however many there are: the document's old section does not replace it, and
/// its mark is not paired with it. A claim of the document's own ends this.
#[test]
fn a_provider_made_anew_elsewhere_is_the_files_not_the_old_section() {
    let home = seeded_with_three();
    let mut long_running = home.load();
    let mut other = home.load();

    other.remove_provider(&named("Slow"));
    persist(&home, &mut other);
    long_running.profile = Some("a".to_string());
    persist(&home, &mut long_running);
    assert_eq!(provider_names(&home), ["Fast", "Groq"]);

    other.add_provider(named("Slow"), section_at(5));
    other.apply_key_change(&named("Slow"), Some(key()));
    persist(&home, &mut other);

    for round in 0..4 {
        long_running.profile = Some(format!("round {round}"));
        persist(&home, &mut long_running);
        let saved = home.load();
        assert_eq!(
            saved.provider_base_url(&named("Slow")).as_deref(),
            Some("http://localhost:5/v1"),
            "round {round}"
        );
        assert!(saved.providers[&named("Slow")].has_keyring_secret);
        assert_eq!(saved.profile, Some(format!("round {round}")));
    }
    // The document's own section is as it was, unmarked.
    assert_eq!(
        long_running.provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:2/v1")
    );
    assert!(!long_running.providers[&named("Slow")].has_keyring_secret);

    // The process re-points it itself: that is its own change, and written.
    long_running.claim_key_mark(&named("Slow"));
    long_running.provider_mut(&named("Slow")).base_url = Some("http://localhost:6/v1".to_string());
    persist(&home, &mut long_running);
    assert_eq!(
        home.load().provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:6/v1")
    );
}

/// The same with a model that needs no provider section: nothing but the
/// fail-safe keeps the two deletions from emptying the file.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn deletions_by_two_processes_never_empty_the_file_whatever_the_model() {
    let home = seeded_with(&["P", "Q"], "anthropic:x");
    let mut a = home.load();
    let mut b = home.load();

    b.remove_provider(&named("P"));
    persist(&home, &mut b);
    a.remove_provider(&named("Q"));
    persist(&home, &mut a);

    assert_loads_back(&home);
    assert_eq!(provider_names(&home), ["P"]);
}
