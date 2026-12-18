//! The command line: the flags, the subcommands and the checks across them.

use crate::subcommands::{keys_forget, plugin_command};
use clap::{error::ErrorKind, CommandFactory, Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "lulu",
    about = "LULU - Local Coding Agent",
    version,
    long_version = concat!(
        env!("CARGO_PKG_VERSION"),
        "\n\nThird-party licences: THIRD-PARTY-NOTICES-lulu.md, next to LICENSE-MIT and\nLICENSE-APACHE in every release and at the root of the source."
    )
)]
pub(crate) struct Cli {
    /// Model ID as `provider:model`, where `provider` is the name of a configured
    /// provider (`anthropic`, `openai`, `Local Ollama`, ...; quote a name with
    /// spaces). The provider prefix is required — a model id can contain colons of
    /// its own, so a bare name has no decidable provider.
    #[arg(
        short,
        long,
        global = true,
        value_name = "MODEL",
        value_parser = parse_model_id
    )]
    pub(crate) model: Option<agent::ModelRef>,

    /// Session ID to resume. It runs in the folder it was saved in (a
    /// worktree's included), whatever folder lulu is started from; one whose
    /// folder is gone is refused.
    #[arg(short, long)]
    pub(crate) session: Option<String>,

    /// Where lulu keeps its config, sessions and logs, instead of `~/.lulu`
    /// (the environment variable `LULU_HOME` does the same; this flag wins).
    /// Created if missing (`lulu keys forget` never creates it). The
    /// workspace's own `.lulu/` is not moved, and the global skill roots
    /// (`~/.claude`) are still read from your real home.
    #[arg(long, global = true, value_name = "PATH")]
    pub(crate) home: Option<std::path::PathBuf>,

    /// Run a single query and exit (non-interactive). `/retry` runs the
    /// session's last question again from scratch.
    #[arg(
        short = '1',
        long = "one-shot",
        value_name = "PROMPT",
        allow_hyphen_values = true
    )]
    pub(crate) one_shot: Option<String>,

    /// Permission mode for this one-shot run only (`manual`, `auto` or
    /// `bypass`). The configured default is not changed.
    #[arg(
        long = "permission-mode",
        value_name = "MODE",
        requires = "one_shot",
        value_parser = parse_permission_mode
    )]
    pub(crate) permission_mode: Option<capability_permission::Mode>,

    /// Work in a git worktree of its own: a checkout of HEAD under
    /// `.lulu/worktrees/<name>` on a new branch `lulu/<name>`, made from the
    /// folder lulu starts in. The session runs there, so its files, shell and
    /// branch are the worktree's and a second `lulu` in the same folder does
    /// not touch them. The branch is renamed from the session's title while
    /// it has no commit of its own; the worktree stays when lulu exits.
    #[arg(long)]
    pub(crate) worktree: bool,

    #[command(subcommand)]
    pub(crate) command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Run as an ACP agent over stdio
    ///
    /// Starts an Agent Client Protocol JSON-RPC server on stdin/stdout for
    /// ACP-capable editors. This mode is not an interactive terminal UI;
    /// configure an editor to spawn `lulu acp`.
    Acp,
    /// Check the server behind a provider
    #[command(subcommand)]
    Engine(EngineCommand),
    /// Manage the provider keys and server secrets kept in the OS keyring
    #[command(subcommand)]
    Keys(KeysCommand),
    /// Install and manage plugins
    ///
    /// A plugin is a folder of skills, MCP servers and hooks (Agent Plugins
    /// 1.0.0) in `~/.lulu/plugins/<name>` or a project's `.lulu/plugins`.
    /// Exits 0 when done, 1 when something was refused or not confirmed, and
    /// 2 for a wrong invocation.
    #[command(subcommand)]
    Plugin(plugin_command::PluginCommand),
}

#[derive(Subcommand, Debug)]
pub(crate) enum KeysCommand {
    /// Remove the keyring entries of a Lulu home
    ///
    /// Every Lulu home keeps its provider keys under a keyring service of its
    /// own (`lulu-coding-agent:` and the home's path), so deleting a sandbox
    /// folder leaves its entries behind. This removes them: for the home in
    /// force (`--home`, else `LULU_HOME`, else `~/.lulu`), or, when the folder
    /// is gone, for a service named with `--service` (`/status` shows it).
    ///
    /// With providers or server secrets named (a secret by its account,
    /// `mcp:<server>:<variable>`), it removes those and only those. With none,
    /// it removes every provider the home's `config.yaml` marks as holding a
    /// key and every `provider:<name>` and `mcp:<server>:<variable>` entry the
    /// keyring lists under the service (the macOS Keychain and the Linux
    /// Secret Service can list; where the platform cannot, it works from the
    /// config's marks and the names given, and says so). It never creates a home, never reads a key and never
    /// prints one. It lists what it will remove and asks first, unless `--yes`
    /// is given, which is the only way through without a terminal (a pipe or
    /// `/dev/null` removes nothing). `LULU_KEYRING` must be unset, `keyring`,
    /// `memory` or `unavailable`. Exits 0 when done or there was nothing to do, 1 when
    /// something could not be removed or was not confirmed, and 2 when the
    /// service is refused or the setting is not recognised.
    Forget {
        /// A keyring service to clean instead of a home's. It must start with
        /// `lulu-coding-agent:` (another program's entries are refused), and
        /// cannot be combined with `--home`.
        #[arg(long, value_name = "SERVICE")]
        service: Option<String>,
        /// Do not ask before removing
        #[arg(short, long)]
        yes: bool,
        /// The providers to forget (quote a name with spaces), or server
        /// secrets by account (`mcp:<server>:<variable>`); without any, the
        /// home's marked and listed ones
        #[arg(value_name = "PROVIDER|ACCOUNT", value_parser = keys_forget::parse_named)]
        providers: Vec<keys_forget::Named>,
    },
    /// Keep an MCP server's secret in the OS keyring
    ///
    /// ACCOUNT is `mcp:<server>:<variable>`, as `lulu plugin list`, `/status`
    /// and a refused tool call name it: the server's id (`<plugin>/<server>`
    /// for a plugin's) and the variable it reads the secret from. The value is
    /// read from stdin, never from the command line: typed without echo at a
    /// terminal, or piped (`pbpaste | lulu keys set "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY"`).
    /// It replaces what was kept. A running lulu gives it to the server from
    /// the server's next call, starting the server again to pick it up.
    /// Provider keys are set in the Model settings, not here.
    /// `LULU_KEYRING=memory` keeps nothing and is refused. Exits 0 when kept,
    /// 1 when nothing was kept, and 2 for an account that is not a server
    /// secret's.
    Set {
        /// The account: `mcp:<server>:<variable>`
        #[arg(value_name = "ACCOUNT")]
        account: String,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum EngineCommand {
    /// Point lulu at a server and report what it finds
    ///
    /// The detected engine, each limit with its source, whether its count
    /// endpoint answers, and, on a local server, its answer to one request
    /// over its window (asking for one token back). It reads the same config
    /// as `lulu`: `-m provider:model` picks the model and protocol, and
    /// `--base-url` overrides that provider's server. It never changes the
    /// server's settings.
    Check {
        /// The server to check instead of the provider's configured `base_url`
        #[arg(long, value_name = "URL")]
        base_url: Option<String>,
        /// Save every answer under DIR/<engine>/ as live engine fixtures
        #[arg(long, value_name = "DIR")]
        record: Option<std::path::PathBuf>,
        /// Also send one fixed prompt at every reasoning-effort level and report
        /// what the server did with each: accepted or refused, and how much it
        /// reasoned. Seven requests of up to 4,096 tokens, each allowed five
        /// minutes, so it costs tokens and runs only when asked
        #[arg(long)]
        efforts: bool,
    },
}

impl Cli {
    pub(crate) fn parse_validated() -> Self {
        match Self::try_parse_validated_from(std::env::args_os()) {
            Ok(cli) => cli,
            Err(error) => error.exit(),
        }
    }

    fn try_parse_validated_from<I, T>(args: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        Self::try_parse_from(args)?.validate()
    }

    fn validate(self) -> Result<Self, clap::Error> {
        if matches!(self.command, Some(Command::Engine(_)))
            && (self.one_shot.is_some() || self.session.is_some())
        {
            return Err(Self::mode_conflict(
                "--one-shot and --session cannot be used with the `engine` subcommand",
            ));
        }
        if matches!(self.command, Some(Command::Keys(_)))
            && (self.one_shot.is_some() || self.session.is_some() || self.model.is_some())
        {
            return Err(Self::mode_conflict(
                "--one-shot, --session and --model cannot be used with the `keys` subcommand",
            ));
        }
        if matches!(self.command, Some(Command::Plugin(_)))
            && (self.one_shot.is_some() || self.session.is_some() || self.model.is_some())
        {
            return Err(Self::mode_conflict(
                "--one-shot, --session and --model cannot be used with the `plugin` subcommand",
            ));
        }
        if self.worktree && self.command.is_some() {
            return Err(Self::mode_conflict(
                "--worktree starts a session and cannot be used with a subcommand",
            ));
        }
        if self.worktree && self.session.is_some() {
            return Err(Self::mode_conflict(
                "--worktree cannot be used with --session; a saved session runs in the folder it was saved in",
            ));
        }
        if matches!(self.command, Some(Command::Acp)) {
            if self.one_shot.is_some() {
                return Err(Self::mode_conflict(
                    "--one-shot cannot be used with the `acp` subcommand",
                ));
            }
            if self.session.is_some() {
                return Err(Self::mode_conflict(
                    "--session cannot be used with the `acp` subcommand; the ACP client manages sessions",
                ));
            }
        }
        Ok(self)
    }

    fn mode_conflict(message: &str) -> clap::Error {
        Self::command().error(ErrorKind::ArgumentConflict, message)
    }
}

/// Parse `-m/--model`. A shell argument is a string, so this is one of the few
/// places a `provider:id` rendering is parsed — strictly, once, into the typed
/// selection everything downstream uses.
fn parse_model_id(value: &str) -> Result<agent::ModelRef, agent::model::ModelRefParseError> {
    value.parse()
}

/// A `--permission-mode` the permission capability has no mode for. clap
/// prints it after the flag's name.
#[derive(Debug, thiserror::Error)]
#[error("unknown permission mode `{value}`; use one of: {}", mode_names())]
struct UnknownPermissionMode {
    value: String,
}

/// The permission capability's modes, as `--permission-mode` takes them.
fn mode_names() -> String {
    let modes: Vec<&str> = capability_permission::Mode::ALL
        .iter()
        .map(|mode| mode.as_str())
        .collect();
    modes.join(", ")
}

/// Parse `--permission-mode` against the permission capability's own modes.
fn parse_permission_mode(
    value: &str,
) -> Result<capability_permission::Mode, UnknownPermissionMode> {
    capability_permission::Mode::parse(value).ok_or_else(|| UnknownPermissionMode {
        value: value.to_string(),
    })
}

#[cfg(test)]
mod tests;
