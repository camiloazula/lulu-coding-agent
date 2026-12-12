//! The provider keys a session starts with, and the notices of what its config cannot set.

use crate::args::{Cli, Command};
use crate::shutdown::{hard_exit, run_headless_until_termination};
use crate::{key_source, runtime, sanitize};
use anyhow::{anyhow, Result};

/// What [`boot`] makes: the configs with their keys, the start's notices (not
/// yet cleaned), the config files' ignored `api_key:` lines and the key stores.
pub(crate) struct ProviderKeys {
    pub(crate) cfg: agent::Config,
    pub(crate) global_cfg: agent::Config,
    pub(crate) key_notices: Vec<String>,
    pub(crate) ignored_keys: Vec<agent::config::IgnoredApiKeys>,
    pub(crate) credentials: std::sync::Arc<dyn agent::credentials::CredentialStore>,
    pub(crate) secret_store: std::sync::Arc<dyn agent::credentials::CredentialStore>,
}

/// Fetch the provider keys from the OS keyring into `cfg` and `global_cfg`,
/// and gather the notices the start shows: what the boot and the project's
/// config ignored, the telemetry's export and `resumed_notice`.
pub(crate) async fn boot(
    cli: &Cli,
    cfg: agent::Config,
    global_cfg: agent::Config,
    telemetry: &agent::telemetry::TelemetryGuard,
    resumed_notice: Option<String>,
    termination: &mut runtime::terminal::TerminationSignals,
) -> Result<ProviderKeys> {
    // Provider keys live in the OS keyring, never in the config file. On a
    // blocking thread (a Keychain prompt may wait on the user), before anything
    // lists models: fetch the keys of the providers the global file marks (and
    // no others: a provider that never had a key never touches the keyring). An
    // `api_key:` line a config file still holds is ignored, with one notice.
    let key_source = key_source::from_env().selecting(cli.model.clone());
    let credentials = key_source.run_store();
    // What the capabilities read an MCP server's secret from: the store the
    // provider keys are read from (in memory mode an empty one, not the
    // write-side store that refuses every read).
    let secret_store = std::sync::Arc::clone(&key_source.store);
    // A run with nobody to answer a prompt (`-1`, `acp`) gives the keyring a
    // bounded time; the TUI waits for the user.
    let headless = cli.one_shot.is_some() || matches!(cli.command, Some(Command::Acp));
    let ignored_keys = tokio::task::spawn_blocking(agent::config::ignored_api_keys)
        .await
        .map_err(|error| anyhow!("reading the config files failed unexpectedly: {error}"))?;
    let booted = match run_headless_until_termination(
        agent::boot_keys::prepare_off_thread(
            cfg,
            global_cfg,
            key_source,
            &ignored_keys,
            headless.then_some(agent::boot_keys::HEADLESS_WAIT),
        ),
        termination.recv(),
    )
    .await
    {
        Ok(booted) => booted,
        Err(signal) => hard_exit(signal.exit_code()),
    };
    let (cfg, global_cfg, mut key_notices) = booted.map_err(|error| anyhow!(error))?;
    // A project file cannot configure telemetry (the merge drops it): say so.
    let ignored_telemetry = tokio::task::spawn_blocking(agent::config::project_telemetry)
        .await
        .map_err(|error| anyhow!("reading the project config failed unexpectedly: {error}"))?;
    key_notices.extend(
        ignored_telemetry.map(|ignored| ignored.notice_naming(&sanitize::path_text(&ignored.path))),
    );
    // Nor can it name a program, an address, a credential or a permission for a
    // capability, or switch one on that the user turned off: say so too.
    let global_for_notice = global_cfg.clone();
    let merged_for_notice = cfg.clone();
    let (ignored_settings, forbids) = tokio::task::spawn_blocking(move || {
        (
            agent::config::project_settings(&global_for_notice),
            agent::config::project_forbids(&merged_for_notice),
        )
    })
    .await
    .map_err(|error| anyhow!("reading the project config failed unexpectedly: {error}"))?;
    key_notices.extend(
        ignored_settings.map(|ignored| ignored.notice_naming(&sanitize::path_text(&ignored.path))),
    );
    // A project may switch a whole slot (web search) off for itself; that is kept,
    // and said once.
    key_notices
        .extend(forbids.map(|forbids| forbids.notice_naming(&sanitize::path_text(&forbids.path))));
    // An entry of the user's `projects:` the SDK cannot use is skipped: say
    // which, and why.
    key_notices.extend(agent::project::unusable(&global_cfg));
    // Telemetry was configured but cannot export this run: say so.
    key_notices.extend(telemetry.export_notice().map(str::to_string));
    // `--session` runs in the folder the session was saved in: say so when that
    // is not the folder lulu was started in, or when it recorded none.
    key_notices.extend(resumed_notice);
    Ok(ProviderKeys {
        cfg,
        global_cfg,
        key_notices,
        ignored_keys,
        credentials,
        secret_store,
    })
}
