use agent::AgentOp;
use tokio::sync::mpsc;

use super::pending_reply::{self, off_loop::on_thread};
use crate::app::{App, PendingAgentReplyKind, PendingReplyResolution};
use crate::slash::sys_msg;

/// Poll the user-global config file's stamp (modification time and inode); on
/// a change, reload from disk and ship the fresh config to the agent. This is the "external
/// editor" half of the TUI↔YAML sync — the TUI half already pushes via
/// `PanelAction::ReloadConfig` on every save it makes itself.
///
/// Bug-shaped detail: TUI-initiated saves also change the stamp, which
/// would cause a redundant rebuild every time the user toggles a
/// setting. TUI saves flush the single writer and call `record_config_stamp`,
/// so this watcher usually sees a baseline that already matches.
pub(super) fn maybe_reload_config(app: &mut App, pending_tx: &pending_reply::PendingReplySender) {
    // The TUI has one reply-bearing operation slot. Leave the baseline untouched
    // while it is occupied so this external edit is retried as soon as that
    // operation finishes instead of being observed and then dropped.
    if app.pending_reply.pending.is_some() {
        return;
    }

    let path = agent::config::user_config_path();
    let Some(current) = crate::app::file_stamp(&path) else {
        return;
    };
    // A reload dropped because this process saved while one was under way is
    // owed whatever the stamp says (the baseline may already be the save's).
    let owed = std::mem::take(&mut app.settings.config_reload_wanted);
    match reload_due(app.settings.config_stamp, current, owed) {
        Due::Nothing => return,
        // Seed the baseline on first observation without firing a reload —
        // otherwise launching against a pre-existing config file would
        // trigger an immediate bundle rebuild for no reason.
        Due::Seed => {
            app.settings.config_stamp = Some(current);
            return;
        }
        Due::Reload => app.settings.config_stamp = Some(current),
    }
    // How many saves this process had made when the files are read: a later one
    // makes what is read stale (`ConfigCommit::is_stale`).
    let saves = app.settings.config_writer.saves();
    // `try_load_config_pair` reads global + project YAML synchronously and
    // returns both views from that one pass, so the merged and global
    // snapshots can't straddle a concurrent write.
    start_config_read(app, pending_tx, saves, agent::config::try_load_config_pair);
}

/// Read the config files and fetch the keys on a thread of its own, and hold the
/// pending slot until it answers ([`handle_config_read`]). The keys come back
/// from the keyring in the same step (a config read from disk holds none), and
/// keep what this process already held that the keyring could not give: a locked
/// keychain must not take a working session's keys away. Neither the disk nor a
/// Keychain prompt holds the event loop: the screen goes on drawing and answering
/// keys, and no other config change starts meanwhile (the slot).
pub(super) fn start_config_read(
    app: &mut App,
    pending_tx: &pending_reply::PendingReplySender,
    saves: u64,
    load: impl FnOnce() -> Result<agent::config::LoadedConfig, agent::config::ConfigError>
        + Send
        + 'static,
) -> bool {
    let Some(generation) = app.begin_agent_reply(PendingAgentReplyKind::ConfigRead) else {
        return false;
    };
    let credentials = std::sync::Arc::clone(app.settings.config_writer.credentials());
    let (held_runtime, held_global) = (
        std::sync::Arc::clone(&app.settings.config),
        std::sync::Arc::clone(&app.settings.global_config),
    );
    let read = on_thread("lulu-config-read", move || {
        let mut loaded = load()?;
        rehydrate(
            &mut loaded,
            credentials.as_ref(),
            &held_runtime,
            &held_global,
        );
        Ok(loaded)
    });
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = read.await;
        let _ = pending_tx.send(pending_reply::PendingReplyEvent::config_read(
            generation, saves, result,
        ));
    });
    true
}

/// The thread answered: ship what it read to the agent, once the guards below
/// hold.
pub(super) async fn handle_config_read(
    app: &mut App,
    generation: u64,
    saves: u64,
    result: ConfigRead,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &pending_reply::PendingReplySender,
) {
    let resolution = app.finish_agent_reply(generation, PendingAgentReplyKind::ConfigRead);
    // The wait was stopped, the session moved on, or a turn started meanwhile:
    // not the moment to swap the agent's config (the watcher does not run while
    // a turn streams). What was read is dropped and the file is read once more.
    if resolution != PendingReplyResolution::Active || app.turn.is_streaming {
        app.settings.config_reload_wanted = true;
        return;
    }
    let loaded = match result {
        Ok(Ok(loaded)) => loaded,
        Ok(Err(error)) => {
            // The error names the offending file (global vs project config).
            sys_msg(app, format!("Config reload skipped: {error}."));
            return;
        }
        Err(why) => {
            sys_msg(
                app,
                format!("Config reload skipped: the config read {why}."),
            );
            return;
        }
    };
    // Semantic guard on top of parse-strictness: an empty or gutted file is
    // still VALID yaml (every field is optional), and hot-swapping it would
    // silently drop every configured provider — the running agent then 401s
    // with "no API key". Keep the working in-memory config instead; a restart
    // (or re-adding a provider) accepts the file if the wipe was deliberate.
    if !app.settings.config.providers.is_empty() && loaded.merged.providers.is_empty() {
        sys_msg(
            app,
            format!(
                "Config reload skipped: {} would remove every configured provider; \
                 keeping the current config (restart lulu to accept it).",
                agent::config::user_config_path().display()
            ),
        );
        return;
    }
    // The same guard for the model selection, which `ConfigError::ModelWipe`
    // already enforces on the WRITE path. Without it here the live half of that
    // failure mode stayed open: an edit that parses but drops `model:` hot-swaps
    // the selection to `None`, the rebuild lands on `unconfigured_model()`, and
    // every turn fails until the user re-picks — while the writer guard then also
    // refuses unrelated settings saves, because the in-memory config it is asked
    // to persist has no model.
    if app.settings.config.model.is_some() && loaded.merged.model.is_none() {
        sys_msg(
            app,
            format!(
                "Config reload skipped: {} would clear the selected model; \
                 keeping the current config (restart lulu to accept it).",
                agent::config::user_config_path().display()
            ),
        );
        return;
    }
    let fresh = loaded.merged;
    let commit = pending_reply::ConfigCommit::new(fresh.clone(), loaded.global, saves);
    // Keep App/live state on the old config until the agent accepts the exact
    // candidate. This makes an external edit transactional: a busy/refused or
    // failed rebuild cannot leave the TUI ahead of the agent.
    let _ = pending_reply::start_config_reload(
        app,
        op_tx,
        pending_tx,
        fresh,
        Some("Config reloaded from disk.".to_string()),
        Some(commit),
        // A rename done by editing the file carries no signal: the session's
        // effort for it resets, on both sides.
        Vec::new(),
    )
    .await;
}

/// What the thread that read the config answered.
pub(crate) type ConfigRead = Result<
    Result<agent::config::LoadedConfig, agent::config::ConfigError>,
    pending_reply::off_loop::Unanswered,
>;

/// What the watcher does with the file's `current` stamp.
#[derive(Debug, PartialEq, Eq)]
enum Due {
    /// The file is the one the baseline saw.
    Nothing,
    /// The first look at the file: it becomes the baseline.
    Seed,
    /// The file changed (or a reload is owed): read it again.
    Reload,
}

/// Whether the file with stamp `current` is due for a reload, given the
/// `baseline` the watcher last saw and whether a dropped reload is `owed`. The
/// stamp holds the inode beside the time, so a write in the clock tick of the
/// last one still shows.
fn reload_due(
    baseline: Option<agent::config::FileStamp>,
    current: agent::config::FileStamp,
    owed: bool,
) -> Due {
    match baseline {
        _ if owed => Due::Reload,
        Some(seen) if seen == current => Due::Nothing,
        Some(_) => Due::Reload,
        None => Due::Seed,
    }
}

/// The keys of a config just re-read from disk (it holds none): fetched from
/// the keyring for the providers the global file marks, plus the keys this
/// process already held that the keyring could not give (set this session, or
/// a locked keychain), so an external edit never takes a working session's
/// keys away.
fn rehydrate(
    loaded: &mut agent::config::LoadedConfig,
    store: &dyn agent::credentials::CredentialStore,
    held_runtime: &agent::Config,
    held_global: &agent::Config,
) {
    agent::credentials::hydrate_pair(&mut loaded.merged, &mut loaded.global, store);
    // The user's own document first: it carries a key only while its address is
    // the one it had (`carry_keys_from`), so what it still holds was entered for
    // the address it has now.
    loaded.global.carry_keys_from(held_global);
    // Then the merged view, for providers the user's own config still has (one
    // deleted from it mid-session that a project file now defines, with an
    // address of its own, must not inherit the session's key for the old one).
    // A key the old merged view held WITHHELD is not the merged address's: the
    // old view's address was the project's, not the one the key was entered for,
    // so it comes back only through the user's own document, which still holds
    // it while its address is unchanged. Otherwise a hand edit that sets the
    // project's address in the user's file would send the key there.
    // The same for a key the NEW view withholds (a project still moves the
    // provider, or moves it again): its mark is cleared by the next edit in the
    // form, and the key held must be the user document's by then.
    let withheld_now: Vec<_> = loaded
        .merged
        .providers
        .keys()
        .filter(|name| loaded.merged.key_withheld(name).is_some())
        .cloned()
        .collect();
    let global = &loaded.global;
    loaded.merged.carry_keys_where(held_runtime, |name| {
        global.has_key_source(name)
            && ((held_runtime.key_withheld(name).is_none() && !withheld_now.contains(name))
                || global.resolved_keys.contains_key(name))
    });
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    fn hand_edit_to_the_projects_value(project: agent::Config, hand_edited: agent::Config) {
        let groq_name = ProviderName::new("Groq").unwrap();
        let a = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
        let store = MemoryStore::new();
        agent::credentials::store_provider_key(&store, &a, &groq_name, key("sk-A")).unwrap();

        let mut held_global = a;
        held_global.set_resolved_key(&groq_name, Some(key("sk-A")));
        let mut held_runtime = project;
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
            merged: hand_edited.clone(),
            global: hand_edited,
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
        let a = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
        let mut held_global = a.clone();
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
        let mut loaded = agent::config::LoadedConfig { merged, global: a };
        rehydrate(
            &mut loaded,
            &MemoryStore::unavailable(),
            &held_runtime,
            &held_global,
        );
        assert!(loaded.global.api_key(&groq_name).is_some());
        assert!(loaded.merged.resolved_keys.contains_key(&groq_name));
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
        let a = groq("https://a.example/v1", agent::BackendProtocol::OpenAi);
        let store = MemoryStore::new();
        let mut held = a;
        held.set_resolved_key(&groq_name, Some(key("sk-A0")));

        // The file has no Groq now.
        let mut gone = agent::config::LoadedConfig {
            merged: agent::Config::default(),
            global: agent::Config::default(),
        };
        rehydrate(&mut gone, &store, &held, &held);
        assert!(gone.global.resolved_keys.is_empty(), "no section, no key");
        assert!(gone.merged.resolved_keys.is_empty());

        // It comes back at B, marked (the keyring has nothing for it).
        let b = groq("https://b.example/v1", agent::BackendProtocol::OpenAi);
        let mut back = agent::config::LoadedConfig {
            merged: b.clone(),
            global: b,
        };
        rehydrate(&mut back, &store, &gone.merged, &gone.global);
        for config in [&back.merged, &back.global] {
            assert!(config.api_key(&groq_name).is_none());
            assert!(config.resolved_keys.is_empty());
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
        let b = groq("https://b.example/v1", agent::BackendProtocol::OpenAi);
        let mut loaded = agent::config::LoadedConfig {
            merged: b.clone(),
            global: b,
        };
        rehydrate(&mut loaded, &store, &held, &held);
        assert!(loaded.global.resolved_keys.is_empty());
        assert!(loaded.merged.resolved_keys.is_empty());
    }

    /// The user set the project's address P in the form (the entry moved to P),
    /// then hand-edited the file to B; the reload refuses the entry. The project
    /// still says P, so the new merged view withholds Groq: the old view's key
    /// (not withheld at the time) must not be carried into it, or typing B in the
    /// form would free it for B while its entry says P.
    #[test]
    fn a_key_is_not_carried_into_a_view_that_withholds_it() {
        let groq_name = ProviderName::new("Groq").unwrap();
        let p = groq("https://p.example/v1", agent::BackendProtocol::OpenAi);
        let store = MemoryStore::new();
        agent::credentials::store_provider_key(&store, &p, &groq_name, key("sk-P")).unwrap();
        let mut held = p.clone();
        held.set_resolved_key(&groq_name, Some(key("sk-P")));

        let b = groq("https://b.example/v1", agent::BackendProtocol::OpenAi);
        let mut merged = p;
        withheld_at_p(&mut merged);
        let mut loaded = agent::config::LoadedConfig { merged, global: b };
        rehydrate(&mut loaded, &store, &held, &held);
        assert!(
            loaded.global.resolved_keys.is_empty(),
            "refused: entry at P"
        );
        assert!(
            loaded.merged.resolved_keys.is_empty(),
            "held key carried into a withheld view"
        );
    }

    /// #275: this process (A) holds `K1` for `Y`, entered at `:2`; another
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
            assert!(config.resolved_keys.is_empty());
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
}

#[cfg(test)]
mod read_tests;
