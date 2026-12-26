//! What of lulu's environment a `bash` child is handed: the keys, the
//! servers' variables and the names that read as secrets.

use super::*;

// The shell child must not see lulu's credentials: a model-run `env` would
// otherwise print every provider/search key into the transcript. Ordinary
// variables still pass through.
#[tokio::test]
async fn bash_child_does_not_inherit_secret_env_vars() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    // Values set in this process only for the duration of the call; no other
    // test in this crate reads these variables.
    let leaked = "lulu-leak-canary-3f9a";
    for variable in config::SECRET_ENV_VARS {
        std::env::set_var(variable, leaked);
    }
    std::env::set_var("LULU_PLAIN_VAR", "visible");
    let out = inner
        .bash(&ctx, "env", Duration::from_secs(30))
        .await
        .unwrap();
    for variable in config::SECRET_ENV_VARS {
        std::env::remove_var(variable);
    }
    std::env::remove_var("LULU_PLAIN_VAR");
    assert_eq!(out.exit_code, 0);
    assert!(
        out.stdout.contains("LULU_PLAIN_VAR=visible"),
        "ordinary variables pass through:\n{}",
        out.stdout
    );
    assert!(
        !out.stdout.contains(leaked),
        "a secret variable reached the child:\n{}",
        out.stdout
    );
    for variable in config::SECRET_ENV_VARS {
        assert!(
            !out.stdout.contains(&format!("{variable}=")),
            "{variable} reached the child"
        );
    }
}

// Where the keyring is off by choice a variable the user allowed a plugin's
// server to read (`secret_env`), and one an HTTP server of theirs takes its
// token from, hold credentials lulu hands on: a model-run `env` must not print
// them. A variable nothing reads stays, and with the keyring in force so
// does every one of them.
#[tokio::test]
async fn bash_child_does_not_inherit_the_variables_a_server_is_read_from() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    // Names that do not read as secrets, so only the config's list can take
    // them.
    let (allowed, token, plain) = (
        "LULU_IOTEST_ALLOWED_SOURCE",
        "LULU_IOTEST_GATEWAY_BEARER",
        "LULU_IOTEST_NOT_READ_BY_ANY_SERVER",
    );
    let mut cfg = config::Config::default();
    capabilities_core::SecretEnv::allow(&mut cfg, "some-plugin/server", allowed);
    cfg.set_capability_config_value(
        "mcp",
        "servers",
        serde_json::json!({"gateway": {
            "transport": "http",
            "url": "https://gateway.example.test/mcp",
            "bearer_token_env": token,
        }}),
    );
    // Names only this test reads, set for the one call.
    for variable in [allowed, token, plain] {
        std::env::set_var(variable, "lulu-leak-canary-7b21");
    }
    let mut seen = Vec::new();
    for in_force in [
        config::KeysInForce::Keyring,
        config::KeysInForce::Env { by_variable: false },
    ] {
        cfg.set_keys_in_force(in_force);
        inner.set_secret_env(cfg.secret_env_vars());
        let out = inner
            .bash(&ctx, "env", Duration::from_secs(30))
            .await
            .unwrap();
        seen.push([allowed, token, plain].map(|name| out.stdout.contains(&format!("{name}="))));
    }
    for variable in [allowed, token, plain] {
        std::env::remove_var(variable);
    }
    assert_eq!(seen[0], [true, true, true], "the keyring is in force");
    assert_eq!(seen[1], [false, false, true], "under env");
}

// Credential hiding needs no sandbox: with none, a variable whose name reads
// as a secret is still kept from the command, until the user turns hiding off.
#[tokio::test]
async fn bash_with_no_sandbox_does_not_see_secret_variables_until_hiding_is_off() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let ctx = CapabilityContext::detached();
    // Names only this test reads, set for the two calls.
    let secrets = [
        "LULU_IOTEST_DATABASE_URL",
        "LULU_IOTEST_SECRET_KEY",
        "lulu_iotest_db_password",
    ];
    let plain = "LULU_IOTEST_ORDINARY";
    for variable in secrets.into_iter().chain([plain]) {
        std::env::set_var(variable, "lulu-leak-canary-5c02");
    }
    let mut seen = Vec::new();
    for hiding in [true, false] {
        inner.set_sandbox(crate::sandbox::Settings {
            secrets: hiding,
            ..crate::sandbox::Settings::default()
        });
        let out = inner
            .bash(&ctx, "env", Duration::from_secs(30))
            .await
            .unwrap();
        let prints = |name: &str| out.stdout.contains(&format!("{name}="));
        seen.push((secrets.map(prints), prints(plain)));
    }
    for variable in secrets.into_iter().chain([plain]) {
        std::env::remove_var(variable);
    }
    assert_eq!(seen, [([false; 3], true), ([true; 3], true)]);
}

/// The variables `inner` keeps from a command under `settings`, out of the
/// `inherited` ones and its own fixed lists.
fn hidden_from_a_command(
    inner: &Inner,
    inherited: &[&str],
    settings: &crate::sandbox::Settings,
) -> Vec<String> {
    let mut command = unrun_command();
    let inherited = inherited.iter().map(OsString::from);
    inner.hide_credentials(&mut command, inherited, settings);
    removed_variables(&command)
}

// `bash_pass_env` lets through the names it lists and no others, and never a
// provider's key, however it is listed.
#[test]
fn a_passed_variable_reaches_the_command_and_a_providers_key_never_does() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    inner.set_secret_env(vec!["GROQ_KEY".to_string(), "WORK_TOKEN".to_string()]);
    let inherited = [
        "DATABASE_URL",
        "PGPASSWORD",
        "STRIPE_SECRET_KEY",
        "db_password",
        "EDITOR",
    ];
    let hidden = hidden_from_a_command(&inner, &inherited, &inner.sandbox());
    for name in &inherited[..4] {
        assert!(hidden.contains(&(*name).to_string()), "{name}: {hidden:?}");
    }
    assert!(!hidden.contains(&"EDITOR".to_string()), "{hidden:?}");

    let passing = crate::sandbox::Settings {
        pass_env: [
            "database_url",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GROQ_KEY",
            "WORK_TOKEN",
        ]
        .map(str::to_string)
        .to_vec(),
        ..inner.sandbox()
    };
    let hidden = hidden_from_a_command(&inner, &inherited, &passing);
    assert!(!hidden.contains(&"DATABASE_URL".to_string()), "{hidden:?}");
    for name in ["PGPASSWORD", "STRIPE_SECRET_KEY", "db_password"] {
        assert!(hidden.contains(&name.to_string()), "{name}: {hidden:?}");
    }
    for name in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GROQ_KEY",
        "WORK_TOKEN",
    ] {
        assert!(hidden.contains(&name.to_string()), "{name}: {hidden:?}");
    }
}

/// A command that is never run: its environment is what is looked at.
fn unrun_command() -> tokio::process::Command {
    tokio::process::Command::new(capabilities_core::shell_program().expect("a shell"))
}

/// The variables a command's environment removes (`env_remove`), by name.
fn removed_variables(command: &tokio::process::Command) -> Vec<String> {
    command
        .as_std()
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}

// The variable a provider's `api_key_env` names is a credential too: once the
// capability is configured, no `bash` child inherits it, and the static list
// is still scrubbed. Before any config only the static list is. (The command's
// environment is inspected, not the process's: no variable is set here.)
#[test]
fn bash_also_scrubs_the_variables_providers_name() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let mut command = unrun_command();
    inner.scrub_secrets(&mut command);
    assert!(!removed_variables(&command).contains(&"GROQ_KEY".to_string()));

    let mut cfg = config::Config::default();
    cfg.providers.insert(
        config::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(config::BackendProtocol::OpenAi),
            api_key_env: Some("GROQ_KEY".to_string()),
            ..Default::default()
        },
    );
    inner.set_secret_env(cfg.secret_env_vars());
    let mut command = unrun_command();
    inner.scrub_secrets(&mut command);
    let removed = removed_variables(&command);
    assert!(removed.contains(&"GROQ_KEY".to_string()), "{removed:?}");
    for variable in config::SECRET_ENV_VARS {
        assert!(removed.contains(&(*variable).to_string()), "{variable}");
    }
}

// `Capability::configure` is what hands the capability the config's names, so a
// config-driven rebuild keeps them current.
#[test]
fn configure_takes_the_names_from_the_config() {
    use capabilities_core::Capability;
    let (root, _g) = temp_workspace();
    let io = crate::LocalIo::with_workspace(vec![root])
        .unwrap()
        .without_sandbox();
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        config::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(config::BackendProtocol::OpenAi),
            api_key_env: Some("GROQ_KEY".to_string()),
            ..Default::default()
        },
    );
    io.configure(&cfg);
    let mut command = unrun_command();
    io.inner.scrub_secrets(&mut command);
    assert!(removed_variables(&command).contains(&"GROQ_KEY".to_string()));
    // A later config that no longer names it stops scrubbing it.
    io.configure(&config::Config::default());
    let mut command = unrun_command();
    io.inner.scrub_secrets(&mut command);
    assert!(!removed_variables(&command).contains(&"GROQ_KEY".to_string()));
}

// A repository's `api_key_env: PATH` (or a user typing one) must never strip a
// process-essential variable from the shell tool's children: without PATH a shell
// falls back to a default that can end in `.`, the repo root, so the repo's own
// `./rg` would run in place of the real one.
#[test]
fn a_project_naming_path_leaves_it_in_the_childs_environment() {
    let (root, _g) = temp_workspace();
    let inner = inner_at(root);
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        config::ProviderName::new("Mine").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(config::BackendProtocol::OpenAi),
            // What the user's own file says (invalid: a system variable) ...
            api_key_env: Some("PATH".to_string()),
            // ... and what a project asked for (never honoured).
            project_api_key_env: Some(config::schema::ProjectKeyVariable {
                name: "HOME".to_string(),
                file: None,
            }),
            ..Default::default()
        },
    );
    inner.set_secret_env(cfg.secret_env_vars());
    let mut command = unrun_command();
    inner.scrub_secrets(&mut command);
    let removed = removed_variables(&command);
    for kept in ["PATH", "HOME"] {
        assert!(!removed.contains(&kept.to_string()), "{kept}: {removed:?}");
    }
}
