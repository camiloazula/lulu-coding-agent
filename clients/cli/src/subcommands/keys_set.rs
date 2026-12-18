//! `lulu keys set <account>`: keep an MCP server's secret in the OS keyring.
//! Where the keyring is off by choice (`key_store: env`) there is nothing to keep
//! it in: the secret is read from lulu's environment, and the command says which
//! variable to export.
//!
//! The account is `mcp:<server>:<variable>` (`credentials::mcp_server_account`),
//! as `lulu plugin list`, `/status` and a refused tool call name it. The value
//! is read from stdin and never from the command line, where the shell's
//! history and the process list would keep it: typed without echo at a
//! terminal, or the first line of a pipe. It is never printed.
//!
//! Provider keys are not set here: a provider's entry is the key bound to the
//! address it was entered for, which the Model settings write.
//!
//! Exit status: 0 kept, 1 nothing kept (no value, no keyring, a refusal), 2 an
//! account that is not a server secret's.

use std::io::{BufRead, IsTerminal as _, Write};
use std::process::ExitCode;

use agent::boot_keys::KeySource;
use agent::capabilities_core::{EnvSource, SecretEnv};
use agent::config::KeysInForce;
use agent::credentials::{
    parse_mcp_server_account, CredentialStore, ExposeSecret as _, SecretString,
};

use super::keys_forget::{say, shown};

/// Why no secret was kept: the account is not a server secret's, or the
/// value could not be read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum KeySetError {
    /// The account names a provider's key, which the Model settings set.
    #[error(
        "`{account}` is a provider's key: set it in the Model settings (`/model`), which bind it to the provider's address"
    )]
    ProviderAccount { account: String },
    /// The account is not `mcp:<server>:<VARIABLE>`.
    #[error(
        "`{account}` is not a server secret's account: it is `mcp:<server>:<VARIABLE>`, as `lulu plugin list` and `/status` name it"
    )]
    NotServerAccount { account: String },
    /// The terminal or the pipe could not be read.
    #[error("Cannot read the secret: {error}")]
    Unreadable { error: std::io::Error },
    /// `esc` or `ctrl+c` at the prompt.
    #[error("Given up: nothing was kept.")]
    GivenUp,
}

/// Run the command against the real process: the home's keyring, stdin,
/// stdout.
pub(crate) fn run(account: &str) -> ExitCode {
    if let Err(error) = check_account(account) {
        eprintln!("lulu: {}", shown(&error.to_string()));
        return ExitCode::from(2);
    }
    let source = crate::startup::key_source::from_env();
    for warning in source.warnings() {
        eprintln!("lulu: {}", shown(warning));
    }
    // Before the prompt: a person must not type a secret to be told afterwards
    // that nothing can keep it.
    let env = SecretEnv::of_config(&agent::config::load_global_config());
    if let Some(words) = refusal(&source, account, &env) {
        eprintln!("lulu: {}", shown(&words));
        return ExitCode::from(1);
    }
    // The store a running session writes to: in memory mode one that refuses,
    // since nothing kept there would outlive this process.
    let store = source.run_store();
    let stdin = std::io::stdin();
    let value = if stdin.is_terminal() {
        read_hidden(&format!("Secret for {}: ", shown(account)))
    } else {
        read_line(&mut stdin.lock())
    };
    let code = match value {
        Ok(value) => keep(account, store.as_ref(), &value, &mut std::io::stdout()),
        Err(error) => {
            say(&mut std::io::stdout(), &shown(&error.to_string()));
            1
        }
    };
    ExitCode::from(code)
}

/// Why nothing can be kept, when this run keeps no key in the OS keyring: a
/// server's secret lives there and nowhere else, so `key_store: env` and
/// `LULU_KEYRING=memory` leave nowhere to put it (the secret is read from lulu's
/// environment instead, from the variable `env` says `account` is read from),
/// and `LULU_KEYRING=unavailable` stands in for a machine with none. `None`
/// when the keyring is in force.
pub(crate) fn refusal(source: &KeySource, account: &str, env: &SecretEnv) -> Option<String> {
    let in_force = source.in_force();
    if in_force == KeysInForce::Keyring {
        return None;
    }
    if let Some(why) = in_force.off_because() {
        let what = match parse_mcp_server_account(account)
            .map(|(server, declared)| env.source(server, declared))
        {
            Some(EnvSource::Variable(variable)) => format!(
                "export {variable} before you start lulu (it is read when the server starts)"
            ),
            Some(EnvSource::NotAllowed(variable)) => format!(
                "a plugin's key is not read from lulu's environment until you allow it: choose \
                 Use ${variable} on the key in /plugins, or map it under secret_env in your \
                 config, then export {variable} before you start lulu"
            ),
            Some(EnvSource::Unusable(problem)) => problem,
            None => "export the variable it names".to_string(),
        };
        return Some(format!(
            "the OS keyring is off ({why}): a server's secret is read from lulu's own \
             environment, so nothing was kept; {what}."
        ));
    }
    let why = match in_force {
        KeysInForce::Env { .. } => {
            "LULU_KEYRING=unavailable stands in for a machine with no OS keyring".to_string()
        }
        _ => "no OS keyring is in force".to_string(),
    };
    Some(format!(
        "{why}, and a server's secret is kept there only, so nothing was kept. Set `key_store: \
         keyring` in your config file (or on the Security page of the settings) and start lulu \
         again, or run this with LULU_KEYRING=keyring."
    ))
}

/// `Ok` when `account` names a server's secret.
pub(crate) fn check_account(account: &str) -> Result<(), KeySetError> {
    if account.starts_with("provider:") {
        return Err(KeySetError::ProviderAccount {
            account: account.to_string(),
        });
    }
    match parse_mcp_server_account(account) {
        Some(_) => Ok(()),
        None => Err(KeySetError::NotServerAccount {
            account: account.to_string(),
        }),
    }
}

/// Keep `value` under `account` in `store`, and say so without the value.
/// Returns the exit status.
pub(crate) fn keep(
    account: &str,
    store: &dyn CredentialStore,
    value: &SecretString,
    out: &mut dyn Write,
) -> u8 {
    if value.expose_secret().is_empty() {
        say(out, "No secret was given: nothing was kept.");
        return 1;
    }
    match store.set(account, value) {
        Ok(()) => {
            say(
                out,
                &format!(
                    "Kept the secret for {}. A running lulu gives it to the server from its next call.",
                    shown(account)
                ),
            );
            0
        }
        Err(error) => {
            say(
                out,
                &format!(
                    "Nothing was kept for {}: {}",
                    shown(account),
                    shown(&error.to_string())
                ),
            );
            1
        }
    }
}

/// The first line of `input`, without its line break and surrounding spaces.
pub(crate) fn read_line(input: &mut dyn BufRead) -> Result<SecretString, KeySetError> {
    let mut line = String::new();
    input
        .read_line(&mut line)
        .map_err(|error| KeySetError::Unreadable { error })?;
    let value = SecretString::from(line.trim().to_owned());
    // The buffer held the value: overwrite it before it is dropped.
    line.clear();
    line.shrink_to_fit();
    Ok(value)
}

/// Ask with `prompt` and read one line at the terminal with echo off: the
/// keys typed (or pasted) are not shown. `enter` ends it, `esc` or `ctrl+c`
/// gives up.
fn read_hidden(prompt: &str) -> Result<SecretString, KeySetError> {
    use crossterm::event::{read, Event, KeyCode, KeyEventKind, KeyModifiers};

    /// Leaves raw mode however the read ends.
    struct Raw;
    impl Drop for Raw {
        fn drop(&mut self) {
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }

    let mut out = std::io::stdout();
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    crossterm::terminal::enable_raw_mode().map_err(|error| KeySetError::Unreadable { error })?;
    let raw = Raw;
    let mut typed = String::new();
    let result = loop {
        match read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Esc => break Err(KeySetError::GivenUp),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err(KeySetError::GivenUp);
                }
                KeyCode::Backspace => {
                    typed.pop();
                }
                // Another control chord (`ctrl+u`, `ctrl+d`) is not a key's
                // letter: it is ignored, not kept as `u` or `d`.
                KeyCode::Char(_) if key.modifiers.contains(KeyModifiers::CONTROL) => {}
                KeyCode::Char(ch) => typed.push(ch),
                _ => {}
            },
            Ok(_) => {}
            Err(error) => break Err(KeySetError::Unreadable { error }),
        }
    };
    drop(raw);
    let _ = writeln!(out);
    let value = SecretString::from(typed.trim().to_owned());
    typed.clear();
    typed.shrink_to_fit();
    result.map(|()| value)
}

#[cfg(test)]
mod tests;
