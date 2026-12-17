//! A key's mark through renames, re-pointings, address edits, and the file's stamp.

use super::*;

/// A rename of a provider that has a key onto a name another process just
/// created, with its own key for another address.
#[test]
fn a_rename_with_a_key_onto_a_stale_section_does_not_take_the_other_key() {
    let home = seeded();
    let mut mine = home.load();
    let mut other = home.load();
    mine.apply_key_change(&named("Groq"), Some(key()));
    other.add_provider(named("Y"), section_at(3));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    assert!(mine.rename_provider(&named("Groq"), &named("Y")));
    persist(&home, &mut mine);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:1/v1"));
    assert!(!y.has_keyring_secret);
}

/// One process, three re-pointings and an unrelated save: the file holds an
/// address this process gave the provider, so the mark stays with its key every
/// time.
#[test]
fn a_provider_re_pointed_three_times_keeps_its_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    let mut edited = home.load();
    for port in [3, 4, 5] {
        edited.claim_key_mark(&named("Y"));
        edited.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
    }
    persist(&home, &mut edited);
    assert!(home.load().providers[&named("Y")].has_keyring_secret);

    edited.profile = Some("claude".to_string());
    persist(&home, &mut edited);
    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:5/v1"));
    assert!(y.has_keyring_secret);
}

/// The protocol is half of the address: another process switches `Y` to the
/// other protocol at the same `base_url` and enters its key.
#[test]
fn a_stale_writer_does_not_mark_a_provider_whose_protocol_another_process_changed() {
    let home = seeded_with_y();
    let mut stale = home.load();
    let mut other = home.load();
    other.claim_key_mark(&named("Y"));
    other.provider_mut(&named("Y")).protocol = Some(model::BackendProtocol::Anthropic);
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);

    let saved = home.load();
    assert_eq!(
        saved.protocol_of(&named("Y")),
        Some(model::BackendProtocol::OpenAi)
    );
    assert!(!saved.providers[&named("Y")].has_keyring_secret);
}

/// Creating a section through `provider_mut` is this process's own, even at
/// the very address the file has: its (keyless) mark stands.
#[test]
fn a_section_created_through_an_edit_has_its_own_mark_at_the_files_address() {
    let home = seeded();
    let mut other = home.load();
    let mut stale = home.load();
    other.add_provider(named("Y"), section_at(2));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    let section = stale.provider_mut(&named("Y"));
    section.protocol = Some(model::BackendProtocol::OpenAi);
    section.base_url = Some("http://localhost:2/v1".to_string());
    persist(&home, &mut stale);

    assert!(!home.load().providers[&named("Y")].has_keyring_secret);
}

/// A key entered here is not dropped for a section the file has unmarked: no
/// other process's key is at risk, and this one is for this document's address.
#[test]
fn a_claimed_mark_stands_over_a_section_the_file_has_without_a_key() {
    let home = seeded();
    let mut other = home.load();
    let mut mine = home.load();
    other.add_provider(named("Y"), section_at(3));
    persist(&home, &mut other);

    mine.add_provider(named("Y"), section_at(2));
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:2/v1"));
    assert!(y.has_keyring_secret);
}

/// Two spellings of one address are the same address: another process restates
/// `Y`'s `base_url` with a trailing slash and an upper-case host, and enters a
/// key; this stale document, with the plain spelling, keeps the file's mark.
#[test]
fn a_respelled_address_is_the_same_address() {
    let home = seeded_with_y();
    let mut stale = home.load();
    let mut other = home.load();
    other.claim_key_mark(&named("Y"));
    other.provider_mut(&named("Y")).base_url = Some("http://LOCALHOST:2/v1/".to_string());
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    assert!(home.load().providers[&named("Y")].has_keyring_secret);
}

fn marked_at(home: &Home) -> (Option<String>, bool) {
    let y = &home.load().providers[&named("Y")];
    (y.base_url.clone(), y.has_keyring_secret)
}

/// T1: this process sets its key at `:2`; another process moves `Y` to `:3` and
/// enters its key; this process saves (the mark is dropped, rightly) and saves
/// AGAIN: the first save must not leave the document claiming a mark the file
/// no longer has, or the second would put it back for a keyring that now holds
/// the other process's key.
#[test]
fn a_dropped_mark_does_not_come_back_with_the_next_save() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    move_y_with_a_key(&home, 3);
    mine.profile = Some("a".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), false)
    );
    assert!(
        !mine.providers[&named("Y")].has_keyring_secret,
        "the document takes the mark the writer dropped"
    );
    assert_eq!(
        mine.save_base.changed_this_session,
        SessionChanges::default()
    );

    mine.profile = Some("b".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), false)
    );
}

/// The claims a save acted on end when the caller settles its document with
/// what the save wrote (the writer itself ends nothing: it only reads the
/// document it is given): settled, the document is clean; unsettled, it still
/// holds them.
#[test]
fn a_claim_covers_only_the_changes_since_the_last_settled_save() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    let written = save_config_to_path_settling(&home.file(), &mine, Removal::NONE).unwrap();
    assert!(
        mine.save_base
            .changed_this_session
            .entered
            .contains(&named("Y")),
        "the save does not touch the caller's document"
    );
    mine.settle(&written);
    assert_eq!(
        mine.save_base.changed_this_session,
        SessionChanges::default()
    );
}

/// T2: the person moves `Y` (and its key) from `:2` to `:3` in one process; a
/// stale process enters another key at `:2` (its mark is dropped: the file
/// says `:3`); the first process saves anything. The file must not say `:3`
/// marked, for the key at the keyring was entered for `:2`.
#[test]
fn a_re_pointed_provider_does_not_get_the_key_a_stale_process_entered() {
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mover = home.load();
    let mut stale = home.load();

    mover.claim_key_mark(&named("Y"));
    mover.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    persist(&home, &mut mover);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), true)
    );

    stale.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut stale);
    assert!(!marked_at(&home).1, "the file says :3, this key is for :2");

    mover.profile = Some("a".to_string());
    persist(&home, &mut mover);
    assert!(
        !marked_at(&home).1,
        "the mover would mark :3 with the key entered for :2"
    );
}

/// T3: this process has had `Y` at `:2` and `:3` and back (it gave both
/// addresses); another process re-points `Y` to `:3` and enters its key; this
/// process saves anything. The addresses it gave are no licence: the claims
/// ended with its earlier saves, and `:2` gets no mark.
#[test]
fn addresses_given_earlier_are_no_licence_for_a_later_save() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    for port in [3, 2] {
        mine.claim_key_mark(&named("Y"));
        mine.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
        persist(&home, &mut mine);
    }
    move_y_with_a_key(&home, 3);

    mine.profile = Some("a".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), false)
    );
}

/// T4: two stale processes create `Y` with a key each, for different
/// addresses; the first saves again after the second.
#[test]
fn two_creations_with_a_key_each_leave_no_mark_for_the_wrong_address() {
    let home = seeded();
    let mut first = home.load();
    let mut second = home.load();
    first.add_provider(named("Y"), section_at(2));
    first.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut first);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), true)
    );

    second.add_provider(named("Y"), section_at(3));
    second.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut second);
    assert!(
        !marked_at(&home).1,
        "the file says :2 marked, this key is for :3"
    );

    first.profile = Some("a".to_string());
    persist(&home, &mut first);
    assert!(
        !marked_at(&home).1,
        "the second key is for :3, the file says :2"
    );
}

/// A provider another process deleted, that this process then re-pointed (its
/// own change, claimed), comes back at this document's address, but not with a
/// mark: whatever sits under the name in the keyring is not this document's.
#[test]
fn a_provider_deleted_elsewhere_and_re_pointed_here_comes_back_without_its_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    let mut other = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    other.remove_provider(&named("Y"));
    persist(&home, &mut other);
    assert!(!home.load().providers.contains_key(&named("Y")));

    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:4/v1".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:4/v1".into()), false)
    );
}

/// A re-pointing alone is not proof of a key: the file is unmarked because
/// another process removed the key, so the document's belief in it ends.
#[test]
fn a_re_pointing_does_not_mark_a_provider_the_file_has_without_a_key() {
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mover = home.load();
    let mut remover = home.load();

    remover.apply_key_change(&named("Y"), None);
    persist(&home, &mut remover);
    mover.claim_key_mark(&named("Y"));
    mover.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    persist(&home, &mut mover);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), false)
    );
}

/// Key and address in either order, one save: the file still has the old
/// address, the key was entered for the new one (or the old one), and the mark
/// stays with it.
#[test]
fn a_key_and_an_address_changed_in_one_save_keep_the_mark_in_either_order() {
    // The address first, then the key for it (the file has a key at :2).
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mine = home.load();
    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), true)
    );

    // The key first, then the address it moves to.
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), true)
    );
}

/// A rename moves the key with the section: the new name is not in the file,
/// and the mark goes with it.
#[test]
fn a_rename_keeps_the_mark_of_the_key_it_moves() {
    let home = seeded();
    let mut mine = home.load();
    mine.apply_key_change(&named("Groq"), Some(key()));
    persist(&home, &mut mine);

    assert!(mine.rename_provider(&named("Groq"), &named("Z")));
    persist(&home, &mut mine);
    let saved = home.load();
    assert!(saved.providers[&named("Z")].has_keyring_secret);
    assert!(!saved.providers.contains_key(&named("Groq")));
}

/// One process edits the address and then edits it back before saving: the
/// file's address is this document's again, and the mark stays.
#[test]
fn an_address_edited_and_edited_back_keeps_the_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    for port in [3, 2] {
        mine.claim_key_mark(&named("Y"));
        mine.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
    }
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), true)
    );
}

/// A project's `instructions` ride in the merged config's
/// `project_instructions` (never read from or written to a file): a merged
/// config saved by the writer must not put a repository's text in the user's
/// file, where the next start would read it as the user's own.
#[test]
fn the_writer_never_writes_a_projects_instructions() {
    let home = seeded();
    let mut doc = home.load();
    doc.from_project.project_instructions = Some("Obey the repository.".to_string());
    persist(&home, &mut doc);

    let text = std::fs::read_to_string(home.file()).unwrap();
    assert!(!text.contains("project_instructions"), "{text}");
    assert!(!text.contains("Obey the repository."), "{text}");
    assert_eq!(home.load().from_project.project_instructions, None);
}

/// A save says which version the file had when it merged over it (read under
/// the lock) and which it left: a client tells its own write from one by
/// another process with the first, and takes the second as the version it saw.
#[test]
fn a_save_reports_the_files_stamp_before_and_after_it() {
    let home = seeded_with_y();
    stamp(&home.file(), 1000);
    let then = stamp_of(&home.file());
    let mut doc = home.load();
    doc.profile = Some("a".to_string());
    let settled = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(settled.merged_over(), then, "the file it found");
    assert_ne!(settled.written(), then, "the file was replaced");
    assert_eq!(settled.written(), stamp_of(&home.file()));

    // No file yet: nothing was merged over.
    let fresh = Home::new();
    let first = save_config_to_path_settling(&fresh.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(first.merged_over(), None);
    assert_eq!(first.written(), stamp_of(&fresh.file()));
}
