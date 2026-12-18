//! A server's secret from the environment: names, mappings, scrubbing, and the words.

use serde_json::json;

use super::*;

fn map(value: &Value) -> SecretEnv {
    SecretEnv::from_value(value)
}

fn variable(env: &SecretEnv, server: &str, declared: &str) -> Result<String, String> {
    match env.source(server, declared) {
        EnvSource::Variable(variable) => Ok(variable),
        EnvSource::NotAllowed(variable) => Err(format!("not allowed: {variable}")),
        EnvSource::Unusable(why) => Err(why),
    }
}

/// A server the user configured reads the variable of its secret's own
/// name unless the map renames it; the part of the map of another server
/// or another variable changes nothing.
#[test]
fn a_users_server_reads_the_variable_of_its_own_name_unless_mapped() {
    let env = map(&json!({"mine": {"BRAVE_API_KEY": "WORK_BRAVE"}}));
    assert_eq!(
        variable(&env, "mine", "BRAVE_API_KEY").unwrap(),
        "WORK_BRAVE"
    );
    assert_eq!(variable(&env, "mine", "OTHER").unwrap(), "OTHER");
    assert_eq!(
        variable(&env, "yours", "BRAVE_API_KEY").unwrap(),
        "BRAVE_API_KEY"
    );
    assert_eq!(
        variable(&SecretEnv::default(), "mine", "BRAVE_API_KEY").unwrap(),
        "BRAVE_API_KEY"
    );
}

/// A plugin's server (`<plugin>/<server>`) reads nothing by default, not
/// even the variable of its secret's own name: the entry is the consent.
#[test]
fn a_plugins_server_reads_only_what_the_user_mapped() {
    let env = map(&json!({"p/s": {"BRAVE_API_KEY": "WORK_BRAVE", "SAME": "SAME"}}));
    assert_eq!(
        variable(&env, "p/s", "BRAVE_API_KEY").unwrap(),
        "WORK_BRAVE"
    );
    assert_eq!(variable(&env, "p/s", "SAME").unwrap(), "SAME");
    // Not mapped: awaits the user, naming the variable the action reads.
    assert_eq!(
        env.source("p/s", "ANTHROPIC_API_KEY"),
        EnvSource::NotAllowed("ANTHROPIC_API_KEY".to_owned())
    );
    // The mapping of another plugin's server is not this one's.
    assert_eq!(
        env.source("q/s", "SAME"),
        EnvSource::NotAllowed("SAME".to_owned())
    );
    assert_eq!(
        SecretEnv::default().source("p/s", "AWS_SECRET_ACCESS_KEY"),
        EnvSource::NotAllowed("AWS_SECRET_ACCESS_KEY".to_owned())
    );
    assert!(env.for_server("p/s").maps("SAME"));
    assert!(!env.for_server("p/s").maps("OTHER"));
    assert!(!env.for_server("q/s").maps("SAME"));
    assert!(is_plugin_server("p/s") && !is_plugin_server("mine"));
}

#[test]
fn a_mapping_that_cannot_be_used_reads_nothing_and_says_why() {
    for (bad, says) in [
        (json!("PATH"), "needs to run"),
        (json!("HOME"), "needs to run"),
        (json!("PLUGIN_ROOT"), "lulu sets it"),
        (json!("2KEY"), "variable name"),
        (json!("A-B"), "variable name"),
        (json!(""), "variable name"),
        (json!(7), "variable name"),
        (json!(true), "variable name"),
        (json!("x\u{1b}[31m"), "variable name"),
    ] {
        for server in ["p/s", "mine"] {
            let env = map(&json!({server: {"KEY": bad.clone()}}));
            let why = variable(&env, server, "KEY").unwrap_err();
            assert!(why.starts_with("secret_env maps KEY to"), "{bad}: {why}");
            assert!(why.contains(says), "{bad}: {why}");
            assert!(!why.contains('\u{1b}'), "{why:?}");
        }
    }
    // A name from a file is cut before it is shown.
    let long = "A".repeat(500) + "-";
    let why = variable(&map(&json!({"p/s": {"KEY": long}})), "p/s", "KEY").unwrap_err();
    assert!(why.len() < 200, "{why}");
    // A lower-case name in the person's own environment is fine.
    assert_eq!(
        variable(&map(&json!({"p/s": {"KEY": "work_key"}})), "p/s", "KEY").unwrap(),
        "work_key"
    );
}

/// An entry of a server that is not a mapping of names does not fall back
/// to the default for any of its secrets, a user's server included.
#[test]
fn an_entry_that_is_not_a_mapping_makes_each_secret_of_the_server_unusable() {
    for server in ["p/s", "mine"] {
        for entry in [json!("X"), json!(["A"]), json!(7), json!(null)] {
            let env = map(&json!({server: entry.clone()}));
            for declared in ["A", "B"] {
                let why = variable(&env, server, declared).unwrap_err();
                assert!(
                    why.contains("is not a mapping of variable names") && why.contains(declared),
                    "{server} {entry}: {why}"
                );
            }
            // Another server is not affected.
            assert!(variable(&env, "other", "A").is_ok() || is_plugin_server("other"));
        }
    }
    for value in [json!(null), json!("x"), json!([1])] {
        assert_eq!(map(&value), SecretEnv::default(), "{value}");
    }
}

#[test]
fn allowing_writes_the_identity_mapping_and_keeps_the_rest() {
    let mut cfg = config::Config::default();
    SecretEnv::allow(&mut cfg, "p/s", "KEY_A");
    SecretEnv::allow(&mut cfg, "p/s", "KEY_B");
    SecretEnv::allow(&mut cfg, "q/s", "KEY_A");
    assert_eq!(
        cfg.capability_config_value("mcp", "secret_env"),
        Some(&json!({"p/s": {"KEY_A": "KEY_A", "KEY_B": "KEY_B"}, "q/s": {"KEY_A": "KEY_A"}}))
    );
    let env = SecretEnv::of_config(&cfg);
    assert_eq!(variable(&env, "p/s", "KEY_A").unwrap(), "KEY_A");
    assert_eq!(variable(&env, "q/s", "KEY_A").unwrap(), "KEY_A");
    assert!(variable(&env, "q/s", "KEY_B").is_err());

    // Revoking takes one variable away, then the entry, then the map.
    SecretEnv::revoke(&mut cfg, "p/s", "KEY_A");
    assert_eq!(
        cfg.capability_config_value("mcp", "secret_env"),
        Some(&json!({"p/s": {"KEY_B": "KEY_B"}, "q/s": {"KEY_A": "KEY_A"}}))
    );
    SecretEnv::revoke(&mut cfg, "p/s", "KEY_B");
    SecretEnv::revoke(&mut cfg, "q/s", "KEY_A");
    assert_eq!(cfg.capability_config_value("mcp", "secret_env"), None);
    // Revoking what is not there changes nothing.
    SecretEnv::revoke(&mut cfg, "q/s", "KEY_A");
    assert_eq!(cfg.capability_config_value("mcp", "secret_env"), None);

    // An entry that is not a mapping is replaced by one that is.
    let mut broken = config::Config::default();
    broken.set_capability_config_value("mcp", "secret_env", json!({"p/s": "oops"}));
    SecretEnv::allow(&mut broken, "p/s", "KEY_A");
    assert_eq!(
        broken.capability_config_value("mcp", "secret_env"),
        Some(&json!({"p/s": {"KEY_A": "KEY_A"}}))
    );
}

/// Every variable a server can be made to read (a mapping that can be used)
/// is one the shell and the hooks of other plugins are kept from
/// (`Config::secret_env_vars`): the two read the same map, and the one
/// that scrubs takes at least what the one that reads takes.
#[test]
fn what_can_be_read_is_scrubbed_from_commands() {
    let map_json = json!({
        "p/s": {"A": "ONE", "B": "two_lower", "C": "PATH", "D": "9X", "E": "PLUGIN_ROOT"},
        "mine": {"A": "THREE", "F": ""},
        "bad": "oops",
    });
    let mut cfg = config::Config::default();
    cfg.set_capability_config_value("mcp", "secret_env", map_json.clone());
    cfg.set_keys_in_force(config::KeysInForce::Env { by_variable: false });
    let scrubbed = cfg.secret_env_vars();
    let env = map(&map_json);
    for server in ["p/s", "mine", "bad"] {
        for declared in ["A", "B", "C", "D", "E", "F", "G"] {
            if let EnvSource::Variable(read) = env.source(server, declared) {
                if env.for_server(server).maps(declared) {
                    assert!(
                        scrubbed.contains(&read),
                        "{server} {declared} reads {read}, which is not scrubbed: {scrubbed:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_words_say_where_the_key_comes_from_and_what_to_do() {
    assert_eq!(
        from_env_words("BRAVE_API_KEY", EnvStanding::Set),
        "From $BRAVE_API_KEY · set"
    );
    assert_eq!(
        from_env_words("BRAVE_API_KEY", EnvStanding::Missing),
        "From $BRAVE_API_KEY · not set — export it before starting lulu"
    );
    assert_eq!(
        from_env_words("BRAVE_API_KEY", EnvStanding::MissingOptional),
        "From $BRAVE_API_KEY · not set (optional)"
    );
    assert_eq!(
        not_allowed_words("BRAVE_API_KEY"),
        "Not read until you allow it: Use $BRAVE_API_KEY"
    );
    assert_eq!(
        export_words(&["A".to_owned()]),
        "export A before you start lulu (it is read once, when the server starts)"
    );
    assert!(
        export_words(&["A".to_owned(), "B".to_owned(), "C".to_owned()])
            .starts_with("export A, B and C before")
    );
    let allow = allow_words(&["A".to_owned()]);
    assert!(
        allow.starts_with("A is not read until you allow it: choose Use $A"),
        "{allow}"
    );
    assert!(allow_words(&["A".to_owned(), "B".to_owned()]).starts_with("A and B are not read"));
}
