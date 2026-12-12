//! Providers tab tests of the API key variable: its row, its checks, and where the list names it.

use super::*;

// --- The API key variable ----------------------------------------------------

/// The row sits under the API key row, is plain text (not a secret), and
/// saving a name writes the NAME to the file (never a value) and the list's
/// provider keeps working; clearing it removes the setting again.
#[test]
fn the_api_key_variable_row_saves_a_name_and_clears_it() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    let ids: Vec<String> = setup.ids();
    let at = |id: &str| ids.iter().position(|row| row == id).unwrap();
    assert_eq!(at("api-key-env"), at("api-key") + 1, "{ids:?}");
    let row = setup.row("api-key-env");
    assert_eq!(row.label, "API key variable");
    assert!(!row.secret, "a variable name is not a secret");
    assert_eq!(
        row.kind,
        RowKind::Value {
            value: None,
            unset: "not set".to_string()
        }
    );

    let action = setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
    assert_eq!(
        setup.row("api-key-env").kind,
        RowKind::Value {
            value: Some("LULU_TEST_KEY_NEVER_SET".to_string()),
            unset: "not set".to_string()
        }
    );
    let saved = setup.on_disk();
    assert_eq!(
        saved.providers[&name("Local Ollama")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_KEY_NEVER_SET")
    );
    let text = std::fs::read_to_string(&setup.path).unwrap();
    assert!(
        text.contains("api_key_env: LULU_TEST_KEY_NEVER_SET"),
        "{text}"
    );
    assert!(
        !text.contains("sk-groq") && !text.contains("api_key:"),
        "{text}"
    );

    setup.edit("api-key-env", "");
    assert_eq!(
        setup.on_disk().providers[&name("Local Ollama")].api_key_env,
        None
    );
    assert_eq!(
        setup.row("api-key-env").kind,
        RowKind::Value {
            value: None,
            unset: "not set".to_string()
        }
    );
}

/// A name that is no environment variable name is refused where it is typed,
/// and nothing is saved.
#[test]
fn an_invalid_variable_name_is_refused_in_the_form() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    for bad in [
        "2KEY", "GROQ KEY", "KEY=1", "A-B", "$X", "PATH", "HOME", "LC_ALL",
    ] {
        let PanelAction::Message(text) = setup.edit("api-key-env", bad) else {
            panic!("a message for {bad}");
        };
        assert!(
            text.contains("letters, digits and `_`, not starting with a digit"),
            "{text}"
        );
    }
    assert_eq!(setup.on_disk().providers[&name("Groq")].api_key_env, None);
}

/// A new provider takes the variable with the rest of the form, and `Create
/// provider` writes it; a bad name from a hand-edited file shows as ignored and
/// carries no terminal control.
#[test]
fn a_new_provider_takes_the_variable_and_a_bad_stored_one_shows_as_ignored() {
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Fast");
    setup.edit("base-url", "http://localhost:8080/v1");
    setup.edit("api-key-env", "LULU_TEST_FAST_KEY_NEVER_SET");
    setup.focus("create");
    setup.press(KeyCode::Enter);
    assert_eq!(
        setup.on_disk().providers[&name("Fast")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_FAST_KEY_NEVER_SET")
    );

    let mut hostile = config(None);
    hostile
        .providers
        .get_mut(&name("Groq"))
        .unwrap()
        .api_key_env = Some("\u{1b}]0;PWNED\u{7}".to_string());
    let mut setup = Setup::new(hostile);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let row = setup.row("api-key-env");
    assert!(row.failed, "an invalid name is drawn as a failure");
    assert!(row.detail.contains("it is ignored"), "{}", row.detail);
    let RowKind::Value { value, .. } = &row.kind else {
        panic!("a value row");
    };
    assert!(
        value
            .as_deref()
            .is_some_and(|text| text.chars().all(|ch| !crate::sanitize::is_hostile(ch))),
        "{value:?}"
    );
}

/// The Providers list says `API key from $NAME` while a variable is the key.
#[test]
fn the_list_names_the_variable_a_key_comes_from() {
    let cfg = config(None);
    let mut summaries = provider_summaries(&cfg);
    let groq = summaries
        .iter_mut()
        .find(|summary| summary.name == name("Groq"))
        .unwrap();
    groq.key = ProviderKey::FromVariable;
    groq.key_variable = Some("GROQ_KEY".to_string());
    let rows = rows_from(summaries, &cfg);
    assert_eq!(
        rows[0].kind,
        RowKind::Link {
            value: "API key from $GROQ_KEY".to_string()
        }
    );
    assert!(!rows[0].quiet && !rows[0].failed, "a key is in use: plain");
}

/// While a set variable is the key in use, the API key row says so instead of
/// `•••• set`: `from $NAME`, or `overridden by $NAME` when a saved key sits
/// beside it. The row stays a secret field and never shows a value.
#[test]
fn the_key_row_says_when_a_variable_is_the_key_in_use() {
    let from = form::variable_key_row("GROQ_KEY", false);
    assert_eq!(
        from.kind,
        RowKind::Value {
            value: Some("from $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    assert!(from.secret);
    let over = form::variable_key_row("GROQ_KEY", true);
    assert_eq!(
        over.kind,
        RowKind::Value {
            value: Some("overridden by $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    assert!(
        over.detail.contains("a key saved here is kept")
            || over.detail.contains("A key saved here is kept")
    );
}

/// The `rows()` wiring of the API key row to a variable that IS set, through
/// the form's own environment reader (no process variable is touched): the row
/// says `from $NAME`, `overridden by $NAME` beside a held key, and plain
/// `not set` when the variable is not set.
#[test]
fn the_form_shows_a_set_variable_as_the_key_in_use() {
    let mut cfg = config(None);
    cfg.set_resolved_key(&name("Groq"), None);
    cfg.providers.get_mut(&name("Groq")).unwrap().api_key_env = Some("GROQ_KEY".to_string());
    let set = |var: &str| (var == "GROQ_KEY").then(|| "sk-from-the-variable".to_string());
    let unset = |_: &str| None;
    let key_kind = |cfg: &Config, env: agent::provider_form::EnvReader| {
        form::rows_for_in(&name("Groq"), cfg, env)
            .into_iter()
            .find(|row| row.id == "api-key")
            .unwrap()
            .kind
    };

    assert_eq!(
        key_kind(&cfg, &set),
        RowKind::Value {
            value: Some("from $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    cfg.set_resolved_key(&name("Groq"), Some("sk-groq".to_string().into()));
    assert_eq!(
        key_kind(&cfg, &set),
        RowKind::Value {
            value: Some("overridden by $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    // The variable is not set: the held key is the one in use.
    assert_eq!(
        key_kind(&cfg, &unset),
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        }
    );
}
