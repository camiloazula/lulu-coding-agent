#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use capabilities_core::{SecretEnv, SecretFromStore, ServerSecrets};
use config::credentials::{CredentialStore, ExposeSecret, MemoryStore, SecretString};
use serde_json::json;

use super::*;

/// A value that must never show anywhere but the store.
const VALUE: &str = "tvly-0123456789abcdef-THE-KEY";

fn secret(env: &str, label: &str, url: Option<&str>, optional: bool) -> SecretFromStore {
    SecretFromStore {
        env: env.to_string(),
        label: label.to_string(),
        url: url.map(str::to_string),
        optional,
    }
}

fn plugin_server() -> ServerSecrets {
    ServerSecrets::of_plugin(
        "lulu-tavily",
        "lulu-tavily",
        [secret(
            "TAVILY_API_KEY",
            "Tavily API key",
            Some("https://app.tavily.com/home"),
            false,
        )],
    )
    .expect("a usable declaration")
}

fn book() -> (KeyBook, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    (KeyBook::inline(store.clone()), store)
}

fn block<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(future)
}

#[test]
fn a_declared_secret_is_one_row_with_its_label_hint_and_note() {
    let (book, store) = book();
    let rows = key_rows(&[plugin_server()], &book, &SecretEnv::default());
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.server, "lulu-tavily/lulu-tavily");
    assert_eq!(row.plugin.as_deref(), Some("lulu-tavily"));
    assert_eq!(row.account, "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY");
    assert_eq!(row.id(), "key:mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY");
    assert_eq!(row.label(), "Tavily API key");
    assert_eq!(row.hint().as_deref(), Some("Get a key at app.tavily.com"));
    assert_eq!(row.value_text(), "key missing: Tavily API key");
    assert_eq!(row.state_words(), "Missing");
    assert!(row.blocks_calls() && !row.is_set());

    store
        .set(&row.account, &SecretString::from(VALUE.to_string()))
        .unwrap();
    let rows = key_rows(
        &[plugin_server()],
        &book.clone_fresh(),
        &SecretEnv::default(),
    );
    assert_eq!(rows[0].value_text(), "key set: Tavily API key");
    assert_eq!(rows[0].state_words(), "Set");
    assert!(rows[0].is_set() && !rows[0].blocks_calls());
}

impl KeyBook {
    /// A book that has read nothing yet, over the same store.
    fn clone_fresh(&self) -> Self {
        Self::inline(Arc::clone(&self.inner.store))
    }
}

#[test]
fn an_optional_secret_says_so_and_never_blocks_a_call() {
    let (book, _) = book();
    let server = ServerSecrets::of_plugin(
        "lulu-tavily",
        "lulu-tavily",
        [secret("TAVILY_API_KEY", "Tavily API key", None, true)],
    )
    .unwrap();
    let rows = key_rows(&[server], &book, &SecretEnv::default());
    assert_eq!(rows[0].value_text(), "no key (optional): Tavily API key");
    assert_eq!(rows[0].state_words(), "Optional: none set");
    assert_eq!(rows[0].hint(), None);
    assert!(!rows[0].blocks_calls());
    assert_eq!(missing_notice(&rows), None);
}

#[test]
fn the_rows_keep_the_declared_order_under_a_plugin_and_under_a_configured_server() {
    let (book, _) = book();
    let plugin = ServerSecrets::of_plugin(
        "lulu-x",
        "x",
        [
            secret("SECOND_KEY", "Second", None, false),
            secret("FIRST_KEY", "First", None, false),
        ],
    )
    .unwrap();
    let configured = ServerSecrets::of_config(
        "mine",
        &json!({
            "transport": "stdio",
            "command": "x",
            "secrets": [
                {"env": "B_KEY", "label": "B key"},
                {"env": "a_bad", "label": "Refused: not a variable name"},
                {"env": "A_KEY", "label": "A key", "url": "https://example.com/keys"}
            ]
        }),
    )
    .expect("two usable declarations");
    assert_eq!(configured.plugin, None);
    let rows = key_rows(&[plugin, configured], &book, &SecretEnv::default());
    let order: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.server.as_str(), row.secret.env.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            ("lulu-x/x", "SECOND_KEY"),
            ("lulu-x/x", "FIRST_KEY"),
            ("mine", "B_KEY"),
            ("mine", "A_KEY"),
        ]
    );
    assert_eq!(rows_of(&rows, "mine").count(), 2);
    assert_eq!(
        find_row(&rows, "key:mcp:mine:A_KEY").map(KeyRow::label),
        Some("A key")
    );
    assert_eq!(
        ServerSecrets::of_config("none", &json!({"command": "x"})),
        None
    );
}

#[test]
fn a_plugin_row_gets_the_one_line_notice_of_a_missing_required_key() {
    let (book, store) = book();
    let rows = key_rows(&[plugin_server()], &book, &SecretEnv::default());
    assert_eq!(
        missing_notice(&rows).as_deref(),
        Some("key missing: Tavily API key")
    );
    store
        .set(&rows[0].account, &SecretString::from(VALUE.to_string()))
        .unwrap();
    let rows = key_rows(
        &[plugin_server()],
        &book.clone_fresh(),
        &SecretEnv::default(),
    );
    assert_eq!(missing_notice(&rows), None);
}

#[test]
fn editing_writes_the_store_and_an_empty_edit_forgets_the_entry() {
    let (book, store) = book();
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);

    let said = block(book.edit(&row, &format!("  {VALUE}\n")));
    assert!(!said.failed, "{said:?}");
    assert_eq!(
        said.text,
        "Saved Tavily API key. The server uses it from its next call."
    );
    assert_eq!(
        store.get(&row.account).unwrap().unwrap().expose_secret(),
        VALUE,
        "trimmed, and written under the account"
    );
    assert_eq!(book.state(&row.account), KeyState::Set);

    let said = block(book.edit(&row, ""));
    assert_eq!(said, KeyNotice::ok("Forgot Tavily API key.".to_string()));
    assert_eq!(store.get(&row.account).unwrap().map(|_| ()), None);
    assert_eq!(book.state(&row.account), KeyState::Missing);
}

#[test]
fn a_key_with_a_space_or_a_line_break_is_refused_and_nothing_is_written() {
    let (book, store) = book();
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    for typed in ["Bearer abc", "abc\ndef"] {
        let said = block(book.edit(&row, typed));
        assert!(said.failed, "{typed:?}");
        assert!(!said.text.contains("abc"), "{said:?}");
    }
    assert!(store.get(&row.account).unwrap().is_none());
}

#[test]
fn a_store_that_fails_changes_nothing_and_says_why() {
    let store = Arc::new(MemoryStore::unavailable());
    let book = KeyBook::inline(store);
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    assert_eq!(row.state, KeyState::Unreadable);
    assert_eq!(row.value_text(), "keyring not readable: Tavily API key");
    let said = block(book.edit(&row, VALUE));
    assert!(said.failed);
    assert!(
        said.text.starts_with("Could not save Tavily API key: "),
        "{said:?}"
    );
    assert!(said.text.ends_with("Nothing was changed."), "{said:?}");
    assert!(!said.text.contains(VALUE));
    assert_eq!(book.state(&row.account), KeyState::Unreadable);
}

/// The value reaches the store and nothing else: no row, hint, notice,
/// answer or debug text holds it, before or after the write.
#[test]
fn the_value_never_appears_in_a_row_a_hint_a_notice_or_an_answer() {
    let (book, store) = book();
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    let mut seen = vec![format!("{book:?}")];
    let said = block(book.edit(&row, VALUE));
    seen.push(format!("{said:?}"));
    let rows = key_rows(&[plugin_server()], &book, &SecretEnv::default());
    for row in &rows {
        seen.push(format!("{row:?}"));
        seen.push(row.value_text());
        seen.extend(row.hint());
        seen.push(row.id());
        seen.push(row.account.clone());
    }
    seen.extend(missing_notice(&rows));
    let forgot = block(book.edit(&rows[0], ""));
    seen.push(format!("{forgot:?}"));
    let again = block(book.edit(&rows[0], "has space"));
    seen.push(again.text);
    for text in seen {
        assert!(!text.contains(VALUE), "the key shows in {text:?}");
        assert!(
            !text.contains("0123456789abcdef"),
            "the key shows in {text:?}"
        );
    }
    assert!(store.get(&row.account).unwrap().is_none());
}

#[test]
fn the_book_wakes_its_frontend_when_an_answer_lands() {
    let (book, _) = book();
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woken);
    book.on_change(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    let after_read = woken.load(Ordering::SeqCst);
    assert!(after_read >= 1);
    block(book.edit(&row, VALUE));
    assert!(woken.load(Ordering::SeqCst) > after_read);
}

#[test]
fn a_threaded_book_answers_through_the_future() {
    let store = Arc::new(MemoryStore::new());
    let book = KeyBook::new(store.clone());
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    block(book.refresh([row.account.clone()]));
    assert_eq!(book.state(&row.account), KeyState::Missing);
    let said = block(book.edit(&row, VALUE));
    assert!(!said.failed, "{said:?}");
    assert_eq!(book.state(&row.account), KeyState::Set);
    assert!(store.get(&row.account).unwrap().is_some());
}

/// A store whose first read waits until the test lets it go.
struct FirstReadWaits {
    reads: AtomicUsize,
    go: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    kept: MemoryStore,
}

impl CredentialStore for FirstReadWaits {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<SecretString>, config::credentials::CredentialError> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 0 {
            let go = self.go.lock().unwrap().take();
            if let Some(go) = go {
                let _ = go.recv();
            }
        }
        self.kept.get(account)
    }

    fn set(
        &self,
        account: &str,
        secret: &SecretString,
    ) -> Result<(), config::credentials::CredentialError> {
        self.kept.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), config::credentials::CredentialError> {
        self.kept.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A refresh asked for while an earlier read of the same account is still
/// waiting on the keyring answers for that account when it is awaited: it
/// never leaves the row at `checking` (ACP's `/plugins` right after a session
/// opens, which starts a read of its own).
#[test]
fn a_refresh_during_a_read_still_answers_for_its_account() {
    let (let_go, go) = std::sync::mpsc::channel();
    let store = Arc::new(FirstReadWaits {
        reads: AtomicUsize::new(0),
        go: Mutex::new(Some(go)),
        kept: MemoryStore::new(),
    });
    let book = KeyBook::new(store.clone());
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    let first = book.refresh([row.account.clone()]);
    while store.reads.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    block(book.refresh([row.account.clone()]));
    assert_eq!(book.state(&row.account), KeyState::Missing);
    let_go.send(()).unwrap();
    block(first);
    assert_eq!(book.state(&row.account), KeyState::Missing);
}

/// A store whose first write panics, then keeps what it is given.
struct PanicsOnce {
    panicked: std::sync::atomic::AtomicBool,
    kept: MemoryStore,
}

impl CredentialStore for PanicsOnce {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<SecretString>, config::credentials::CredentialError> {
        self.kept.get(account)
    }

    fn set(
        &self,
        account: &str,
        secret: &SecretString,
    ) -> Result<(), config::credentials::CredentialError> {
        assert!(
            self.panicked.swap(true, Ordering::SeqCst),
            "the keyring blew up"
        );
        self.kept.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), config::credentials::CredentialError> {
        self.kept.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A write that never ends (the keyring call panicked) is reported as failed
/// and lets the key go: the row says what it said before, not `saving` for
/// ever, and the next edit is not refused as still running.
#[test]
fn a_write_that_panics_is_a_failure_and_the_next_edit_is_not_refused() {
    for threaded in [false, true] {
        let store: Arc<PanicsOnce> = Arc::new(PanicsOnce {
            panicked: std::sync::atomic::AtomicBool::new(false),
            kept: MemoryStore::new(),
        });
        let book = if threaded {
            KeyBook::new(store.clone())
        } else {
            KeyBook::inline(store.clone())
        };
        let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
        block(book.refresh([row.account.clone()]));
        let said = block(book.edit(&row, VALUE));
        assert!(said.failed, "{said:?}");
        assert!(!said.text.contains(VALUE));
        assert_eq!(book.state(&row.account), KeyState::Missing, "{threaded}");
        let said = block(book.edit(&row, VALUE));
        assert!(!said.failed, "{said:?}");
        assert_eq!(book.state(&row.account), KeyState::Set);
    }
}

/// A store that leaves the OS keyring alone by choice, as `key_store: env` does.
struct OffStore;

impl CredentialStore for OffStore {
    fn get(
        &self,
        _account: &str,
    ) -> Result<Option<SecretString>, config::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn set(
        &self,
        _account: &str,
        _secret: &SecretString,
    ) -> Result<(), config::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn delete(&self, _account: &str) -> Result<(), config::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("key_store: env")
    }
}

impl OffStore {
    fn refusal(&self) -> config::credentials::CredentialError {
        config::credentials::CredentialError::Off(
            "the OS keyring is off (key_store: env): keys come from the environment".to_string(),
        )
    }
}

/// The map of a user who allowed the Tavily plugin to read its key from the
/// variable of its own name: what `Use $TAVILY_API_KEY` writes.
fn allowed() -> SecretEnv {
    SecretEnv::from_value(&json!({
        "lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "TAVILY_API_KEY"},
    }))
}

/// The map of a user who renamed the Tavily key's variable.
fn renamed() -> SecretEnv {
    SecretEnv::from_value(&json!({
        "lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "WORK_TAVILY_KEY"},
    }))
}

/// Rows where the keyring is off by choice, with `exported` as the environment.
fn env_rows(env: &SecretEnv, exported: &[&str]) -> Vec<KeyRow> {
    let book = KeyBook::inline(Arc::new(OffStore));
    key_rows_in(&[plugin_server()], &book, env, &|variable| {
        exported.contains(&variable)
    })
}

/// Where the keyring is off by the person's choice a server's key is read from
/// lulu's environment: the row says from which variable and whether it is
/// set, in the words every frontend shares, and the keyring is never asked.
#[test]
fn a_row_under_env_says_which_variable_it_is_read_from_and_whether_it_is_set() {
    let none = allowed();
    let row = env_rows(&none, &[]).remove(0);
    assert!(row.read_only() && row.off.as_deref() == Some("key_store: env"));
    assert_eq!(row.variable(), Some("TAVILY_API_KEY"));
    assert_eq!(row.state, KeyState::Missing);
    assert_eq!(
        row.state_words(),
        "From $TAVILY_API_KEY · not set — export it before starting lulu"
    );
    assert_eq!(
        row.value_text(),
        "key missing: Tavily API key (export $TAVILY_API_KEY before starting lulu)"
    );
    assert!(row.blocks_calls());

    let row = env_rows(&none, &["TAVILY_API_KEY"]).remove(0);
    assert_eq!(row.state, KeyState::Set);
    assert_eq!(row.state_words(), "From $TAVILY_API_KEY · set");
    assert_eq!(
        row.value_text(),
        "key set: Tavily API key (from $TAVILY_API_KEY)"
    );
    assert!(row.is_set() && !row.blocks_calls());

    // Renamed: the mapped variable is the one asked, and the declared name's
    // being exported counts for nothing.
    let row = env_rows(&renamed(), &["TAVILY_API_KEY"]).remove(0);
    assert_eq!(row.state, KeyState::Missing);
    assert_eq!(
        row.state_words(),
        "From $WORK_TAVILY_KEY · not set — export it before starting lulu"
    );
    let row = env_rows(&renamed(), &["WORK_TAVILY_KEY"]).remove(0);
    assert_eq!(row.state_words(), "From $WORK_TAVILY_KEY · set");
    assert_eq!(row.variable(), Some("WORK_TAVILY_KEY"));
}

#[test]
fn an_optional_key_under_env_is_no_block_and_a_bad_mapping_says_why() {
    let book = KeyBook::inline(Arc::new(OffStore));
    let optional = ServerSecrets::of_plugin(
        "p",
        "s",
        [secret("OPTIONAL_KEY", "Optional key", None, true)],
    )
    .unwrap();
    let allowed = SecretEnv::from_value(&json!({"p/s": {"OPTIONAL_KEY": "OPTIONAL_KEY"}}));
    let row = key_rows_in(&[optional], &book, &allowed, &|_| false).remove(0);
    assert_eq!(row.state_words(), "From $OPTIONAL_KEY · not set (optional)");
    assert_eq!(
        row.value_text(),
        "no key (optional): Optional key (from $OPTIONAL_KEY)"
    );
    assert!(!row.blocks_calls());

    let bad =
        SecretEnv::from_value(&json!({"lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "PATH"}}));
    let row = key_rows_in(&[plugin_server()], &book, &bad, &|_| true).remove(0);
    assert_eq!(row.state, KeyState::Missing, "a bad mapping reads nothing");
    assert!(row
        .state_words()
        .starts_with("secret_env maps TAVILY_API_KEY to"));
    assert_eq!(row.variable(), None);
    assert!(row.blocks_calls());
}

/// Under env the keyring is never asked and a key row is never `checking`.
#[test]
fn rows_under_env_never_ask_the_keyring() {
    use std::sync::atomic::AtomicBool;
    struct Asked(AtomicBool);
    impl CredentialStore for Asked {
        fn get(
            &self,
            _account: &str,
        ) -> Result<Option<SecretString>, config::credentials::CredentialError> {
            self.0.store(true, Ordering::SeqCst);
            Ok(None)
        }
        fn set(
            &self,
            _account: &str,
            _secret: &SecretString,
        ) -> Result<(), config::credentials::CredentialError> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn delete(&self, _account: &str) -> Result<(), config::credentials::CredentialError> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn is_available(&self) -> bool {
            true
        }
        fn off_because(&self) -> Option<&str> {
            Some("key_store: env")
        }
    }
    let store = Arc::new(Asked(AtomicBool::new(false)));
    let book = KeyBook::inline(store.clone());
    let rows = key_rows_in(&[plugin_server()], &book, &allowed(), &|_| true);
    assert_eq!(rows[0].state, KeyState::Set);
    drop(block(book.edit(&rows[0], VALUE)));
    drop(block(book.edit(&rows[0], "")));
    assert!(!store.0.load(Ordering::SeqCst), "the keyring was asked");
}

/// An edit under env changes nothing and names the variable to export.
#[test]
fn an_edit_under_env_is_refused_in_words_that_name_the_variable() {
    let book = KeyBook::inline(Arc::new(OffStore));
    for (env, variable) in [
        (allowed(), "TAVILY_API_KEY"),
        (renamed(), "WORK_TAVILY_KEY"),
    ] {
        let row = key_rows_in(&[plugin_server()], &book, &env, &|_| false).remove(0);
        for typed in [VALUE, ""] {
            let said = block(book.edit(&row, typed));
            assert!(said.failed, "{said:?}");
            assert_eq!(
                said.text,
                format!(
                    "Could not change Tavily API key: with key_store: env, Tavily API key is read \
                     from ${variable} and no key is kept in the OS keyring. Nothing was changed. \
                     Export {variable} before you start lulu: a server's key is read from lulu's \
                     environment when the server starts."
                )
            );
            for gone in ["Settings", "lulu keys set", "key_store: keyring", VALUE] {
                assert!(!said.text.contains(gone), "{gone}: {said:?}");
            }
        }
        // The words a frontend that takes no key says.
        assert!(set_in_terminal_words(&row).starts_with(&format!("Export {variable} before")));
        assert!(no_key_here_words(&row).contains(&format!("Export {variable} before")));
        assert!(!set_in_terminal_words(&row).contains("lulu keys set"));
    }
}

/// `env` chosen in a run that still has the keyring: the next start leaves it,
/// so no server key is written to it or forgotten from it in the meantime, and
/// choosing the keyring again lifts that.
#[test]
fn a_key_is_not_written_once_env_is_chosen_for_the_next_start() {
    let (book, store) = book();
    let row = key_rows(&[plugin_server()], &book, &SecretEnv::default()).remove(0);
    assert!(row.off.is_none(), "this run still has the keyring");
    block(book.edit(&row, VALUE));
    assert!(store.get(&row.account).unwrap().is_some());

    book.keyring_chosen_off(true);
    let row = key_rows(&[plugin_server()], &book, &allowed()).remove(0);
    for typed in ["tvly-another", ""] {
        let said = block(book.edit(&row, typed));
        assert!(said.failed, "{said:?}");
        assert!(said.text.contains("key_store: env is chosen"), "{said:?}");
        assert!(said.text.contains("from the next start"), "{said:?}");
        assert!(said.text.contains("$TAVILY_API_KEY"), "{said:?}");
        assert!(
            said.text.contains("Export TAVILY_API_KEY before"),
            "{said:?}"
        );
    }
    assert_eq!(
        store
            .get(&row.account)
            .unwrap()
            .map(|key| key.expose_secret().to_string()),
        Some(VALUE.to_string()),
        "nothing was written or forgotten"
    );

    book.keyring_chosen_off(false);
    assert!(!block(book.edit(&row, "tvly-another")).failed);
}

/// A plugin's key that the user has not allowed is read from nothing: the row
/// says so and offers `Use $VAR`, whatever lulu's environment holds, and the
/// call it gates is blocked all the same.
#[test]
fn a_plugins_key_under_env_waits_for_the_user_to_allow_it() {
    let row = env_rows(&SecretEnv::default(), &["TAVILY_API_KEY"]).remove(0);
    assert_eq!(
        row.state,
        KeyState::Missing,
        "an exported variable counts for nothing"
    );
    assert_eq!(
        row.source,
        EnvSource::NotAllowed("TAVILY_API_KEY".to_owned())
    );
    assert_eq!(row.variable(), None);
    assert_eq!(row.awaiting(), Some("TAVILY_API_KEY"));
    assert_eq!(row.use_label().as_deref(), Some("Use $TAVILY_API_KEY"));
    assert_eq!(
        row.state_words(),
        "Not read until you allow it: Use $TAVILY_API_KEY"
    );
    assert_eq!(
        row.value_text(),
        "key missing: Tavily API key (not read until you allow it: use $TAVILY_API_KEY)"
    );
    assert!(row.blocks_calls() && row.read_only() && !row.can_stop_using());
    assert!(row.stop_label().is_none());

    // Not asked to type, and told what to do in terminal words too.
    let book = KeyBook::inline(Arc::new(OffStore));
    let said = block(book.edit(&row, VALUE));
    assert!(
        said.failed && said.text.contains("until you allow it"),
        "{said:?}"
    );
    assert!(said.text.contains("Use $TAVILY_API_KEY"), "{said:?}");
    assert!(!said.text.contains(VALUE));
    assert!(set_in_terminal_words(&row).contains("Use $TAVILY_API_KEY"));
}

/// The action writes the identity mapping into the user's config; the row then
/// reads from the variable, and taking it back returns the row to waiting.
#[test]
fn using_a_variable_writes_the_mapping_and_stopping_takes_it_away() {
    let mut cfg = config::Config::default();
    let row = env_rows(&SecretEnv::of_config(&cfg), &[]).remove(0);
    row.allow(&mut cfg);
    assert_eq!(
        cfg.capability_config_value("mcp", "secret_env"),
        Some(&json!({"lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "TAVILY_API_KEY"}}))
    );
    assert!(row.allowed_words().contains("read from $TAVILY_API_KEY"));

    let row = env_rows(&SecretEnv::of_config(&cfg), &[]).remove(0);
    assert_eq!(
        row.state_words(),
        "From $TAVILY_API_KEY · not set — export it before starting lulu"
    );
    assert!(row.can_stop_using() && row.use_label().is_none());
    assert_eq!(
        row.stop_label().as_deref(),
        Some("Stop using $TAVILY_API_KEY")
    );
    row.stop_using(&mut cfg);
    assert_eq!(cfg.capability_config_value("mcp", "secret_env"), None);
    let row = env_rows(&SecretEnv::of_config(&cfg), &[]).remove(0);
    assert!(row.awaiting().is_some());
    assert!(row
        .stopped_words()
        .contains("not read until you allow it again"));
}

/// A server the user configured keeps the default: the variable of its own
/// name is read without any entry, and nothing is offered.
#[test]
fn a_users_own_server_under_env_reads_the_variable_of_its_name() {
    let book = KeyBook::inline(Arc::new(OffStore));
    let mine = ServerSecrets::of_config(
        "mine",
        &json!({"secrets": [{"env": "MINE_TOKEN", "label": "Mine"}]}),
    )
    .unwrap();
    let row = key_rows_in(
        std::slice::from_ref(&mine),
        &book,
        &SecretEnv::default(),
        &|v| v == "MINE_TOKEN",
    )
    .remove(0);
    assert_eq!(row.state, KeyState::Set);
    assert_eq!(row.state_words(), "From $MINE_TOKEN · set");
    assert!(row.use_label().is_none() && !row.can_stop_using());
    let row = key_rows_in(&[mine], &book, &SecretEnv::default(), &|_| false).remove(0);
    assert!(row.blocks_calls());
    assert_eq!(
        row.state_words(),
        "From $MINE_TOKEN · not set — export it before starting lulu"
    );
}
