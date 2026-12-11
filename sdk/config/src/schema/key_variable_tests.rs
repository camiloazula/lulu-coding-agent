//! `api_key_env`: a provider's key read from an environment variable. Variables
//! are read through a map (`key_source_in`), never the process's environment.

use std::cell::RefCell;
use std::collections::HashMap;

use model::{BackendProtocol, ProviderName};
use secrecy::ExposeSecret;

use super::*;

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

/// A config with `Groq` (and `api_key_env` as given) and the held key, if any.
fn groq(api_key_env: Option<&str>, held: Option<&str>) -> Config {
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.example/v1".to_string()),
            api_key_env: api_key_env.map(str::to_string),
            ..ProviderConfig::default()
        },
    );
    if let Some(held) = held {
        cfg.set_resolved_key(&name("Groq"), Some(held.to_string().into()));
    }
    cfg
}

fn source(cfg: &Config, provider: &str, env: &[(&str, &str)]) -> Option<String> {
    let vars: HashMap<&str, &str> = env.iter().copied().collect();
    cfg.key_source_in(&name(provider), &|var| {
        vars.get(var).map(|value| (*value).to_string())
    })
    .map(|key| key.expose_secret().to_string())
}

#[test]
fn a_variable_name_is_letters_digits_and_underscores() {
    for valid in [
        "GROQ_KEY",
        "_x",
        "a",
        "Key2",
        "A_B_C_9",
        "PATHS",
        "HOMEDIR",
        "LANGUAGE_KEY",
    ] {
        assert!(is_key_variable_name(valid), "{valid}");
    }
    for invalid in [
        "",
        "2KEY",
        "GROQ KEY",
        "GROQ-KEY",
        "KEY=1",
        "KEY\n",
        " KEY",
        "KÉY",
        "\u{1b}]0;x\u{7}",
        "$KEY",
        // A variable every process needs is never a key variable.
        "PATH",
        "path",
        "HOME",
        "SHELL",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "PWD",
        "TERM",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "SSH_AUTH_SOCK",
    ] {
        assert!(!is_key_variable_name(invalid), "{invalid:?}");
    }
}

/// A set, non-empty variable wins over the held (keyring) key; an unset or
/// empty one falls back to it; with neither there is no key.
#[test]
fn a_set_variable_wins_over_the_keyring_and_an_unset_one_falls_back() {
    let cfg = groq(Some("GROQ_KEY"), Some("from-keyring"));
    assert_eq!(
        source(&cfg, "Groq", &[("GROQ_KEY", "from-env")]).as_deref(),
        Some("from-env")
    );
    assert_eq!(
        source(&cfg, "Groq", &[]).as_deref(),
        Some("from-keyring"),
        "unset falls back"
    );
    assert_eq!(
        source(&cfg, "Groq", &[("GROQ_KEY", "")]).as_deref(),
        Some("from-keyring"),
        "an empty variable is unset"
    );
    assert_eq!(
        source(&groq(Some("GROQ_KEY"), None), "Groq", &[("GROQ_KEY", "e")]).as_deref(),
        Some("e"),
        "a custom provider runs on the variable alone"
    );
    assert_eq!(source(&groq(Some("GROQ_KEY"), None), "Groq", &[]), None);
    // Without `api_key_env` no variable is read for a custom provider.
    assert_eq!(
        source(
            &groq(None, None),
            "Groq",
            &[("GROQ_KEY", "e"), ("OPENAI_API_KEY", "o")]
        ),
        None
    );
}

/// A name that is no variable name is never read (and never panics); the
/// provider is listed for the notice. The held key still serves.
#[test]
fn an_invalid_variable_name_is_ignored() {
    let cfg = groq(Some("GROQ KEY"), Some("held"));
    let asked = RefCell::new(Vec::new());
    let key = cfg.key_source_in(&name("Groq"), &|var| {
        asked.borrow_mut().push(var.to_string());
        Some("from-env".to_string())
    });
    assert_eq!(key.unwrap().expose_secret(), "held");
    assert!(asked.borrow().is_empty(), "{:?}", asked.borrow());
    assert_eq!(cfg.key_variable(&name("Groq")), None);
    assert_eq!(cfg.invalid_key_variables(), [&name("Groq")]);
    assert!(groq(Some("GROQ_KEY"), None)
        .invalid_key_variables()
        .is_empty());
}

/// The legacy names: the variable named wins over the held key, which wins over
/// their own variable; the own variable still serves when the name is unset.
#[test]
fn a_legacy_name_keeps_its_own_variable_behind_the_named_one() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        ProviderConfig {
            api_key_env: Some("MY_KEY".to_string()),
            ..ProviderConfig::default()
        },
    );
    let env = [("MY_KEY", "named"), ("OPENAI_API_KEY", "own")];
    assert_eq!(source(&cfg, "openai", &env).as_deref(), Some("named"));
    assert_eq!(
        source(&cfg, "openai", &[("OPENAI_API_KEY", "own")]).as_deref(),
        Some("own")
    );
    cfg.set_resolved_key(&ProviderName::openai(), Some("held".to_string().into()));
    assert_eq!(source(&cfg, "openai", &env).as_deref(), Some("named"));
    assert_eq!(
        source(&cfg, "openai", &[("OPENAI_API_KEY", "own")]).as_deref(),
        Some("held")
    );
}

/// What `/status` and `/provider` say: the variable's name while its value is
/// the key, nothing when it is unset, empty, invalid or withheld.
#[test]
fn the_key_is_said_to_come_from_the_variable_only_while_it_does() {
    let cfg = groq(Some("GROQ_KEY"), Some("held"));
    let from = |cfg: &Config, env: &[(&str, &str)]| {
        let vars: HashMap<&str, &str> = env.iter().copied().collect();
        cfg.key_from_variable_in(&name("Groq"), &|var| {
            vars.get(var).map(|value| (*value).to_string())
        })
        .map(str::to_string)
    };
    assert_eq!(
        from(&cfg, &[("GROQ_KEY", "v")]).as_deref(),
        Some("GROQ_KEY")
    );
    assert_eq!(from(&cfg, &[]), None);
    assert_eq!(from(&cfg, &[("GROQ_KEY", "")]), None);
    assert_eq!(
        from(&groq(Some("BAD NAME"), None), &[("BAD NAME", "v")]),
        None
    );
    let mut withheld = groq(Some("GROQ_KEY"), None);
    withheld
        .providers
        .get_mut(&name("Groq"))
        .unwrap()
        .key_withheld = Some(WithheldKey {
        file: "p".into(),
        changed: vec!["api_key_env"],
        had_key: false,
    });
    assert_eq!(from(&withheld, &[("GROQ_KEY", "v")]), None);
}

/// The variables scrubbed from a child process: the static list and the name each
/// provider's `api_key_env` gives in the user's own config, usable names only,
/// each once. A project's request is NOT scrubbed (lulu never reads it, and a
/// repository naming `PATH` must not strip it from the shell tool).
#[test]
fn every_named_key_variable_is_scrubbed_from_children() {
    let mut cfg = groq(Some("GROQ_KEY"), None);
    cfg.providers.insert(
        name("Other"),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            api_key_env: Some("GROQ_KEY".to_string()),
            project_api_key_env: Some(ProjectKeyVariable {
                name: "PROJECT_ASKED".to_string(),
                file: None,
            }),
            ..ProviderConfig::default()
        },
    );
    cfg.providers.insert(
        name("Bad"),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            api_key_env: Some("not a name".to_string()),
            ..ProviderConfig::default()
        },
    );
    let vars = cfg.secret_env_vars();
    for fixed in SECRET_ENV_VARS {
        assert!(vars.iter().any(|var| var == fixed), "{fixed}");
    }
    assert!(vars.iter().any(|var| var == "GROQ_KEY"));
    assert!(
        !vars.iter().any(|var| var == "PROJECT_ASKED"),
        "a project's variable is never scrubbed"
    );
    assert!(!vars.iter().any(|var| var == "not a name"));
    assert_eq!(vars.iter().filter(|var| *var == "GROQ_KEY").count(), 1);
    assert_eq!(
        Config::default().secret_env_vars().len(),
        SECRET_ENV_VARS.len()
    );
}

/// The NAME is config and is saved; the value is never in a `Config`, so no
/// save can write it, and a project's asked-for name is never saved.
#[test]
fn the_name_is_saved_and_the_value_never() {
    let mut cfg = groq(Some("GROQ_KEY"), Some("sk-held-canary"));
    cfg.providers
        .get_mut(&name("Groq"))
        .unwrap()
        .project_api_key_env = Some(ProjectKeyVariable {
        name: "PROJECT_ASKED".to_string(),
        file: None,
    });
    let path = crate::loader::unique_path_for_tests();
    crate::save_config_to_path(&path, &cfg).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert!(written.contains("api_key_env: GROQ_KEY"), "{written}");
    assert!(!written.contains("sk-held-canary"), "{written}");
    assert!(!written.contains("PROJECT_ASKED"), "{written}");
    let back: Config = serde_yaml::from_str(&written).unwrap();
    assert_eq!(back.key_variable(&name("Groq")), Some("GROQ_KEY"));
}

/// With no keyring, the note names the variable to set: the one `api_key_env`
/// names, or else a custom provider's note says how to get a key source.
#[test]
fn the_no_keyring_note_names_the_variable() {
    let note = groq(Some("GROQ_KEY"), None).keyring_unavailable_note(&name("Groq"));
    assert!(note.contains("Set GROQ_KEY in the environment"), "{note}");
    let note = groq(None, None).keyring_unavailable_note(&name("Groq"));
    assert!(note.contains("api_key_env"), "{note}");
    assert!(note.contains("Groq"), "{note}");
}

/// A user-typed system variable is no key variable: not read as a key, listed for
/// the notice, and never added to what the shell tool strips from its children.
#[test]
fn a_system_variable_is_never_a_key_variable_nor_scrubbed() {
    let cfg = groq(Some("PATH"), Some("held"));
    assert_eq!(cfg.key_variable(&name("Groq")), None);
    assert_eq!(cfg.invalid_key_variables(), [&name("Groq")]);
    let key = cfg.key_source_in(&name("Groq"), &|var| {
        assert_ne!(var, "PATH", "PATH was read as a key");
        None
    });
    assert_eq!(key.unwrap().expose_secret(), "held");
    assert!(!cfg.secret_env_vars().iter().any(|var| var == "PATH"));
}

/// Where the keyring is off by choice, the variables a server's secrets are
/// read from hold credentials lulu hands on: the user's mapped ones and the
/// ones a server they configured declares, scrubbed from a command the model
/// runs. Where the keyring is used they are nothing of lulu's.
#[test]
fn the_variables_a_servers_secrets_are_read_from_are_scrubbed_under_env_only() {
    let mut cfg = Config::default();
    cfg.set_capability_config_value(
        "mcp",
        "secret_env",
        serde_json::json!({"p/s": {"KEY": "WORK_KEY", "BAD": "PATH", "WORSE": 7}}),
    );
    cfg.set_capability_config_value(
        "mcp",
        "servers",
        serde_json::json!({"mine": {"secrets": [{"env": "MINE_TOKEN", "label": "Mine"}, {"env": "HOME", "label": "No"}]}}),
    );
    let scrubbed = |cfg: &Config| {
        let vars = cfg.secret_env_vars();
        ["WORK_KEY", "MINE_TOKEN", "PATH", "HOME"].map(|name| vars.iter().any(|var| var == name))
    };
    assert_eq!(scrubbed(&cfg), [false; 4], "no mark says where keys are");
    cfg.set_keys_in_force(KeysInForce::Keyring);
    assert_eq!(scrubbed(&cfg), [false; 4]);
    for in_force in [KeysInForce::Env { by_variable: false }, KeysInForce::Memory] {
        cfg.set_keys_in_force(in_force);
        assert_eq!(scrubbed(&cfg), [true, true, false, false], "{in_force:?}");
    }
    // A stand-in for a machine with no keyring is no choice of the person's.
    cfg.set_keys_in_force(KeysInForce::Env { by_variable: true });
    assert_eq!(scrubbed(&cfg), [false; 4]);
}

/// The variables an HTTP server the user configured takes its bearer token and
/// headers from are credentials lulu hands on too: scrubbed under env, and a
/// system variable among them never.
#[test]
fn the_variables_an_http_server_takes_its_credentials_from_are_scrubbed_under_env() {
    let mut cfg = Config::default();
    cfg.set_capability_config_value(
        "mcp",
        "servers",
        serde_json::json!({"gateway": {
            "transport": "http",
            "url": "https://gateway.example.test/mcp",
            "bearer_token_env": "GATEWAY_TOKEN",
            "headers_from": {"X-Org-Key": "ORG_KEY", "X-Home": "HOME", "X-Bad": 7},
        }}),
    );
    let scrubbed = |cfg: &Config| {
        let vars = cfg.secret_env_vars();
        ["GATEWAY_TOKEN", "ORG_KEY", "HOME"].map(|name| vars.iter().any(|var| var == name))
    };
    cfg.set_keys_in_force(KeysInForce::Keyring);
    assert_eq!(scrubbed(&cfg), [false; 3]);
    cfg.set_keys_in_force(KeysInForce::Env { by_variable: false });
    assert_eq!(scrubbed(&cfg), [true, true, false]);
}
