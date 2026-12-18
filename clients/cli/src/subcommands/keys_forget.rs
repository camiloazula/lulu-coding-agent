//! `lulu keys forget`: remove the keyring entries of a Lulu home.
//!
//! Every home keeps its provider keys under a keyring service of its own
//! (`lulu-coding-agent:<canonical path of the home>`), so deleting a sandbox
//! folder leaves its entries behind. This command removes them, for the home
//! in force, for the home `--home` names, or (when the folder is gone and the
//! path is forgotten) for a service named with `--service`.
//!
//! It runs before the home is chosen (`home::apply` creates the folder): it
//! only works out which service the home has and never creates a home, never
//! sets the process's home, and never reads or writes the home in force's
//! sessions, logs or config (it reads `config.yaml` of the target home, when
//! there is one, only for the providers it marks). A key is never read:
//! entries are found by name (the config's marks, the providers named on the
//! command line, and the keyring's own listing where the platform has one) and
//! deleted by name.
//!
//! Which entries: the providers named on the command line, and only those; with
//! none named, the providers the home's config marks (`has_keyring_secret`)
//! together with every `provider:<name>` entry the keyring lists under the
//! service. A platform that cannot list (the Windows Credential Manager through
//! this build) works from the marks and the names given, and says so. The
//! command asks before it deletes, unless `--yes` is given, and `--yes` is the
//! only way through without a terminal: a stdin that is not a terminal (a pipe,
//! `/dev/null`) is a refusal, never a yes.
//!
//! Exit status: 0 when it did what it was asked (or there was nothing to do),
//! 1 when it could not remove something or was not told to, 2 for a refused
//! service or a wrong invocation.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use agent::credentials::{
    parse_mcp_server_account, provider_account, service_for_home, CredentialError, CredentialStore,
    SecretString, DEFAULT_SERVICE,
};
use agent::model::ProviderNameError;
use agent::ProviderName;

use crate::startup::home::HomeError;

/// What `lulu keys forget` was asked, as the command line gave it.
#[derive(Debug, Default)]
pub(crate) struct Forget {
    /// `--service`: a service named directly.
    pub(crate) service: Option<String>,
    /// `--home` (the global option).
    pub(crate) home: Option<PathBuf>,
    /// The providers named on the command line.
    pub(crate) providers: Vec<ProviderName>,
    /// The MCP server secrets named on the command line, by account
    /// (`mcp:<server>:<variable>`).
    pub(crate) accounts: Vec<String>,
    /// `--yes`: do not ask.
    pub(crate) yes: bool,
}

/// The keyring service to clean, and the home folder whose config says which
/// providers hold a key (none when the service was named directly).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) service: String,
    pub(crate) home: Option<PathBuf>,
}

/// Why the command cannot tell which keyring service to clean, or which key
/// source to open.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ForgetError {
    /// `--service` and `--home` were both given.
    #[error("--service and --home name the same thing twice: use one")]
    ServiceAndHome,
    /// `--service` names a service that is not one of lulu's.
    #[error(
        "refusing the service `{service}`: lulu only forgets entries under a service \
         that starts with `{prefix}` and names a Lulu home"
    )]
    ForeignService { service: String, prefix: String },
    /// The home `--home` or `LULU_HOME` names cannot be read as one.
    #[error(transparent)]
    Home(#[from] HomeError),
    /// `LULU_KEYRING` holds a value this build does not know.
    #[error(
        "{env}={setting} is not recognised; refusing to touch the OS keyring (use `keyring`, \
         `memory` or `unavailable`, or unset it)",
        env = agent::boot_keys::KEYRING_ENV
    )]
    UnknownKeyring { setting: String },
}

/// One name on the command line: a provider, or a server's secret by its
/// account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    Provider(ProviderName),
    /// `mcp:<server>:<variable>`.
    Account(String),
}

/// Read a name: an `mcp:<server>:<variable>` account, else a provider name.
pub(crate) fn parse_named(value: &str) -> Result<Named, ProviderNameError> {
    if parse_mcp_server_account(value).is_some() {
        return Ok(Named::Account(value.to_owned()));
    }
    ProviderName::new(value).map(Named::Provider)
}

/// The providers and the accounts among `named`, each in order.
pub(crate) fn split_named(named: &[Named]) -> (Vec<ProviderName>, Vec<String>) {
    let mut providers = Vec::new();
    let mut accounts = Vec::new();
    for name in named {
        match name {
            Named::Provider(provider) => providers.push(provider.clone()),
            Named::Account(account) => accounts.push(account.clone()),
        }
    }
    (providers, accounts)
}

/// Run the command against the real process: environment, stdin, stdout.
pub(crate) fn run(request: &Forget) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("lulu: cannot read the working directory: {error}");
            return ExitCode::from(2);
        }
    };
    let default_home = agent::StorageDirs::default_lulu_home();
    let target = match resolve(
        request,
        std::env::var_os("LULU_HOME"),
        &cwd,
        default_home.root(),
    ) {
        Ok(target) => target,
        Err(error) => {
            eprintln!("lulu: {}", shown(&error.to_string()));
            return ExitCode::from(2);
        }
    };
    let (marked, note) = target
        .home
        .as_deref()
        .map_or_else(|| (Vec::new(), None), marked_providers);
    let setting = match std::env::var(agent::boot_keys::KEYRING_ENV) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(value)) => Some(value.to_string_lossy().into_owned()),
    };
    let source = match open_source(setting.as_deref(), &target.service) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("lulu: {}", shown(&error.to_string()));
            return ExitCode::from(2);
        }
    };
    // `LULU_KEYRING=memory` (no keyring service): a fresh, empty store in this
    // process, for a spawned test. Listing it would always say "nothing", so it
    // stands for a platform that cannot list and the whole command runs, after a
    // line saying that no keyring is involved.
    let unlisted = Unlisted(std::sync::Arc::clone(&source.store));
    let in_memory = source.store.keyring_service().is_none();
    if in_memory {
        println!("LULU_KEYRING=memory: the OS keyring is not touched");
    }
    let store: &dyn CredentialStore = if in_memory {
        &unlisted
    } else {
        source.store.as_ref()
    };
    if let Some(note) = note {
        println!("{}", shown(&note));
    }
    let inputs = Inputs {
        service: &target.service,
        store,
        marked: &marked,
        named: &request.providers,
        named_accounts: &request.accounts,
        yes: request.yes,
        interactive: std::io::stdin().is_terminal(),
    };
    let code = forget(
        &inputs,
        &mut std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
    );
    ExitCode::from(code)
}

/// The key source for the `LULU_KEYRING` setting. A value this build does not
/// recognise is refused: this command deletes, and a typo (`Memory`, `mem`)
/// must not fall back to the real OS keyring.
pub(crate) fn open_source(
    setting: Option<&str>,
    service: &str,
) -> Result<agent::boot_keys::KeySource, ForgetError> {
    // This command cleans the keyring whatever the saved `key_store` says
    // (`env` leaves keys there, and the person may be removing them for that
    // reason), so only the variable is read.
    let source = agent::boot_keys::KeySource::choose(
        setting,
        agent::config::KeyStore::Keyring,
        service.to_string(),
    );
    if !source.warnings().is_empty() {
        return Err(ForgetError::UnknownKeyring {
            setting: setting.unwrap_or_default().to_string(),
        });
    }
    Ok(source)
}

/// The service to clean. `--service` names it directly and is refused unless it
/// is one of lulu's (`lulu-coding-agent:` and a home's path after it): the
/// command deletes keyring entries, and must never be pointed at another
/// program's. It cannot be combined with `--home`. Without it the service is
/// the one of the home `--home` names, else `LULU_HOME`, else `default_home`:
/// worked out from the path alone, so a home that does not exist is not
/// created and the home in force is not touched.
pub(crate) fn resolve(
    request: &Forget,
    env_home: Option<OsString>,
    cwd: &Path,
    default_home: &Path,
) -> Result<Target, ForgetError> {
    if let Some(service) = &request.service {
        if request.home.is_some() {
            return Err(ForgetError::ServiceAndHome);
        }
        let prefix = format!("{DEFAULT_SERVICE}:");
        if service.strip_prefix(&prefix).is_none_or(str::is_empty) {
            return Err(ForgetError::ForeignService {
                service: service.clone(),
                prefix,
            });
        }
        return Ok(Target {
            service: service.clone(),
            home: None,
        });
    }
    let home = crate::startup::home::requested(request.home.as_deref(), env_home, cwd)?
        .unwrap_or_else(|| default_home.to_path_buf());
    Ok(Target {
        service: service_for_home(&home),
        home: Some(home),
    })
}

/// The providers `home`'s config marks as holding a key, and a note when the
/// file could not be read (the listing still finds entries where it can). A
/// home with no config marks nothing.
pub(crate) fn marked_providers(home: &Path) -> (Vec<ProviderName>, Option<String>) {
    let path = agent::StorageDirs::at(home).config_file();
    if !path.exists() {
        return (Vec::new(), None);
    }
    match agent::config::read_config_file(&path) {
        Ok(cfg) => (
            cfg.providers
                .iter()
                .filter(|(_, section)| section.has_keyring_secret)
                .map(|(name, _)| name.clone())
                .collect(),
            None,
        ),
        Err(error) => (
            Vec::new(),
            Some(format!(
                "Could not read the config: {error}. Its marks are unknown; \
                 name the providers to forget them."
            )),
        ),
    }
}

/// What [`forget`] works from.
pub(crate) struct Inputs<'a> {
    pub(crate) service: &'a str,
    pub(crate) store: &'a dyn CredentialStore,
    /// The providers the home's config marks.
    pub(crate) marked: &'a [ProviderName],
    /// The providers named on the command line.
    pub(crate) named: &'a [ProviderName],
    /// The MCP server secrets named on the command line, by account.
    pub(crate) named_accounts: &'a [String],
    pub(crate) yes: bool,
    /// Whether stdin is a terminal: only then can the question be asked.
    pub(crate) interactive: bool,
}

/// Plan, ask, delete and report. Everything it says goes to `out`, every
/// untrusted string through [`shown`]; no secret is ever read. Returns the exit
/// status: `0` done or nothing to do, `1` something could not be removed or the
/// answer was not yes.
pub(crate) fn forget(inputs: &Inputs<'_>, input: &mut dyn BufRead, out: &mut dyn Write) -> u8 {
    say(out, &format!("Keyring service: {}", shown(inputs.service)));
    let listing = match listing(inputs, out) {
        Ok(listing) => listing,
        Err(status) => return status,
    };
    let to_forget = match planned(inputs, listing.as_deref(), out) {
        Ok(to_forget) => to_forget,
        Err(status) => return status,
    };
    if !agreed(inputs, input, out) {
        return 1;
    }
    remove(inputs, &to_forget, out)
}

/// The keyring's entries under the service, `None` when it cannot list
/// them. `Err` is the exit status when there is no keyring at all.
fn listing(inputs: &Inputs<'_>, out: &mut dyn Write) -> Result<Option<Vec<String>>, u8> {
    match inputs.store.accounts() {
        Ok(listing) => Ok(listing),
        Err(CredentialError::Unavailable(reason)) => {
            say(
                out,
                &format!(
                    "No OS keyring is available ({}): nothing was removed.",
                    shown(&reason)
                ),
            );
            Err(1)
        }
        Err(error) => {
            say(
                out,
                &format!(
                    "The keyring could not list its entries ({}); working from the names \
                     known.",
                    shown(error.reason())
                ),
            );
            Ok(None)
        }
    }
}

/// The entries to remove, each with whether the listing knows it exists,
/// after saying which are not there and listing the rest. `Err` is the exit
/// status when there is nothing to remove.
fn planned(
    inputs: &Inputs<'_>,
    listing: Option<&[String]>,
    out: &mut dyn Write,
) -> Result<Vec<(ForgetEntry, Option<bool>)>, u8> {
    let (candidates, left_alone) = candidates(inputs, listing);
    // With a listing the keyring says which entries exist; without one every
    // candidate is asked to go, and the report says it cannot tell.
    let exists = |entry: &ForgetEntry| listing.map(|accounts| accounts.contains(&entry.account()));
    let mut to_forget = Vec::new();
    for entry in &candidates {
        match exists(entry) {
            Some(false) => say(
                out,
                &format!("  {}: no entry in the keyring", shown(&entry.name())),
            ),
            known => to_forget.push((entry.clone(), known)),
        }
    }
    if left_alone > 0 {
        say(
            out,
            &format!(
                "{left_alone} other {} under this service ({}) not named like a provider: \
                 left alone.",
                if left_alone == 1 { "entry" } else { "entries" },
                if left_alone == 1 { "it is" } else { "they are" }
            ),
        );
    }
    if to_forget.is_empty() {
        if listing.is_none() && candidates.is_empty() {
            say(
                out,
                "This keyring cannot list its entries and no provider is marked in the config: \
                 name the providers to forget (lulu keys forget <PROVIDER>...).",
            );
            return Err(1);
        }
        say(out, "Nothing to forget.");
        return Err(0);
    }

    say(out, "These entries will be removed:");
    for (entry, known) in &to_forget {
        let how = match known {
            Some(_) => "",
            None => " (this keyring does not say whether it exists)",
        };
        say(out, &format!("  {}{how}", shown(&entry.account())));
    }
    Ok(to_forget)
}

/// Whether the entries may go: `--yes`, or a yes typed at the terminal.
fn agreed(inputs: &Inputs<'_>, input: &mut dyn BufRead, out: &mut dyn Write) -> bool {
    if !inputs.yes && !inputs.interactive {
        say(
            out,
            "Nothing was removed: stdin is not a terminal, so there is nobody to ask. \
             Pass --yes to remove entries without asking.",
        );
        return false;
    }
    if !inputs.yes {
        match confirmed(input, out) {
            ConfirmAnswer::Yes => {}
            ConfirmAnswer::No => {
                say(out, "Nothing was removed.");
                return false;
            }
            ConfirmAnswer::Silent => {
                say(
                    out,
                    "No answer: nothing was removed. Pass --yes to remove entries without asking.",
                );
                return false;
            }
        }
    }
    true
}

/// Remove each entry and report; the exit status.
fn remove(
    inputs: &Inputs<'_>,
    to_forget: &[(ForgetEntry, Option<bool>)],
    out: &mut dyn Write,
) -> u8 {
    let (mut failed, mut removed, mut asked) = (0usize, 0usize, 0usize);
    for (entry, known) in to_forget {
        let account = entry.account();
        match inputs.store.delete(&account) {
            Ok(()) => {
                let what = if known.is_some() {
                    removed += 1;
                    "removed"
                } else {
                    asked += 1;
                    "asked the keyring to forget"
                };
                say(out, &format!("  {what} {}", shown(&account)));
            }
            Err(error) => {
                failed += 1;
                say(
                    out,
                    &format!(
                        "  could not remove {}: {}",
                        shown(&account),
                        shown(error.reason())
                    ),
                );
            }
        }
    }
    // An entry the keyring did not list is only asked to go: it is not counted
    // as removed, since nothing says it was there.
    let mut parts = Vec::new();
    if removed > 0 || asked == 0 {
        parts.push(format!("{removed} removed"));
    }
    if asked > 0 {
        parts.push(format!("{asked} asked (not known to exist)"));
    }
    parts.push(format!("{failed} failed"));
    say(out, &format!("Done: {}.", parts.join(", ")));
    u8::from(failed > 0)
}

/// One entry to forget: a provider's key, or an MCP server's secret.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ForgetEntry {
    Provider(ProviderName),
    /// `mcp:<server>:<variable>`.
    Server(String),
}

impl ForgetEntry {
    fn account(&self) -> String {
        match self {
            Self::Provider(name) => provider_account(name.as_str()),
            Self::Server(account) => account.clone(),
        }
    }

    /// How the report names it when the keyring has no such entry: a
    /// provider by its name, a server's secret by its account.
    fn name(&self) -> String {
        match self {
            Self::Provider(name) => name.to_string(),
            Self::Server(account) => account.clone(),
        }
    }
}

/// The entries to forget, and how many listed entries were left alone (named
/// like neither a provider nor a server's secret). What the command line names
/// is exactly the set; with nothing named it is the config's marks and the
/// keyring's own `provider:<name>` and `mcp:<server>:<variable>` entries.
fn candidates(inputs: &Inputs<'_>, listing: Option<&[String]>) -> (BTreeSet<ForgetEntry>, usize) {
    if !inputs.named.is_empty() || !inputs.named_accounts.is_empty() {
        let mut named: BTreeSet<ForgetEntry> = inputs
            .named
            .iter()
            .cloned()
            .map(ForgetEntry::Provider)
            .collect();
        named.extend(
            inputs
                .named_accounts
                .iter()
                .cloned()
                .map(ForgetEntry::Server),
        );
        return (named, 0);
    }
    let mut entries: BTreeSet<ForgetEntry> = inputs
        .marked
        .iter()
        .cloned()
        .map(ForgetEntry::Provider)
        .collect();
    let mut left_alone = 0;
    for account in listing.unwrap_or_default() {
        if parse_mcp_server_account(account).is_some() {
            entries.insert(ForgetEntry::Server(account.clone()));
            continue;
        }
        match account.strip_prefix("provider:").map(ProviderName::new) {
            Some(Ok(name)) => {
                entries.insert(ForgetEntry::Provider(name));
            }
            _ => left_alone += 1,
        }
    }
    (entries, left_alone)
}

pub(crate) enum ConfirmAnswer {
    Yes,
    No,
    /// End of input with nothing said: there is nobody to ask.
    Silent,
}

/// Ask once and read one line: `y` or `yes` (any case) is a yes.
fn confirmed(input: &mut dyn BufRead, out: &mut dyn Write) -> ConfirmAnswer {
    ask(input, out, "Remove them?")
}

/// Ask `question` with `[y/N]` after it and read one line: `y` or `yes` (any
/// case) is a yes. The one question every command that deletes asks.
pub(crate) fn ask(input: &mut dyn BufRead, out: &mut dyn Write, question: &str) -> ConfirmAnswer {
    let _ = write!(out, "{question} [y/N] ");
    let _ = out.flush();
    let mut line = String::new();
    match input.read_line(&mut line) {
        Ok(0) | Err(_) => {
            // The prompt has no newline of its own.
            let _ = writeln!(out);
            ConfirmAnswer::Silent
        }
        Ok(_) => {
            // The answer is not echoed into `out`: end the prompt's line so the
            // report does not run on from it.
            let _ = writeln!(out);
            let answer = line.trim();
            if answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes") {
                ConfirmAnswer::Yes
            } else {
                ConfirmAnswer::No
            }
        }
    }
}

pub(crate) fn say(out: &mut dyn Write, line: &str) {
    let _ = writeln!(out, "{line}");
}

/// `text` safe to print on one line: control and bidi characters dropped (the
/// service, a path or a keyring error can carry them), a newline or tab turned
/// into a space.
pub(crate) fn shown(text: &str) -> String {
    crate::sanitize::sanitize_text(text)
        .chars()
        .map(|ch| if matches!(ch, '\n' | '\t') { ' ' } else { ch })
        .collect()
}

/// A store that cannot list its entries (memory mode stands for a
/// platform without search).
struct Unlisted(std::sync::Arc<dyn CredentialStore>);

impl CredentialStore for Unlisted {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.0.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.0.delete(account)
    }

    fn is_available(&self) -> bool {
        self.0.is_available()
    }
}

#[cfg(test)]
mod tests;
