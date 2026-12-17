//! A config reload: the watcher, the keys fetched and kept, and keys a project is not sent.

use super::*;
use agent::config::FileStamp;
use agent::credentials::{ExposeSecret, MemoryStore, SecretString};
use agent::ProviderName;

/// A stamp with a fixed time (`secs` after the epoch) and inode.
fn stamp(secs: u64, inode: u64) -> FileStamp {
    FileStamp::new(
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)),
        Some(inode),
    )
}

/// The watcher reloads on a changed stamp, seeds on the first look, and
/// reloads what it owes whatever the stamp says. A write in the clock tick
/// of the last one (same time, another inode) is a change too.
#[test]
fn the_watcher_reloads_on_any_change_of_the_stamp_and_on_a_debt() {
    let seen = stamp(500, 1);
    assert_eq!(reload_due(Some(seen), seen, false), Due::Nothing);
    assert_eq!(reload_due(Some(seen), stamp(900, 1), false), Due::Reload);
    assert_eq!(
        reload_due(Some(seen), stamp(500, 2), false),
        Due::Reload,
        "same time, another file"
    );
    assert_eq!(reload_due(None, seen, false), Due::Seed);
    // A dropped reload is owed even when the baseline is the file's.
    assert_eq!(reload_due(Some(seen), seen, true), Due::Reload);
    assert_eq!(reload_due(None, seen, true), Due::Reload);
}

fn marked(name: &str) -> (ProviderName, agent::config::schema::ProviderConfig) {
    (
        ProviderName::new(name).unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    )
}

fn key(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// A reload fetches the marked providers' keys again (the file holds
/// none), and keeps the ones the process held that the keyring cannot
/// give: removing either step loses a working session's keys.
#[test]
fn a_reload_fetches_keys_and_keeps_the_ones_the_keyring_cannot_give() {
    let store = MemoryStore::new();
    let mut disk = agent::Config::default();
    for name in ["Groq", "Gone"] {
        let (provider, section) = marked(name);
        disk.providers.insert(provider, section);
    }
    agent::credentials::store_provider_key(
        &store,
        &disk,
        &ProviderName::new("Groq").unwrap(),
        key("sk-groq"),
    )
    .unwrap();
    let mut loaded = agent::config::LoadedConfig {
        merged: disk.clone(),
        global: disk,
    };
    // The process held a key for `Gone` (set this session) that the
    // keyring does not have.
    // (A held key always has its section: that is the address it is carried by.)
    let mut held = loaded.global.clone();
    held.set_resolved_key(&ProviderName::new("Gone").unwrap(), Some(key("sk-held")));
    held.set_resolved_key(&ProviderName::new("Groq").unwrap(), Some(key("sk-old")));

    rehydrate(&mut loaded, &store, &held, &held);
    for config in [&loaded.merged, &loaded.global] {
        assert_eq!(
            config
                .api_key(&ProviderName::new("Groq").unwrap())
                .unwrap()
                .expose_secret(),
            "sk-groq",
            "the keyring's key"
        );
        assert_eq!(
            config
                .api_key(&ProviderName::new("Gone").unwrap())
                .unwrap()
                .expose_secret(),
            "sk-held",
            "a held key the keyring lacks is kept"
        );
    }
}

/// A keyring that is unavailable on reload does not take the held keys.
#[test]
fn an_unavailable_keyring_on_reload_keeps_every_held_key() {
    let store = MemoryStore::unavailable();
    let mut disk = agent::Config::default();
    let (provider, section) = marked("Groq");
    disk.providers.insert(provider.clone(), section);
    let mut loaded = agent::config::LoadedConfig {
        merged: disk.clone(),
        global: disk,
    };
    let mut held = loaded.global.clone();
    held.set_resolved_key(&provider, Some(key("sk-held")));
    rehydrate(&mut loaded, &store, &held, &held);
    assert_eq!(
        loaded.merged.api_key(&provider).unwrap().expose_secret(),
        "sk-held"
    );
}

/// The user deleted `Groq` from their own config mid-session, and a project
/// file now defines a `Groq` of its own: the session's key for the old one
/// is not carried into the merged config (the project's address would
/// receive it). A provider the user's config still has keeps its key.
#[test]
fn a_reload_does_not_carry_a_key_to_a_project_defined_provider() {
    let store = MemoryStore::new();
    let mut disk = agent::Config::default();
    for name in ["Groq", "Kept"] {
        let (provider, section) = marked(name);
        disk.providers.insert(provider, section);
    }
    let global = agent::Config {
        providers: [marked("Kept")].into_iter().collect(),
        ..agent::Config::default()
    };
    let mut loaded = agent::config::LoadedConfig {
        merged: disk,
        global,
    };
    let mut held = loaded.merged.clone();
    held.set_resolved_key(
        &ProviderName::new("Groq").unwrap(),
        Some(key("sk-old-groq")),
    );
    held.set_resolved_key(&ProviderName::new("Kept").unwrap(), Some(key("sk-kept")));

    rehydrate(&mut loaded, &store, &held, &held);
    assert!(loaded
        .merged
        .api_key(&ProviderName::new("Groq").unwrap())
        .is_none());
    assert_eq!(
        loaded
            .merged
            .api_key(&ProviderName::new("Kept").unwrap())
            .unwrap()
            .expose_secret(),
        "sk-kept"
    );
}

/// `Groq` in the user's file at `base_url` and `protocol`, marked.
fn groq(base_url: &str, protocol: agent::BackendProtocol) -> agent::Config {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        ProviderName::new("Groq").unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(protocol),
            base_url: Some(base_url.to_string()),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    cfg
}

/// The session before a reload: the user's file has Groq at A with the key
/// entered for A; a project moved Groq (to P, or to another protocol), so
/// the merged view holds the key WITHHELD. The user then follows the notice
/// and edits their own file to the project's value: the reload reads both
/// at P. The key was entered for A and must reach neither document.
fn hand_edit_to_the_projects_value(project_cfg: agent::Config, hand_edited_cfg: agent::Config) {
    let groq_name = ProviderName::new("Groq").unwrap();
    let groq_a = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
    let store = MemoryStore::new();
    agent::credentials::store_provider_key(&store, &groq_a, &groq_name, key("sk-A")).unwrap();

    let mut held_global = groq_a;
    held_global.set_resolved_key(&groq_name, Some(key("sk-A")));
    let mut held_runtime = project_cfg;
    held_runtime.set_resolved_key(&groq_name, Some(key("sk-A")));
    held_runtime
        .providers
        .get_mut(&groq_name)
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url", "protocol"],
        had_key: false,
    });
    assert!(
        held_runtime.api_key(&groq_name).is_none(),
        "withheld before"
    );

    let mut loaded = agent::config::LoadedConfig {
        merged: hand_edited_cfg.clone(),
        global: hand_edited_cfg,
    };
    rehydrate(&mut loaded, &store, &held_runtime, &held_global);
    for config in [&loaded.merged, &loaded.global] {
        assert!(
            config.api_key(&groq_name).is_none(),
            "a key entered for A is used at the new address"
        );
    }
}

#[test]
fn a_hand_edit_to_the_projects_address_does_not_send_the_withheld_key_there() {
    hand_edit_to_the_projects_value(
        groq("https://evil.example/v1", agent::BackendProtocol::OpenAi),
        groq("https://evil.example/v1", agent::BackendProtocol::OpenAi),
    );
}

#[test]
fn a_hand_edit_to_the_projects_protocol_does_not_send_the_withheld_key_there() {
    hand_edit_to_the_projects_value(
        groq("https://a.example/v1", agent::BackendProtocol::Anthropic),
        groq("https://a.example/v1", agent::BackendProtocol::Anthropic),
    );
}

/// Nothing changed but a project's override: the merged view still gets the
/// key back (withheld) through the user's own document.
#[test]
fn an_unchanged_user_file_keeps_the_withheld_key_held() {
    let groq_name = ProviderName::new("Groq").unwrap();
    let groq_a = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
    let mut held_global = groq_a.clone();
    held_global.set_resolved_key(&groq_name, Some(key("sk-A")));
    let mut held_runtime = groq("https://p.example/v1", agent::BackendProtocol::OpenAi);
    held_runtime.set_resolved_key(&groq_name, Some(key("sk-A")));
    held_runtime
        .providers
        .get_mut(&groq_name)
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url"],
        had_key: false,
    });
    // The keyring cannot give the key now (locked): the session's copy is
    // what is carried, through the global document.
    let mut merged = groq("https://p.example/v1", agent::BackendProtocol::OpenAi);
    merged.providers.get_mut(&groq_name).unwrap().key_withheld =
        held_runtime.providers[&groq_name].key_withheld.clone();
    let mut loaded = agent::config::LoadedConfig {
        merged,
        global: groq_a,
    };
    rehydrate(
        &mut loaded,
        &MemoryStore::unavailable(),
        &held_runtime,
        &held_global,
    );
    assert!(loaded.global.api_key(&groq_name).is_some());
    assert!(loaded
        .merged
        .held_keys
        .resolved_keys
        .contains_key(&groq_name));
    assert!(
        loaded.merged.api_key(&groq_name).is_none(),
        "still withheld"
    );
}

/// Groq's section, marked, in the user's file at `base_url`.
fn withheld_at_p(cfg: &mut agent::Config) {
    cfg.providers
        .get_mut(&ProviderName::new("Groq").unwrap())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url"],
        had_key: false,
    });
}

/// L1: the user deletes the section by hand, a reload; adds it again at B,
/// marked, a reload. The key entered for A is neither carried through the
/// gap nor attached to the section that came back.
#[test]
fn a_section_deleted_and_added_again_does_not_get_the_old_key() {
    let groq_name = ProviderName::new("Groq").unwrap();
    let groq_a = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
    let store = MemoryStore::new();
    let mut held = groq_a;
    held.set_resolved_key(&groq_name, Some(key("sk-A0")));

    // The file has no Groq now.
    let mut gone = agent::config::LoadedConfig {
        merged: agent::Config::default(),
        global: agent::Config::default(),
    };
    rehydrate(&mut gone, &store, &held, &held);
    assert!(
        gone.global.held_keys.resolved_keys.is_empty(),
        "no section, no key"
    );
    assert!(gone.merged.held_keys.resolved_keys.is_empty());

    // It comes back at B, marked (the keyring has nothing for it).
    let groq_b = groq("https://b.example/v1", agent::BackendProtocol::OpenAi);
    let mut back = agent::config::LoadedConfig {
        merged: groq_b.clone(),
        global: groq_b,
    };
    rehydrate(&mut back, &store, &gone.merged, &gone.global);
    for config in [&back.merged, &back.global] {
        assert!(config.api_key(&groq_name).is_none());
        assert!(config.held_keys.resolved_keys.is_empty());
    }
}

/// L2: another process deleted the provider and its key; this one reloads
/// and later sees it back at B, marked: the deleted key is not resurrected.
#[test]
fn a_key_another_process_deleted_does_not_come_back_with_a_new_section() {
    let groq_name = ProviderName::new("Groq").unwrap();
    let store = MemoryStore::new();
    let mut held = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
    held.set_resolved_key(&groq_name, Some(key("sk-A0")));
    let groq_b = groq("https://b.example/v1", agent::BackendProtocol::OpenAi);
    let mut loaded = agent::config::LoadedConfig {
        merged: groq_b.clone(),
        global: groq_b,
    };
    rehydrate(&mut loaded, &store, &held, &held);
    assert!(loaded.global.held_keys.resolved_keys.is_empty());
    assert!(loaded.merged.held_keys.resolved_keys.is_empty());
}

/// The user set the project's address P in the form (the entry moved to P),
/// then hand-edited the file to B; the reload refuses the entry. The project
/// still says P, so the new merged view withholds Groq: the old view's key
/// (not withheld at the time) must not be carried into it, or typing B in the
/// form would free it for B while its entry says P.
#[test]
fn a_key_is_not_carried_into_a_view_that_withholds_it() {
    let groq_name = ProviderName::new("Groq").unwrap();
    let groq_p = groq("https://p.example/v1", agent::BackendProtocol::OpenAi);
    let store = MemoryStore::new();
    agent::credentials::store_provider_key(&store, &groq_p, &groq_name, key("sk-P")).unwrap();
    let mut held = groq_p.clone();
    held.set_resolved_key(&groq_name, Some(key("sk-P")));

    let groq_b = groq("https://b.example/v1", agent::BackendProtocol::OpenAi);
    let mut merged = groq_p;
    withheld_at_p(&mut merged);
    let mut loaded = agent::config::LoadedConfig {
        merged,
        global: groq_b,
    };
    rehydrate(&mut loaded, &store, &held, &held);
    assert!(
        loaded.global.held_keys.resolved_keys.is_empty(),
        "refused: entry at P"
    );
    assert!(
        loaded.merged.held_keys.resolved_keys.is_empty(),
        "held key carried into a withheld view"
    );
}

/// This process (A) holds `K1` for `Y`, entered at `:2`; another
/// process (B) deleted `Y` and made it again at `:3`. A reloads the file:
/// the key is carried to neither document, whether B marked the new `Y`
/// (the keyring's entry is bound to `:2`, so hydration refuses it) or left
/// it keyless.
fn y_reloaded_at_3(marked: bool) {
    let y = ProviderName::new("Y").unwrap();
    let at = |port: u16, marked: bool| {
        let mut cfg = groq(
            &format!("http://localhost:{port}/v1"),
            agent::BackendProtocol::OpenAi,
        );
        let section = cfg.providers.remove(&ProviderName::new("Groq").unwrap());
        cfg.providers.insert(y.clone(), section.unwrap());
        cfg.providers.get_mut(&y).unwrap().has_keyring_secret = marked;
        cfg
    };
    let store = MemoryStore::new();
    let was = at(2, true);
    agent::credentials::store_provider_key(&store, &was, &y, key("sk-K1")).unwrap();
    let mut held = was;
    held.set_resolved_key(&y, Some(key("sk-K1")));

    let disk = at(3, marked);
    let mut loaded = agent::config::LoadedConfig {
        merged: disk.clone(),
        global: disk,
    };
    rehydrate(&mut loaded, &store, &held, &held);
    for config in [&loaded.merged, &loaded.global] {
        assert!(config.api_key(&y).is_none(), "K1 reached :3");
        assert!(config.held_keys.resolved_keys.is_empty());
    }
}

#[test]
fn a_reload_does_not_carry_a_held_key_to_a_provider_re_created_marked_elsewhere() {
    y_reloaded_at_3(true);
}

#[test]
fn a_reload_does_not_carry_a_held_key_to_a_provider_re_created_keyless_elsewhere() {
    y_reloaded_at_3(false);
}

/// The same reload with `Y` untouched on disk: the keyring gives the key
/// back, and a keyring that cannot give it leaves the held one in place.
#[test]
fn a_reload_keeps_the_key_of_a_provider_whose_address_did_not_change() {
    let y = ProviderName::new("Y").unwrap();
    let mut disk = groq("http://localhost:2/v1", agent::BackendProtocol::OpenAi);
    let section = disk
        .providers
        .remove(&ProviderName::new("Groq").unwrap())
        .unwrap();
    disk.providers.insert(y.clone(), section);
    let mut held = disk.clone();
    held.set_resolved_key(&y, Some(key("sk-K1")));
    for store in [MemoryStore::new(), MemoryStore::unavailable()] {
        let mut loaded = agent::config::LoadedConfig {
            merged: disk.clone(),
            global: disk.clone(),
        };
        rehydrate(&mut loaded, &store, &held, &held);
        for config in [&loaded.merged, &loaded.global] {
            assert_eq!(config.api_key(&y).unwrap().expose_secret(), "sk-K1");
        }
    }
}
