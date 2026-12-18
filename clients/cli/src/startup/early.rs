//! The start-up exits before an agent exists: `keys`, `plugin` and `engine check`.

use crate::startup::args::{Cli, Command, EngineCommand, KeysCommand};
use crate::subcommands::{engine_check, keys_forget, keys_set, plugin_command};
use anyhow::{anyhow, Result};

/// `lulu keys forget`, run before the home is chosen: its exit code, or `None`
/// for any other command.
pub(crate) fn before_home(cli: &Cli) -> Option<std::process::ExitCode> {
    // `lulu keys forget` works out the keyring service of a home from its path
    // alone, so it runs before the home is chosen (that creates the folder):
    // `--home X` must not create X nor touch the home in force.
    if let Some(Command::Keys(KeysCommand::Forget {
        service,
        yes,
        providers,
    })) = &cli.command
    {
        let (providers, accounts) = keys_forget::split_named(providers);
        return Some(keys_forget::run(&keys_forget::Forget {
            service: service.clone(),
            home: cli.home.clone(),
            providers,
            accounts,
            yes: *yes,
        }));
    }
    None
}

/// `lulu keys set` and `lulu plugin`, run once the home is chosen: their exit
/// code, or `None` for any other command.
pub(crate) async fn without_agent(cli: &Cli) -> Option<std::process::ExitCode> {
    // `lulu keys set` keeps a server's secret under the home in force, so it
    // runs once the home is chosen.
    if let Some(Command::Keys(KeysCommand::Set { account })) = &cli.command {
        return Some(keys_set::run(account));
    }
    // `lulu plugin` works on plugin folders and the config alone: no session,
    // no agent, no worktree.
    if let Some(Command::Plugin(command)) = &cli.command {
        return Some(plugin_command::run(command).await);
    }
    None
}

/// `lulu engine check`, run once the signal handlers are installed: its exit
/// code, or `None` for any other command.
pub(crate) async fn engine_check(cli: &Cli) -> Result<Option<std::process::ExitCode>> {
    // `lulu engine check` needs only the config: no session, no agent.
    if let Some(Command::Engine(EngineCommand::Check {
        base_url,
        record,
        efforts,
    })) = &cli.command
    {
        // Every start announces an `api_key:` line a config file still holds,
        // this one too (it saves nothing, so no line is lost): on stderr, where
        // the report on stdout stays clean.
        let ignored_keys = tokio::task::spawn_blocking(agent::config::ignored_api_keys)
            .await
            .map_err(|error| anyhow!("reading the config files failed unexpectedly: {error}"))?;
        for notice in agent::boot_keys::ignored_key_notices(&ignored_keys) {
            eprintln!("{notice}");
        }
        return engine_check::run(
            cli.model.clone(),
            base_url.clone(),
            record.clone(),
            *efforts,
        )
        .await
        .map(Some);
    }
    Ok(None)
}
