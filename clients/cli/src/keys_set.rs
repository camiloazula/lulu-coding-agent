//! `lulu keys set <account>`: keep an MCP server's secret in the OS keyring.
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
use agent::config::KeysInForce;
use agent::credentials::{
    parse_mcp_server_account, CredentialStore, ExposeSecret as _, SecretString,
};

use crate::keys_forget::{say, shown};

/// Run the command against the real process: the home's keyring, stdin,
/// stdout.
pub(crate) fn run(account: &str) -> ExitCode {
    if let Err(message) = check_account(account) {
        eprintln!("lulu: {}", shown(&message));
        return ExitCode::from(2);
    }
    let source = crate::key_source::from_env();
    for warning in source.warnings() {
        eprintln!("lulu: {}", shown(warning));
    }
    // Before the prompt: a person must not type a secret to be told afterwards
    // that nothing can keep it.
    if let Some(words) = refusal(&source) {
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
        Err(message) => {
            say(&mut std::io::stdout(), &shown(&message));
            1
        }
    };
    ExitCode::from(code)
}

/// Why nothing can be kept, when this run keeps no key anywhere: a server's
/// secret lives in the OS keyring and nowhere else, so `key_store: env` (and
/// the variable's `memory` and `unavailable`) leave nowhere to put it. `None`
/// when the keyring is in force.
pub(crate) fn refusal(source: &KeySource) -> Option<String> {
    let in_force = source.in_force();
    if in_force == KeysInForce::Keyring {
        return None;
    }
    let why = match (in_force.off_because(), in_force) {
        (Some(why), _) => format!("the OS keyring is off ({why})"),
        (None, KeysInForce::Env { .. }) => {
            "LULU_KEYRING=unavailable stands in for a machine with no OS keyring".to_string()
        }
        (None, _) => "no OS keyring is in force".to_string(),
    };
    Some(format!(
        "{why}, and a server's secret is kept there only, so nothing was kept. Set `key_store: \
         keyring` in your config file (or on the Security page of the settings) and start lulu \
         again, or run this with LULU_KEYRING=keyring."
    ))
}

/// `Ok` when `account` names a server's secret.
pub(crate) fn check_account(account: &str) -> Result<(), String> {
    if account.starts_with("provider:") {
        return Err(format!(
            "`{account}` is a provider's key: set it in the Model settings (`/model`), which bind it to the provider's address"
        ));
    }
    match parse_mcp_server_account(account) {
        Some(_) => Ok(()),
        None => Err(format!(
            "`{account}` is not a server secret's account: it is `mcp:<server>:<VARIABLE>`, as `lulu plugin list` and `/status` name it"
        )),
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
pub(crate) fn read_line(input: &mut dyn BufRead) -> Result<SecretString, String> {
    let mut line = String::new();
    input
        .read_line(&mut line)
        .map_err(|error| format!("Cannot read the secret: {error}"))?;
    let value = SecretString::from(line.trim().to_owned());
    // The buffer held the value: overwrite it before it is dropped.
    line.clear();
    line.shrink_to_fit();
    Ok(value)
}

/// Ask with `prompt` and read one line at the terminal with echo off: the
/// keys typed (or pasted) are not shown. `enter` ends it, `esc` or `ctrl+c`
/// gives up.
fn read_hidden(prompt: &str) -> Result<SecretString, String> {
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
    crossterm::terminal::enable_raw_mode()
        .map_err(|error| format!("Cannot read the secret: {error}"))?;
    let raw = Raw;
    let mut typed = String::new();
    let result = loop {
        match read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Esc => break Err("Given up: nothing was kept.".to_owned()),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err("Given up: nothing was kept.".to_owned());
                }
                KeyCode::Backspace => {
                    typed.pop();
                }
                // Another control chord (`ctrl+u`, `ctrl+d`) is not a key's
                // letter: it is ignored, not kept as `u` or `d`.
                KeyCode::Char(_) if key.modifiers.contains(KeyModifiers::CONTROL) => {}
                KeyCode::Char(c) => typed.push(c),
                _ => {}
            },
            Ok(_) => {}
            Err(error) => break Err(format!("Cannot read the secret: {error}")),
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
#[allow(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]
mod tests {
    use std::io::Cursor;

    use agent::credentials::MemoryStore;

    use super::*;

    const ACCOUNT: &str = "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY";
    const VALUE: &str = "tvly-canary-0123456789";

    fn kept(store: &MemoryStore) -> Option<String> {
        store
            .get(ACCOUNT)
            .unwrap()
            .map(|value| value.expose_secret().to_owned())
    }

    #[test]
    fn a_piped_value_is_kept_under_the_account_and_never_printed() {
        let store = MemoryStore::new();
        let value = read_line(&mut Cursor::new(format!("  {VALUE}\nrest\n"))).unwrap();
        let mut out = Vec::new();
        assert_eq!(keep(ACCOUNT, &store, &value, &mut out), 0);
        assert_eq!(kept(&store).as_deref(), Some(VALUE));
        let said = String::from_utf8(out).unwrap();
        assert!(said.contains(ACCOUNT), "{said}");
        assert!(!said.contains(VALUE), "{said}");
    }

    #[test]
    fn an_empty_value_or_a_store_that_refuses_keeps_nothing() {
        let store = MemoryStore::new();
        let empty = read_line(&mut Cursor::new("\n")).unwrap();
        assert_eq!(keep(ACCOUNT, &store, &empty, &mut Vec::new()), 1);
        assert_eq!(kept(&store), None);

        let mut out = Vec::new();
        let value = SecretString::from(VALUE.to_owned());
        assert_eq!(
            keep(ACCOUNT, &MemoryStore::unavailable(), &value, &mut out),
            1
        );
        let said = String::from_utf8(out).unwrap();
        assert!(said.contains("Nothing was kept"), "{said}");
        assert!(!said.contains(VALUE), "{said}");
    }

    /// Where the keyring is off a server's secret has nowhere to go, and the
    /// command says so before it asks for the secret.
    #[test]
    fn nothing_is_asked_where_nothing_can_be_kept() {
        use agent::config::{KeyStore, SavedKeyStore};

        let service = || "lulu-coding-agent:/x".to_string();
        let keyring = KeySource::choose(None, KeyStore::Keyring, service());
        assert_eq!(refusal(&keyring), None);

        let env = KeySource::choose(None, KeyStore::Env, service());
        let words = refusal(&env).expect("a refusal under env");
        assert!(
            words.starts_with("the OS keyring is off (key_store: env), and"),
            "{words}"
        );
        assert!(
            words.contains("a server's secret is kept there only"),
            "{words}"
        );
        assert!(words.contains("nothing was kept"), "{words}");
        assert!(words.contains("key_store: keyring"), "{words}");

        let memory = KeySource::choose(Some("memory"), KeyStore::Keyring, service());
        assert!(refusal(&memory)
            .expect("a refusal in memory mode")
            .contains("LULU_KEYRING=memory"));
        let pretend = KeySource::choose(Some("unavailable"), KeyStore::Keyring, service());
        assert!(refusal(&pretend)
            .expect("a refusal with no keyring")
            .contains("LULU_KEYRING=unavailable"));

        // An unreadable config fails closed to the environment: refused too.
        let unreadable = SavedKeyStore {
            store: KeyStore::Env,
            problem: Some(agent::config::SavedKeyStoreProblem::Unreadable),
        };
        let source = KeySource::choose_saved(None, &unreadable, service());
        assert!(refusal(&source).is_some());
    }

    #[test]
    fn only_a_server_secrets_account_is_taken() {
        assert_eq!(check_account(ACCOUNT), Ok(()));
        assert_eq!(check_account("mcp:github:GITHUB_TOKEN"), Ok(()));
        let provider = check_account("provider:Groq").unwrap_err();
        assert!(provider.contains("Model settings"), "{provider}");
        for bad in ["Groq", "mcp:tavily", "mcp:tavily:lower-case"] {
            assert!(check_account(bad).is_err(), "{bad}");
        }
    }
}
