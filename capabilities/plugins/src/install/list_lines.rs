//! `lulu plugin list`: each plugin found, its hooks and its secrets.

use std::path::PathBuf;

use config::Config;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::ops;
use crate::plugin::Found;
use crate::sheet;
use crate::trust::hash_pinned;

/// The plugins found, one block each: what `/status` says of the plugin,
/// each hook with its last check, and each secret its `secrets` stanza
/// declares, as `store` keeps it (`key set`, `key missing`, `no key
/// (optional)`) with the account `lulu keys set` takes, or, where the keyring is
/// off by choice, the variable of lulu's environment it is read from. Never a
/// value. With no store every secret is missing. Reading the store may block (a
/// keyring).
#[must_use]
pub fn list_lines(
    cfg: &Config,
    workspace_dirs: &[PathBuf],
    store: Option<&dyn config::credentials::CredentialStore>,
) -> Vec<String> {
    let mut found = discover(&Roots::lulu(workspace_dirs));
    hash_pinned(&mut found, &cfg.plugins_trusted_pins());
    if found.is_empty() {
        return vec!["No plugins found.".to_owned()];
    }
    let rows = crate::status::status_rows(
        &found,
        &cfg.plugins_off(),
        &cfg.plugins_trusted_pins(),
        &capabilities_core::CanonicalTool::switched_off_in(cfg),
    );
    let entries = sheet::entries(cfg, workspace_dirs);
    let mut lines = Vec::new();
    for (entry, row) in found.iter().zip(rows) {
        lines.push(format!("{}: {}", row.field, row.value));
        if let Some(listed) = sheet::find(&entries, &entry.name) {
            lines.push(format!("  from: {}", listed.from_words()));
            for line in listed.hook_lines() {
                lines.push(format!("  {line}"));
            }
        }
        if let Some(plugin) = entry.plugin() {
            lines.extend(key_lines(cfg, plugin, store));
        }
    }
    lines
}

/// One line per secret `plugin` declares: its state in `store` and its
/// account. Where the store is the OS keyring left off by the person's choice
/// (`key_store: env`) the secret is read from lulu's environment: the line says
/// from which variable (the one of its own name, or the user's `secret_env`
/// mapping in `cfg`) and whether it is set there.
fn key_lines(
    cfg: &Config,
    plugin: &crate::plugin::Plugin,
    store: Option<&dyn config::credentials::CredentialStore>,
) -> Vec<String> {
    let from_environment = store.is_some_and(|store| store.off_because().is_some());
    let env = capabilities_core::SecretEnv::of_config(cfg);
    plugin
        .hooks
        .secrets
        .iter()
        .map(|declared| {
            let server = format!("{}/{}", plugin.name, declared.server);
            let secret = declared.secret();
            if from_environment {
                let source = env.source_of(&server, &secret);
                let set = source.variable().is_some_and(|variable| {
                    std::env::var_os(variable).is_some_and(|value| !value.is_empty())
                });
                return format!("  {}", secret.env_note(&source, set));
            }
            let account = secret.account(&server);
            let kept = store.is_some_and(|store| {
                store.get(&account).ok().flatten().is_some_and(|value| {
                    !config::credentials::ExposeSecret::expose_secret(&value).is_empty()
                })
            });
            format!("  {} ({account})", secret.note(kept))
        })
        .collect()
}

/// The plugin named `name` among `found`, hashed for its pin, for a command
/// that acts on one plugin.
#[must_use]
pub fn find_plugin(cfg: &Config, roots: &Roots, name: &str) -> Option<Found> {
    let mut found = discover(roots);
    hash_pinned(&mut found, &cfg.plugins_trusted_pins());
    ops::find(&found, name).cloned()
}
