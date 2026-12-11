//! The `lulu` binary: the command line, startup and shutdown, the dispatch to
//! the TUI, ACP, a subcommand or a one-shot run, and the one-shot run itself.

mod app;
mod aside;
mod engine_check;
mod events;
mod format;
mod glyph;
mod home;
mod key_source;
mod keymap;
mod keys_forget;
mod keys_set;
mod markdown;
mod panels;
mod plugin_command;
#[cfg(test)]
mod registration;
mod runtime;
mod sanitize;
mod scrollback;
mod slash;
#[cfg(test)]
mod source_scan;
mod theme;
mod tui;
mod turn;
mod ui_text;
mod worktree;

use agent::present::Problem;
use agent::{Agent, AgentOp, AgentTask};
use anyhow::{anyhow, Result};
use clap::{error::ErrorKind, CommandFactory, Parser, Subcommand};
use std::io::Write;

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
struct Cli {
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
    model: Option<agent::ModelRef>,

    /// Session ID to resume. It runs in the folder it was saved in (a
    /// worktree's included), whatever folder lulu is started from; one whose
    /// folder is gone is refused.
    #[arg(short, long)]
    session: Option<String>,

    /// Where lulu keeps its config, sessions and logs, instead of `~/.lulu`
    /// (the environment variable `LULU_HOME` does the same; this flag wins).
    /// Created if missing (`lulu keys forget` never creates it). The
    /// workspace's own `.lulu/` is not moved, and the global skill roots
    /// (`~/.claude`) are still read from your real home.
    #[arg(long, global = true, value_name = "PATH")]
    home: Option<std::path::PathBuf>,

    /// Run a single query and exit (non-interactive). `/retry` runs the
    /// session's last question again from scratch.
    #[arg(
        short = '1',
        long = "one-shot",
        value_name = "PROMPT",
        allow_hyphen_values = true
    )]
    one_shot: Option<String>,

    /// Permission mode for this one-shot run only (`manual`, `auto` or
    /// `bypass`). The configured default is not changed.
    #[arg(
        long = "permission-mode",
        value_name = "MODE",
        requires = "one_shot",
        value_parser = parse_permission_mode
    )]
    permission_mode: Option<capability_permission::Mode>,

    /// Work in a git worktree of its own: a checkout of HEAD under
    /// `.lulu/worktrees/<name>` on a new branch `lulu/<name>`, made from the
    /// folder lulu starts in. The session runs there, so its files, shell and
    /// branch are the worktree's and a second `lulu` in the same folder does
    /// not touch them. The branch is renamed from the session's title while
    /// it has no commit of its own; the worktree stays when lulu exits.
    #[arg(long)]
    worktree: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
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
enum KeysCommand {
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
enum EngineCommand {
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
    fn parse_validated() -> Self {
        match Self::try_parse_validated_from(std::env::args_os()) {
            Ok(cli) => cli,
            Err(error) => error.exit(),
        }
    }

    fn try_parse_validated_from<I, T>(args: I) -> std::result::Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        Self::try_parse_from(args)?.validate()
    }

    fn validate(self) -> std::result::Result<Self, clap::Error> {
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
fn parse_model_id(value: &str) -> std::result::Result<agent::ModelRef, String> {
    value
        .parse()
        .map_err(|error: agent::model::ModelRefParseError| error.to_string())
}

/// Parse `--permission-mode` against the permission capability's own modes.
fn parse_permission_mode(value: &str) -> std::result::Result<capability_permission::Mode, String> {
    capability_permission::Mode::parse(value).ok_or_else(|| {
        let modes: Vec<&str> = capability_permission::Mode::ALL
            .iter()
            .map(|mode| mode.as_str())
            .collect();
        format!(
            "unknown permission mode `{value}`; use one of: {}",
            modes.join(", ")
        )
    })
}

enum StartupBuildResult {
    Finished(Result<agent::AgentBundle, agent::BuildAgentError>),
    Panicked(String),
}

fn spawn_startup_build(
    options: agent::BuildAgentOptions,
) -> std::io::Result<tokio::sync::oneshot::Receiver<StartupBuildResult>> {
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-startup-build".to_string())
        .spawn(move || {
            let result = agent::panics::catch(|| agent::build_agent(options));
            let result = match result {
                Ok(result) => StartupBuildResult::Finished(result),
                Err(payload) => StartupBuildResult::Panicked(
                    payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| {
                            payload
                                .downcast_ref::<&str>()
                                .map(|message| (*message).to_string())
                        })
                        .unwrap_or_else(|| "unknown panic payload".to_string()),
                ),
            };
            let _ = result_tx.send(result);
        })?;
    Ok(result_rx)
}

#[tokio::main]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn main() -> Result<std::process::ExitCode> {
    // First, before anything reads an argument or a file: in launcher mode
    // this process is a sandboxed command's (`capability_io::sandbox`) and
    // never returns from here.
    capability_io::sandbox::enter();
    let cli = Cli::parse_validated();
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
        return Ok(keys_forget::run(&keys_forget::Forget {
            service: service.clone(),
            home: cli.home.clone(),
            providers,
            accounts,
            yes: *yes,
        }));
    }
    // The home is chosen before anything reads a location (the config file,
    // the sessions, the logs): the flag, else `LULU_HOME`, else `~/.lulu`.
    if let Err(error) = home::apply(cli.home.as_deref()) {
        eprintln!("lulu: {}", sanitize::sanitize_text(&error));
        return Ok(std::process::ExitCode::from(2));
    }
    // `lulu keys set` keeps a server's secret under the home in force, so it
    // runs once the home is chosen.
    if let Some(Command::Keys(KeysCommand::Set { account })) = &cli.command {
        return Ok(keys_set::run(account));
    }
    // `lulu plugin` works on plugin folders and the config alone: no session,
    // no agent, no worktree.
    if let Some(Command::Plugin(command)) = &cli.command {
        return Ok(plugin_command::run(command).await);
    }
    // `--worktree`: the session lives in a worktree of the folder lulu started
    // in, so the process moves there before anything reads the working
    // directory (the project config, the tools' workspace, the saved `cwd`).
    let mut made_worktree = None;
    if cli.worktree {
        match tokio::task::spawn_blocking(worktree::enter).await {
            Ok(Ok(made)) => {
                eprintln!(
                    "lulu: {}",
                    sanitize::sanitize_text(&worktree::announced(&made))
                );
                made_worktree = Some(made);
            }
            Ok(Err(refusal)) => {
                eprintln!("lulu: {}", sanitize::sanitize_text(&refusal));
                return Ok(std::process::ExitCode::from(2));
            }
            Err(error) => return Err(anyhow!("making the worktree failed unexpectedly: {error}")),
        }
    }
    // Register all terminating signals before startup can create background
    // capability resources. The stream is threaded through every frontend so
    // ACP, one-shot, pre-TUI setup, and the interactive terminal all converge
    // on awaited Agent teardown instead of taking the OS default exit path.
    let mut termination = runtime::terminal::TerminationSignals::install();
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
        .await;
    }

    // Lulu asks for its own defaults: config, transcripts and logs all live
    // under `~/.lulu`. The SDK picks no location on its own.
    let storage = agent::StorageDirs::lulu_home();

    // The memory capability owns every session. One instance serves the
    // bundle and the frontends, so it is built first: an explicit `--session`
    // must fail before telemetry, model probing, or terminal setup when the
    // session cannot be resumed.
    let memory_capability =
        std::sync::Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    // What `--session` has to say at start: that the session runs in the folder
    // it was saved in, or that it recorded none.
    let mut resumed_notice = None;
    let loaded_session = if let Some(session_id) = cli.session.as_deref() {
        let memory = memory_capability.handle();
        // Its writer lock first: a session open in another lulu window is not
        // resumed here. The bundle shares this memory, so the agent's own
        // open finds the lock held.
        let opened = async {
            memory.hold_session(session_id).await?;
            memory.load_transcript(session_id).await?;
            Ok::<_, agent::capabilities_core::MemoryError>(memory.session_meta(session_id).await)
        };
        let loaded = run_headless_until_termination(opened, termination.recv()).await;
        // The load only validates the session: the agent keeps the id and
        // each turn reads the transcript from session memory.
        match loaded {
            Ok(result) => {
                let meta = result.map_err(|error| {
                    anyhow!(
                        "cannot resume session `{session_id}`: {}",
                        agent::present::memory_failure(&error)
                    )
                })?;
                // A saved session runs in the folder it was saved in, so the
                // process moves there before anything reads the working
                // directory (the project and its config, the tools' workspace
                // and sandbox, the guide files, the welcome), as `--worktree`
                // moves into its worktree.
                match enter_saved_folder(session_id, meta.as_ref()) {
                    Ok(notice) => resumed_notice = notice,
                    Err(refusal) => {
                        eprintln!("lulu: {}", sanitize::sanitize_text(&refusal));
                        return Ok(std::process::ExitCode::from(2));
                    }
                }
                Some(session_id.to_string())
            }
            Err(signal) => {
                hard_exit(signal.exit_code());
            }
        }
    } else {
        None
    };

    // Load config first — telemetry, capability registration, and the agent
    // bundle all read from it. No env vars: the config file is the single
    // source of truth for logger + telemetry settings.
    let cfg = agent::config::load_config();
    if let Some(signal) = poll_pending_termination(&mut termination).await {
        hard_exit(signal.exit_code());
    }

    // Two-layer tracing: daily-rolling file at ~/.lulu/logs/lulu.log plus
    // OTLP export to MLflow. No stderr layer — the TUI owns the terminal.
    // The guard must outlive every span we want flushed; binding it to `_`
    // would drop it immediately. An exporter that cannot be built is not
    // fatal: the run goes on without export and says so (#776).
    let telemetry = agent::telemetry::init(&cfg, &storage.logs())
        .map_err(|e| anyhow::anyhow!("telemetry init failed: {e}"))?;
    // Seed the model-call prompt/completion capture flag from config.
    agent::providers::set_trace_payloads(cfg.telemetry.capture_payloads());
    // Opt-in raw capture of every model response (off by default).
    agent::providers::set_raw_stream_sink(raw_stream_sink(&cfg.logger));
    if let Some(signal) = poll_pending_termination(&mut termination).await {
        hard_exit(signal.exit_code());
    }

    let mcp_capability = capability_mcp::register();

    // Build lulu's capability registry before the agent: there is no
    // process-global one, so this registry goes to the agent and to the
    // frontend that lists its capabilities. Each entry stores a factory;
    // nothing is constructed until discovery runs with a config. Order
    // defines slot fallbacks and peer hook order, and three dependencies on
    // it are pinned by `lulu_sdk::capabilities`'s docs and `registration`'s tests: the sanitizer cleans a tool
    // result, then redaction masks it, before grounding records it as
    // evidence (all in `after_tool`).
    // Mandatory redaction also runs as a final request-boundary pass,
    // independent of this list.
    //
    // The io capability works in the sources of the folder lulu starts in
    // (after `--worktree` or `--session` moved it there): that folder's
    // project, found in the user's own config (`docs/design/projects.md`).
    // The TUI, one-shot and ACP all build on this registry.
    let global_cfg = agent::config::load_global_config();
    let project_io = std::env::current_dir()
        .ok()
        .and_then(|cwd| project_io(&global_cfg, &cwd));
    let held: [std::sync::Arc<dyn agent::Capability>; 2] =
        [memory_capability.clone(), mcp_capability.clone()];
    let shared = held.into_iter().chain(project_io);
    let registry = std::sync::Arc::new(lulu_sdk::capabilities::registry(shared));
    if let Some(signal) = poll_pending_termination(&mut termination).await {
        hard_exit(signal.exit_code());
    }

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
    let (cfg, mut global_cfg, mut key_notices) = booted.map_err(|error| anyhow!(error))?;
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
    // Every notice holds a path or a name read from disk. They all leave from
    // here (the one-shot print, the ACP hand-off and the TUI), so this is the
    // one place that strips what a terminal would obey.
    let mut key_notices = clean_notices(key_notices);
    // Make the GLOBAL config file explicit: fill each capability's declared
    // defaults and write it back — but operate on the global doc IN ISOLATION
    // (not the merged runtime `cfg`), so a project's local provider keys /
    // capability picks never leak into `~/.lulu/config.yaml`. Persist only when
    // materialization actually added something, so steady-state boots don't
    // rewrite the file. (Sampling/context_window have no universal default and
    // stay unset until set from the `/model` settings drill-in; the heuristic window is not
    // frozen into the file.)
    // Not when the global file holds an `api_key:` line: this save would drop it
    // in the very start that announces it, and it may be the only copy of the
    // key. The next save the user asks for (or a start without the line) writes
    // the defaults.
    let keeps_global_file = ignored_keys.iter().any(|file| file.global);
    let materialized = agent::capabilities_core::materialize_defaults(&mut global_cfg, &registry);
    if materialized && !keeps_global_file {
        // The document takes what the save wrote, which also gives a first start
        // (no file to read) the record of the file that later saves merge by.
        if let Ok(settled) = agent::config::save_config_to_path_settling(
            &agent::config::user_config_path(),
            &global_cfg,
            agent::config::Removal::NONE,
        ) {
            global_cfg.settle(&settled);
        }
    }
    if let Some(signal) = poll_pending_termination(&mut termination).await {
        hard_exit(signal.exit_code());
    }

    let build_options = agent::BuildAgentOptions {
        model: cli.model.clone(),
        config: Some(cfg),
        registry: Some(std::sync::Arc::clone(&registry)),
        existing_capabilities: None,
        storage: Some(storage),
        secret_store: Some(std::sync::Arc::clone(&secret_store)),
        ..agent::BuildAgentOptions::default()
    };
    // A dedicated detached OS thread, rather than Tokio's blocking pool, lets
    // a startup signal return from `#[tokio::main]` even if a buggy capability
    // factory never returns. Tokio waits indefinitely for running
    // `spawn_blocking` closures when its runtime is dropped.
    let mut build_result = spawn_startup_build(build_options)
        .map_err(|error| anyhow!("failed to start agent build thread: {error}"))?;
    let bundle = match run_headless_until_termination(&mut build_result, termination.recv()).await {
        Ok(Ok(StartupBuildResult::Finished(result))) => {
            result.map_err(|error| anyhow!("failed to build agent: {error}"))?
        }
        Ok(Ok(StartupBuildResult::Panicked(error))) => {
            return Err(anyhow!("agent build task failed unexpectedly: {error}"));
        }
        Ok(Err(error)) => {
            return Err(anyhow!("agent build task stopped unexpectedly: {error}"));
        }
        Err(signal) => {
            await_startup_build_cleanup(build_result, &mcp_capability, &mut termination, signal)
                .await;
            hard_exit(signal.exit_code());
        }
    };

    let model = bundle.model.clone();
    let cfg = bundle.config.clone();
    let workspace_dirs = bundle.workspace_dirs();
    // A sandbox that is on but refuses every command (lulu run from inside its
    // own workspace): say so now, in the one place all three outputs read.
    key_notices.extend(clean_notices(
        agent::commands::sandbox::start_notice(&cfg, &workspace_dirs)
            .into_iter()
            .collect(),
    ));
    // Frontends list, load, and delete sessions through the bundle's session
    // memory (the registered memory capability's handle).
    let session_memory = bundle
        .session_memory()
        .unwrap_or_else(|| memory_capability.handle());
    // The welcome block's languages come from a workspace walk that only the
    // TUI starts ([`spawn_languages_walk`]).
    let code_intelligence = bundle.code_intelligence();

    let (op_tx, mut event_rx, agent_task) = Agent::new(bundle).start();
    // The agent holds no session; ops name it. Resuming one runs the
    // session boundary and republishes the context gauge for that
    // conversation (the load was validated above). FIFO puts it ahead of any
    // turn. An archived session is taken out of the archive by the load, and
    // the reply says so: the agent is idle at start, so it comes at once.
    let mut restored = None;
    if let Some(session_id) = &loaded_session {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let sent = op_tx
            .send(AgentOp::LoadSession {
                session_id: session_id.clone(),
                reply,
            })
            .await;
        if sent.is_ok() {
            restored = answer.await.ok().and_then(Result::ok).flatten();
        }
    }

    // ACP mode: hand the agent to the stdio protocol adapter and never touch
    // the terminal. Editors spawn `lulu acp` and speak JSON-RPC over stdin/
    // stdout; telemetry already logs to a file (no stdout layer), so the
    // protocol stream stays clean.
    if matches!(cli.command, Some(Command::Acp)) {
        let outcome = run_headless_until_termination(
            acp::serve(
                op_tx.clone(),
                event_rx,
                model.clone(),
                acp::ServeConfig {
                    config: cfg.clone(),
                    global_config: std::sync::Arc::new(global_cfg.clone()),
                    startup_notices: key_notices.clone(),
                    workspace_dirs: workspace_dirs.to_vec(),
                    // The store the TUI and the app write keys to: in memory mode
                    // it refuses and says why, never a key kept in this process.
                    credentials: Some(std::sync::Arc::clone(&credentials)),
                },
                session_memory.clone(),
                std::sync::Arc::clone(&registry),
            ),
            termination.recv(),
        )
        .await;
        let initial_signal = outcome.as_ref().err().copied();
        let (cleanup_outcome, cleanup_signal) =
            await_application_shutdown(agent_task, None, &mut termination, initial_signal).await;
        return match outcome {
            Ok(outcome) => {
                if let Err(error) = outcome {
                    log_cleanup_error(cleanup_outcome);
                    return Err(anyhow::anyhow!("acp: {error}"));
                }
                if let Some(signal) = cleanup_signal {
                    log_cleanup_error(cleanup_outcome);
                    hard_exit(signal.exit_code());
                }
                cleanup_outcome?;
                Ok(std::process::ExitCode::SUCCESS)
            }
            Err(signal) => {
                // Cleanup failures must not rewrite a conventional signal code
                // to exit 1. A second signal has already forced the bounded
                // cleanup future to stop.
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code())
            }
        };
    }

    // One-shot mode kept in main.rs (not runtime::run) because it's a
    // text-only drain loop that doesn't touch the TUI terminal at all —
    // separating it keeps runtime::run focused on the interactive path.
    if let Some(text) = cli.one_shot {
        // One-time key notices go to stderr, never into the answer on stdout.
        for notice in &key_notices {
            eprintln!("{notice}");
        }
        let permission_mode = cli.permission_mode;
        let outcome = run_headless_until_termination(
            async {
                let session_id = one_shot_session(loaded_session, &op_tx, &workspace_dirs).await;
                // The process ends with this prompt: a background job the
                // model leaves running is stopped with the turn.
                op_tx
                    .send(AgentOp::OneShot {
                        session_id: session_id.clone(),
                    })
                    .await
                    .map_err(|_| anyhow!("the agent stopped before the prompt was sent"))?;
                if let Some(mode) = permission_mode {
                    set_one_shot_permission_mode(&op_tx, &session_id, mode).await?;
                }
                run_one_shot(&op_tx, &mut event_rx, session_id, text).await
            },
            termination.recv(),
        )
        .await;
        let initial_signal = outcome.as_ref().err().copied();
        let (cleanup_outcome, cleanup_signal) =
            await_application_shutdown(agent_task, None, &mut termination, initial_signal).await;
        worktree::leave_if_empty(made_worktree.as_ref(), session_memory.as_ref()).await;
        return match outcome {
            Ok(outcome) => {
                if let Err(error) = outcome {
                    log_cleanup_error(cleanup_outcome);
                    return Err(error);
                }
                if let Some(signal) = cleanup_signal {
                    log_cleanup_error(cleanup_outcome);
                    hard_exit(signal.exit_code());
                }
                cleanup_outcome?;
                Ok(std::process::ExitCode::SUCCESS)
            }
            Err(signal) => {
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code())
            }
        };
    }

    // TUI mode from here: the welcome's languages walk runs while the
    // command catalog loads.
    let languages =
        code_intelligence.and_then(|code| spawn_languages_walk(move || code.languages()));

    // Seed the TUI from the agent's authoritative command catalog. Subsequent
    // config/capability rebuilds publish `SlashCommandsUpdated`, so this list
    // remains live rather than being a startup-only capability snapshot.
    let (slash_tx, slash_rx) = tokio::sync::oneshot::channel();
    let slash_commands = run_headless_until_termination(
        async {
            op_tx
                .send(AgentOp::SlashCommands {
                    // No session yet: the configured profile's skills.
                    session_id: String::new(),
                    reply: slash_tx,
                })
                .await
                .map_err(|_| anyhow!("agent stopped before listing slash commands"))?;
            slash_rx
                .await
                .map_err(|_| anyhow!("agent stopped before returning slash commands"))
        },
        termination.recv(),
    )
    .await;
    let slash_commands = match slash_commands {
        Ok(Ok(commands)) => commands,
        Ok(Err(error)) => {
            let (cleanup_outcome, _) =
                await_application_shutdown(agent_task, None, &mut termination, None).await;
            // Preserve the operation error that caused this shutdown. Cleanup
            // is still attempted and any secondary failure is observable.
            log_cleanup_error(cleanup_outcome);
            return Err(error);
        }
        Err(signal) => {
            let (cleanup_outcome, _) = await_application_shutdown(
                agent_task,
                Some(&mcp_capability),
                &mut termination,
                Some(signal),
            )
            .await;
            log_cleanup_error(cleanup_outcome);
            hard_exit(signal.exit_code());
        }
    };

    // TUI mode
    let languages = welcome_languages(languages).await;
    let outcome = Box::pin(runtime::run(
        op_tx,
        event_rx,
        model,
        runtime::RunConfig {
            runtime: cfg,
            global: global_cfg,
            credentials,
            // `/project` is lulu's own: a skill or plugin command of that
            // name is hidden, and said so once.
            notices: key_notices
                .into_iter()
                .chain(agent::project::hidden_command_notice(&slash_commands))
                .chain(restored)
                .collect(),
            workspace_dirs,
            capabilities: app::CapabilityHandles::new(
                mcp_capability.clone(),
                session_memory.clone(),
                registry,
            ),
            languages,
        },
        cli.session,
        slash_commands,
        termination.recv(),
    ))
    .await;
    let initial_signal = match outcome.as_ref() {
        Ok(runtime::RunOutcome::Signalled(signal)) => Some(*signal),
        Ok(runtime::RunOutcome::Completed) | Err(_) => None,
    };
    let (cleanup_outcome, cleanup_signal) = await_application_shutdown(
        agent_task,
        Some(&mcp_capability),
        &mut termination,
        initial_signal,
    )
    .await;
    worktree::leave_if_empty(made_worktree.as_ref(), session_memory.as_ref()).await;
    match outcome {
        Err(error) => {
            log_cleanup_error(cleanup_outcome);
            Err(error)
        }
        Ok(outcome @ runtime::RunOutcome::Signalled(_)) => {
            log_cleanup_error(cleanup_outcome);
            hard_exit(outcome.exit_code())
        }
        Ok(runtime::RunOutcome::Completed) => {
            if let Some(signal) = cleanup_signal {
                log_cleanup_error(cleanup_outcome);
                hard_exit(signal.exit_code());
            }
            cleanup_outcome?;
            Ok(std::process::ExitCode::SUCCESS)
        }
    }
}

/// The longest start-up waits for the welcome block's languages; a slower
/// walk (a very large workspace) leaves them out.
const WELCOME_LANGUAGES_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Runs the welcome's languages `walk` on a detached OS thread and hands back
/// its result's receiver, or none when the thread cannot start. Like
/// [`spawn_startup_build`], it stays off Tokio's blocking pool: the runtime
/// waits for running `spawn_blocking` closures when it drops, so a walk of a
/// very large tree would hold the process open after quit.
fn spawn_languages_walk(
    walk: impl FnOnce() -> Vec<String> + Send + 'static,
) -> Option<tokio::sync::oneshot::Receiver<Vec<String>>> {
    let (found_tx, found_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-welcome-languages".to_string())
        .spawn(move || {
            let _ = found_tx.send(walk());
        })
        .ok()?;
    Some(found_rx)
}

/// The languages `walk` found, or none when it is missing, failed, or takes
/// longer than [`WELCOME_LANGUAGES_WAIT`].
async fn welcome_languages(
    walk: Option<tokio::sync::oneshot::Receiver<Vec<String>>>,
) -> Vec<String> {
    let Some(walk) = walk else {
        return Vec::new();
    };
    tokio::time::timeout(WELCOME_LANGUAGES_WAIT, walk)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

const APPLICATION_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);

async fn await_application_shutdown(
    agent_task: AgentTask,
    frontend_capabilities: Option<&std::sync::Arc<capability_mcp::McpCapability>>,
    termination: &mut runtime::terminal::TerminationSignals,
    initial_signal: Option<runtime::terminal::TerminationSignal>,
) -> (Result<()>, Option<runtime::terminal::TerminationSignal>) {
    // Process teardown has its own unbounded watch lane inside AgentTask, so
    // it cannot queue behind a saturated ordinary operation channel.
    agent_task.request_shutdown();
    let abort_handle = agent_task.abort_handle();
    let cleanup = async move {
        let agent_cleanup = async {
            agent_task
                .await
                .map_err(|error| anyhow!("agent task failed during shutdown: {error}"))
        };
        let frontend_cleanup = async {
            if let Some(mcp) = frontend_capabilities {
                await_frontend_capability_shutdown(mcp).await;
            }
        };
        let (agent_result, ()) = tokio::join!(agent_cleanup, frontend_cleanup);
        agent_result
    };
    tokio::pin!(cleanup);

    tokio::select! {
        biased;
        result = &mut cleanup => (result, None),
        signal = termination.recv() => {
            // A repeated signal is an explicit escalation: stop waiting for
            // graceful hooks. The OS signal streams stay installed throughout
            // startup and cleanup, so this path remains available after the
            // first signal was consumed by a frontend.
            abort_handle.abort();
            hard_exit(signal.exit_code())
        }
        () = tokio::time::sleep(APPLICATION_SHUTDOWN_TIMEOUT) => {
            abort_handle.abort();
            hard_exit(application_shutdown_timeout_exit_code(initial_signal))
        }
    }
}

const fn application_shutdown_timeout_exit_code(
    initial_signal: Option<runtime::terminal::TerminationSignal>,
) -> u8 {
    match initial_signal {
        Some(signal) => signal.exit_code(),
        None => 1,
    }
}

/// Move the process into the folder the saved session `id` was saved in
/// (`agent::session_folder::start`), and say what to print once at start: that
/// it runs there and not in the folder `lulu` was started in, or that it
/// recorded no folder and runs here. A folder that is gone is refused, in
/// words that name it.
fn enter_saved_folder(
    id: &str,
    meta: Option<&agent::capabilities_core::SessionMeta>,
) -> Result<Option<String>, String> {
    let here = std::env::current_dir().unwrap_or_default();
    let cwd = meta.map_or("", |meta| meta.cwd.as_str());
    let start = agent::session_folder::start(id, cwd, &here)?;
    if start.folder != here {
        std::env::set_current_dir(&start.folder)
            .map_err(|error| format!("cannot enter {}: {error}", start.folder.display()))?;
    }
    Ok(start.notice)
}

/// The io capability for a session that runs in `cwd`: its project's sources
/// (`global`'s record), `cwd` first, as the desktop app builds it. A folder
/// with no project gets `cwd` alone, which is what the registry's own entry
/// builds. `None` only for a list with no folder, which a project never gives.
fn project_io(
    global: &agent::Config,
    cwd: &std::path::Path,
) -> Option<std::sync::Arc<dyn agent::Capability>> {
    let sources = agent::project::Project::find(global, cwd).sources(cwd);
    let io = capability_io::LocalIo::with_workspace(sources).ok()?;
    Some(std::sync::Arc::new(io))
}

/// Boot notices as they are shown: each through the sanitiser (they hold paths
/// and names read from disk). The one call in `main`, so no surface prints one raw.
fn clean_notices(notices: Vec<String>) -> Vec<String> {
    notices
        .into_iter()
        .map(|notice| sanitize::sanitize_text(&notice).into_owned())
        .collect()
}

#[expect(
    clippy::exit,
    reason = "a repeated signal or expired hard shutdown deadline must bypass Tokio runtime Drop"
)]
fn hard_exit(code: u8) -> ! {
    std::process::exit(i32::from(code));
}

async fn await_startup_build_cleanup(
    build_result: tokio::sync::oneshot::Receiver<StartupBuildResult>,
    mcp: &std::sync::Arc<capability_mcp::McpCapability>,
    termination: &mut runtime::terminal::TerminationSignals,
    initial_signal: runtime::terminal::TerminationSignal,
) {
    let cleanup = async {
        let candidate = match build_result.await {
            Ok(StartupBuildResult::Finished(Ok(bundle))) => Some(bundle),
            Ok(StartupBuildResult::Finished(Err(error))) => {
                tracing::debug!(%error, "cancelled startup build settled with an expected error");
                None
            }
            Ok(StartupBuildResult::Panicked(error)) => {
                tracing::warn!(%error, "cancelled startup build panicked while settling");
                None
            }
            Err(error) => {
                tracing::warn!(%error, "cancelled startup build channel closed unexpectedly");
                None
            }
        };
        let candidate_cleanup = async {
            if let Some(bundle) = candidate {
                bundle
                    .shutdown(agent::ShutdownBoundary::StartupCleanup)
                    .await;
            }
        };
        tokio::join!(candidate_cleanup, await_frontend_capability_shutdown(mcp),);
    };
    tokio::pin!(cleanup);
    tokio::select! {
        biased;
        () = &mut cleanup => {}
        _ = termination.recv() => hard_exit(initial_signal.exit_code()),
        () = tokio::time::sleep(APPLICATION_SHUTDOWN_TIMEOUT) => {
            hard_exit(initial_signal.exit_code())
        }
    }
}

fn log_cleanup_error(result: Result<()>) {
    if let Err(error) = result {
        tracing::warn!(%error, "application cleanup did not finish cleanly");
    }
}

async fn poll_pending_termination(
    termination: &mut runtime::terminal::TerminationSignals,
) -> Option<runtime::terminal::TerminationSignal> {
    // Poll the installed OS streams at synchronous startup boundaries. A
    // biased select lets an already-buffered signal win; otherwise one yield
    // keeps ordinary startup moving without adding a timer.
    tokio::select! {
        biased;
        signal = termination.recv() => Some(signal),
        () = tokio::task::yield_now() => None,
    }
}

async fn run_headless_until_termination<T>(
    run: impl std::future::Future<Output = T>,
    termination: impl std::future::Future<Output = runtime::terminal::TerminationSignal>,
) -> std::result::Result<T, runtime::terminal::TerminationSignal> {
    tokio::select! {
        biased;
        result = run => Ok(result),
        signal = termination => Err(signal),
    }
}

async fn await_frontend_capability_shutdown(mcp: &std::sync::Arc<capability_mcp::McpCapability>) {
    // These stable handles also power local panels when their capabilities are
    // disabled and therefore absent from the agent bundle. Always tear them
    // down so a panel-started MCP operation cannot outlive the TUI.
    // The agent's dispatcher owns the timeout and panic policy; hooks are
    // idempotent when the agent already shut the same Arc.
    let handles: Vec<std::sync::Arc<dyn agent::Capability>> = vec![mcp.clone()];
    agent::CapabilitySet::from(handles)
        .shutdown(agent::ShutdownBoundary::FrontendCleanup)
        .await;
}

/// The raw model stream sink `logger.capture_raw_streams` asks for: the
/// telemetry crate's owner-only, retention-pruned file, or none (the default).
fn raw_stream_sink(
    logger: &agent::config::LoggerSettings,
) -> Option<agent::providers::RawStreamSink> {
    logger.capture_raw_streams().then(|| {
        let sink: agent::providers::RawStreamSink =
            std::sync::Arc::new(agent::telemetry::append_raw_stream);
        sink
    })
}

/// The session a one-shot prompt runs in: the resumed one, else an id the
/// agent reserves (`AgentOp::ReserveSessionId`, as the TUI and ACP do) so
/// the exchange is saved like any other. When none can be reserved, the
/// prompt still runs, unsaved.
async fn one_shot_session(
    resumed: Option<String>,
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    workspace_dirs: &[std::path::PathBuf],
) -> String {
    if let Some(id) = resumed {
        return id;
    }
    let cwd = workspace_dirs
        .first()
        .cloned()
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    app::state::reserve_session_id(op_tx, &cwd)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "no session id reserved; the one-shot prompt will not be saved");
            String::new()
        })
}

/// Put the one-shot session in `mode` for this run only, and wait until the
/// agent has accepted it, so the turn's first tool call is already gated by
/// it. Like any live setting, it is never written to the config.
async fn set_one_shot_permission_mode(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    session_id: &str,
    mode: capability_permission::Mode,
) -> Result<()> {
    let stopped = || anyhow!("the agent stopped before the permission mode was set");
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetSessionSetting {
            session_id: session_id.to_string(),
            name: capability_permission::MODE_SETTING.to_string(),
            value: mode.as_str().to_string(),
            reply,
        })
        .await
        .map_err(|_| stopped())?;
    match answer.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(reason)) => Err(anyhow!(
            "permission mode `{}` was not applied: {reason}",
            mode.as_str()
        )),
        Err(_) => Err(stopped()),
    }
}

async fn run_one_shot(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    event_rx: &mut tokio::sync::mpsc::Receiver<agent::AgentEvent>,
    session_id: String,
    text: String,
) -> Result<()> {
    run_one_shot_to(
        op_tx,
        event_rx,
        session_id,
        text,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// [`run_one_shot`] writing the answer to `out` and notices to `err`.
///
/// Answer text is held until its segment ends, as ACP holds it: a capability's
/// `before_finish` may still reject the answer being streamed, and stdout is
/// what a script takes as the answer, so a draft must never reach it. A
/// segment followed by a tool call, an approval request, `Done` or an error
/// is printed; a rejected draft is dropped with a notice on `err`. An
/// incomplete turn's narration is dropped too, and the run fails with the
/// incomplete notice as its error.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
async fn run_one_shot_to(
    op_tx: &tokio::sync::mpsc::Sender<AgentOp>,
    event_rx: &mut tokio::sync::mpsc::Receiver<agent::AgentEvent>,
    session_id: String,
    text: String,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<()> {
    // `/status` prints the report the TUI's `/status` and the editor's show,
    // and runs no turn.
    if text.trim() == "/status" {
        let (reply, report) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::StatusSnapshot { session_id, reply })
            .await
            .map_err(|_| anyhow!("{} before the status", Problem::AgentGone.title()))?;
        let report = report
            .await
            .map_err(|_| anyhow!("{} before the status", Problem::AgentGone.title()))?;
        writeln!(out, "{}", report.to_markdown())?;
        return Ok(());
    }
    // `/retry` runs the session's last question again, like the TUI's and
    // the editor's.
    let op = if text.trim() == "/retry" {
        AgentOp::Retry { session_id }
    } else {
        AgentOp::Chat {
            session_id,
            text,
            images: Vec::new(),
        }
    };
    op_tx.send(op).await.map_err(|_| {
        anyhow!(
            "{} before accepting the one-shot prompt",
            Problem::AgentGone.title()
        )
    })?;

    // The turn, as the transcript (`agent::turn`) holds it: the answer text
    // waits there until its segment ends.
    let mut turn = agent::turn::Transcript::new();
    turn.begin(None);
    let mut wrote_text = false;
    let mut output_done = false;
    let mut incomplete: Option<String> = None;
    let outcome = loop {
        let event = event_rx.recv().await;
        // What the turn is: every event of it goes to the transcript.
        match &event {
            Some(
                event @ (agent::AgentEvent::TextDelta { .. }
                | agent::AgentEvent::ThinkingDelta { .. }
                | agent::AgentEvent::ToolCalling { .. }
                | agent::AgentEvent::ToolStart { .. }
                | agent::AgentEvent::ToolEnd { .. }
                | agent::AgentEvent::DraftRejected { .. }
                | agent::AgentEvent::TurnIncomplete { .. }
                | agent::AgentEvent::Done { .. }
                | agent::AgentEvent::Error { .. }
                | agent::AgentEvent::Compacting
                | agent::AgentEvent::Compacted { in_turn: true, .. }
                | agent::AgentEvent::PromptCut { .. }
                | agent::AgentEvent::ThinkingCut { .. }
                | agent::AgentEvent::ThinkingRepeat { .. }
                | agent::AgentEvent::RepeatCut { .. }),
            ) => {
                turn.apply(event);
            }
            // A TurnIdle with no Done before it (the agent sends none today)
            // is not the end: keep waiting for the answer.
            Some(event @ agent::AgentEvent::TurnIdle) if output_done => {
                turn.apply(event);
            }
            _ => {}
        }
        // The shared notices (a compaction, a cut) go to `err`, never stdout:
        // the answer may lack part of what the model was given.
        for notice in turn.take_notices() {
            let _ = writeln!(err, "{}", agent::present::notice(&notice));
        }
        match event {
            Some(agent::AgentEvent::DraftRejected {
                capability, reason, ..
            }) => {
                // The draft was taken off the held text by the transcript:
                // all of it, or only the last stream's (what came before is
                // an earlier part of a reply the run keeps, continued after
                // the length limit). It never reaches stdout.
                let _ = writeln!(
                    err,
                    "{}",
                    sanitize::sanitize_text(&format!(
                        "{}{capability} rejected this draft: {}",
                        glyph::Glyph::Retried.marker(),
                        agent::first_line(&reason)
                    ))
                );
            }
            // The model stopped before finishing: its narration is not the
            // answer, so it never reaches stdout, and the run fails with the
            // shared notice once the turn is idle.
            Some(agent::AgentEvent::TurnIncomplete { .. }) => {
                let mut blocks = turn.release();
                turn.take_narration(&mut blocks);
                wrote_text |= print_segment(out, &mut answer_of(&blocks), wrote_text);
                // The problem every frontend shows (§9.10): its title and its
                // cause, on one line as one-shot's other errors.
                incomplete = blocks.iter().find_map(|block| match block {
                    agent::turn::Block::Incomplete { ending } => Some(format!(
                        "{}: {}",
                        Problem::incomplete(ending).title(),
                        ending.detail()
                    )),
                    _ => None,
                });
            }
            Some(agent::AgentEvent::ToolStart { .. }) => {
                wrote_text |= print_segment(out, &mut answer_of(&turn.take_final()), wrote_text);
            }
            Some(agent::AgentEvent::Done { .. }) => {
                wrote_text |= print_segment(out, &mut answer_of(&turn.release()), wrote_text);
                if !output_done {
                    if wrote_text || incomplete.is_none() {
                        let _ = writeln!(out);
                    }
                    output_done = true;
                }
            }
            Some(agent::AgentEvent::TurnIdle) if output_done => {
                break match incomplete.take() {
                    Some(notice) => Err(anyhow!(sanitize::sanitize_text(&notice).into_owned())),
                    None => Ok(()),
                };
            }
            // One-shot is non-interactive: there is no user at a prompt to
            // answer an approval, so answer it at once with `Unattended`:
            // a deny that tells the model nobody could be asked (and why the
            // call needed asking), not that a user said no. Ignoring the
            // request left the gate awaiting a reply forever — the turn hung
            // instead of finishing with a clean refusal the model can
            // explain.
            Some(agent::AgentEvent::ApprovalRequest { approval_id, .. }) => {
                wrote_text |= print_segment(out, &mut answer_of(&turn.release()), wrote_text);
                let _ = op_tx
                    .send(AgentOp::ApprovalResponse {
                        approval_id,
                        answer: agent::ApprovalAnswer::Unattended,
                    })
                    .await;
            }
            // The problem's title every frontend shows (§9.10), then its
            // cause.
            Some(agent::AgentEvent::Error { message, source }) => {
                wrote_text |= print_segment(out, &mut answer_of(&turn.release()), wrote_text);
                if wrote_text && !output_done {
                    let _ = writeln!(out);
                }
                // One-shot has no user to cancel, so a cancel reads as a
                // failed run, as it always has.
                let problem = Problem::of_error(source).unwrap_or(Problem::Failed);
                break Err(anyhow!("{}: {message}", problem.title()));
            }
            // The agent went away: the answer it held back would never have
            // been judged, so none of it is printed (`Transcript::abandon`).
            None => {
                let _ = turn.abandon();
                if wrote_text && !output_done {
                    let _ = writeln!(out);
                }
                break Err(anyhow!(
                    "{} before completing the one-shot prompt",
                    Problem::AgentGone.title()
                ));
            }
            // Everything else is the transcript's (reasoning, a call being
            // written, tool results, notices), a gauge for a status line
            // one-shot does not have, a live setting (the mode or the effort)
            // changed mid-turn, or the agent's own housekeeping: none of it
            // is answer text, so it stays off stdout.
            Some(_) => {}
        }
    };

    // Best effort only: process teardown uses AgentTask's out-of-band lane in
    // `await_application_shutdown`, so this compatibility hint must not block
    // completion behind a full ordinary op queue.
    let _ = op_tx.try_send(AgentOp::Shutdown);
    outcome
}

/// The answer text of `blocks`: what the model said that is not a thought, a
/// rejected draft or a notice.
fn answer_of(blocks: &[agent::turn::Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            agent::turn::Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Print a held answer segment to `out`; `true` when something was printed.
///
/// Until the run has printed something (`started` is false), the blank lines
/// a segment opens with are not printed, and a segment that is only white
/// space prints nothing: a model's newline before a tool call is not the
/// answer, and stdout must start with the answer's first line (#759). That
/// line keeps its indentation, which may be Markdown's.
fn print_segment(out: &mut impl Write, pending: &mut String, started: bool) -> bool {
    if !started {
        let lead = pending.len() - pending.trim_start().len();
        let blank = if lead == pending.len() {
            lead
        } else {
            pending[..lead].rfind('\n').map_or(0, |at| at + 1)
        };
        pending.drain(..blank);
    }
    if pending.is_empty() {
        return false;
    }
    // Model text goes straight to stdout here, with no ratatui buffer in
    // between, so the sanitiser is the only thing standing between a hostile
    // segment and the user's terminal. It runs whether or not stdout is a
    // TTY: a pipe can end in one too.
    let _ = write!(out, "{}", sanitize::sanitize_text(&std::mem::take(pending)));
    let _ = out.flush();
    true
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    use agent::{AgentErrorSource, AgentEvent};
    use tokio::sync::mpsc;

    /// `-m` takes a configured provider's name, spaces included (the shell
    /// delivers `"Work OpenAI:gpt-5.5"` as one argument), and ids keep their
    /// own colons.
    #[test]
    fn the_model_flag_accepts_a_provider_name_with_spaces() {
        let cli = Cli::try_parse_from(["lulu", "-m", "Work OpenAI:gpt-5.5"]).unwrap();
        let model = cli.model.expect("a model");
        assert_eq!(model.provider.as_str(), "Work OpenAI");
        assert_eq!(model.id, "gpt-5.5");
        let ollama = parse_model_id("Local Ollama:qwen2.5-coder:14b").unwrap();
        assert_eq!(ollama.id, "qwen2.5-coder:14b");
        let error = parse_model_id("bad/name:m").unwrap_err();
        assert!(error.contains("bad/name"), "{error}");
    }

    #[test]
    fn raw_stream_capture_is_wired_only_when_opted_in() {
        assert!(raw_stream_sink(&agent::config::LoggerSettings::default()).is_none());
        let on = agent::config::LoggerSettings {
            capture_raw_streams: Some(true),
            ..Default::default()
        };
        assert!(raw_stream_sink(&on).is_some());
    }

    /// The welcome's languages: what the walk found, and none without a
    /// walk, after a failed one, or past the wait.
    #[tokio::test(start_paused = true)]
    async fn the_welcome_waits_for_its_languages_only_so_long() {
        let (found_tx, found) = tokio::sync::oneshot::channel();
        found_tx.send(vec!["rust".to_string()]).unwrap();
        assert_eq!(welcome_languages(Some(found)).await, ["rust"]);
        assert!(welcome_languages(None).await.is_empty());
        let (failed_tx, failed) = tokio::sync::oneshot::channel::<Vec<String>>();
        drop(failed_tx);
        assert!(welcome_languages(Some(failed)).await.is_empty());
        let (_slow_tx, slow) = tokio::sync::oneshot::channel::<Vec<String>>();
        assert!(welcome_languages(Some(slow)).await.is_empty());
    }

    /// A walk still running at quit never holds the runtime (and so the
    /// process) open, and its result still arrives when it ends.
    #[test]
    fn the_languages_walk_never_holds_the_runtime_open() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let walk = runtime
            .block_on(async {
                spawn_languages_walk(move || {
                    let _ = release_rx.recv();
                    vec!["rust".to_string()]
                })
            })
            .expect("the walk thread starts");
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(runtime);
            let _ = dropped_tx.send(());
        });
        let dropped = dropped_rx.recv_timeout(std::time::Duration::from_secs(10));
        release_tx.send(()).unwrap();
        assert!(dropped.is_ok(), "the runtime waited for the walk");
        assert_eq!(walk.blocking_recv().unwrap(), ["rust"]);
    }

    #[tokio::test]
    async fn headless_modes_surface_termination_instead_of_waiting_forever() {
        let signal = run_headless_until_termination(
            std::future::pending::<()>(),
            std::future::ready(runtime::terminal::TerminationSignal::Interrupt),
        )
        .await
        .unwrap_err();

        assert_eq!(signal.exit_code(), 130);
    }

    #[tokio::test]
    async fn completed_headless_mode_wins_when_result_and_signal_are_ready() {
        let result = run_headless_until_termination(
            std::future::ready(42),
            std::future::ready(runtime::terminal::TerminationSignal::Interrupt),
        )
        .await;

        assert_eq!(result, Ok(42));
    }

    #[test]
    fn one_shot_deltas_are_printed_without_terminal_controls() {
        // `run_one_shot` prints each `TextDelta` through this helper with no
        // ratatui buffer in front of stdout, TTY or not.
        let delta = "step 1\x1b]0;owned\x07 done\x1b[2J\r\n\u{202e}next\ttab";
        assert_eq!(
            sanitize::sanitize_text(delta),
            "step 1]0;owned done[2J\nnext\ttab"
        );
        // A clean delta is passed through untouched (and unallocated).
        assert!(matches!(
            sanitize::sanitize_text("plain\n"),
            std::borrow::Cow::Borrowed("plain\n")
        ));
    }

    #[test]
    fn boot_notices_leave_main_without_terminal_controls() {
        let notices = clean_notices(vec![
            "/tmp/a\x1b]0;x\x07b/.lulu/config.yaml sets telemetry.enabled".to_string(),
            "plain notice".to_string(),
        ]);
        assert_eq!(
            notices,
            [
                "/tmp/a]0;xb/.lulu/config.yaml sets telemetry.enabled",
                "plain notice"
            ]
        );
    }

    /// The io capability works in the start folder's project: the folder
    /// first, then the project's other sources; a folder no entry names
    /// works alone, as before projects.
    #[test]
    fn the_io_capability_works_in_the_start_folders_sources() {
        let (primary, source) = (
            tempfile::tempdir().expect("a primary"),
            tempfile::tempdir().expect("a source"),
        );
        let mut global = agent::Config::default();
        global.projects.push(agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![primary.path().to_path_buf(), source.path().to_path_buf()],
            guides: None,
        });
        let dirs = |cwd: &std::path::Path| {
            project_io(&global, cwd)
                .expect("an io capability")
                .workspace_dirs()
                .expect("io names its folders")
        };
        assert_eq!(
            dirs(primary.path()),
            [primary.path().to_path_buf(), source.path().to_path_buf()]
        );
        let alone = tempfile::tempdir().expect("a folder with no project");
        assert_eq!(dirs(alone.path()), [alone.path().to_path_buf()]);
        assert_eq!(
            dirs(source.path()),
            [source.path().to_path_buf()],
            "another project's source finds nothing"
        );
    }

    #[test]
    fn worktree_starts_a_session_and_goes_with_no_subcommand_or_saved_session() {
        let plain = Cli::try_parse_validated_from(["lulu", "--worktree"]).expect("a start");
        assert!(plain.worktree);
        assert!(
            !Cli::try_parse_validated_from(["lulu"])
                .expect("a start")
                .worktree
        );
        let one_shot = Cli::try_parse_validated_from(["lulu", "--worktree", "-1", "hi"])
            .expect("a one-shot in a worktree");
        assert!(one_shot.worktree && one_shot.one_shot.is_some());
        for bad in [
            vec!["lulu", "--worktree", "acp"],
            vec!["lulu", "--worktree", "engine", "check"],
            vec!["lulu", "--worktree", "--session", "abc"],
        ] {
            assert!(
                Cli::try_parse_validated_from(bad.clone()).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn application_shutdown_timeout_preserves_initial_signal_code() {
        use runtime::terminal::TerminationSignal;

        assert_eq!(application_shutdown_timeout_exit_code(None), 1);
        assert_eq!(
            application_shutdown_timeout_exit_code(Some(TerminationSignal::Hangup)),
            129
        );
        assert_eq!(
            application_shutdown_timeout_exit_code(Some(TerminationSignal::Interrupt)),
            130
        );
        assert_eq!(
            application_shutdown_timeout_exit_code(Some(TerminationSignal::Terminate)),
            143
        );
    }

    #[test]
    fn model_accepts_supported_ids_in_both_positions() {
        // A bare name is REJECTED now — it used to silently mean Anthropic.
        assert!(Cli::try_parse_validated_from(["lulu", "--model", "claude-local"]).is_err());

        let acp = Cli::try_parse_validated_from(["lulu", "acp", "--model", "openai:gpt-5"])
            .expect("the global model option works after the ACP subcommand");
        assert_eq!(acp.model, Some("openai:gpt-5".parse().unwrap()));
        assert!(matches!(acp.command, Some(Command::Acp)));
    }

    #[test]
    fn model_rejects_an_invalid_provider_name_and_an_empty_id() {
        // Any valid name is a provider (it is resolved against the config when
        // the model is used), so `groq:llama` parses.
        assert!(Cli::try_parse_validated_from(["lulu", "--model", "groq:llama"]).is_ok());
        for model in ["bad/name:llama", "openai:", "model with spaces"] {
            let error = Cli::try_parse_validated_from(["lulu", "--model", model])
                .expect_err("invalid model syntax must fail during CLI parsing");
            assert_eq!(error.kind(), ErrorKind::ValueValidation);
            assert_eq!(error.exit_code(), 2);
        }
    }

    #[test]
    fn acp_rejects_one_shot_and_session_modes() {
        for args in [
            vec!["lulu", "--one-shot", "hello", "acp"],
            vec!["lulu", "--session", "saved-id", "acp"],
        ] {
            let error = Cli::try_parse_validated_from(args)
                .expect_err("ACP must not silently override another launch mode");
            assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
            assert_eq!(error.exit_code(), 2);
            assert!(error.to_string().contains("cannot be used with"));
        }
    }

    #[test]
    fn permission_mode_parses_every_mode_and_needs_one_shot() {
        for mode in capability_permission::Mode::ALL {
            let cli = Cli::try_parse_validated_from([
                "lulu",
                "--permission-mode",
                mode.as_str(),
                "-1",
                "hello",
            ])
            .expect("every permission mode parses with --one-shot");
            assert_eq!(cli.permission_mode, Some(mode));
        }

        let unknown =
            Cli::try_parse_validated_from(["lulu", "--permission-mode", "yolo", "-1", "x"])
                .expect_err("an unknown mode is rejected");
        assert_eq!(unknown.kind(), ErrorKind::ValueValidation);
        assert!(unknown.to_string().contains("manual, auto, bypass"));

        let alone = Cli::try_parse_validated_from(["lulu", "--permission-mode", "manual"])
            .expect_err("the flag only applies to a one-shot run");
        assert_eq!(alone.kind(), ErrorKind::MissingRequiredArgument);
    }

    #[tokio::test]
    async fn a_one_shot_permission_mode_is_set_on_its_session_before_the_turn() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let agent = tokio::spawn(async move {
            let Some(AgentOp::SetSessionSetting {
                session_id,
                name,
                value,
                reply,
            }) = op_rx.recv().await
            else {
                panic!("expected SetSessionSetting");
            };
            let _ = reply.send(Ok(value.clone()));
            (session_id, name, value)
        });

        set_one_shot_permission_mode(&op_tx, "one-shot-id", capability_permission::Mode::Manual)
            .await
            .expect("the agent accepted the mode");
        let (session_id, name, value) = agent.await.expect("the agent task");
        assert_eq!(session_id, "one-shot-id");
        assert_eq!(name, capability_permission::MODE_SETTING);
        assert_eq!(value, "manual");
    }

    #[tokio::test]
    async fn a_rejected_one_shot_permission_mode_fails_the_run() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        tokio::spawn(async move {
            if let Some(AgentOp::SetSessionSetting { reply, .. }) = op_rx.recv().await {
                let _ = reply.send(Err("no permission capability is loaded".to_string()));
            }
        });

        let error = set_one_shot_permission_mode(
            &op_tx,
            "one-shot-id",
            capability_permission::Mode::Bypass,
        )
        .await
        .expect_err("a rejected mode stops the one-shot run");
        let message = error.to_string();
        assert!(message.contains("`bypass` was not applied"), "{message}");
        assert!(
            message.contains("no permission capability is loaded"),
            "{message}"
        );

        let (closed_tx, closed_rx) = mpsc::channel(1);
        drop(closed_rx);
        let error =
            set_one_shot_permission_mode(&closed_tx, "id", capability_permission::Mode::Manual)
                .await
                .expect_err("a stopped agent fails the run");
        assert!(error.to_string().contains("the agent stopped"));
    }

    #[test]
    fn one_shot_accepts_a_hyphen_leading_prompt() {
        let cli = Cli::try_parse_validated_from(["lulu", "--one-shot", "--summarize"])
            .expect("prompt text beginning with a hyphen is data, not another option");
        assert_eq!(cli.one_shot.as_deref(), Some("--summarize"));
    }

    /// `lulu engine check` takes the global `-m` for its model, its own
    /// `--base-url`, `--record` and `--efforts` (off unless asked).
    #[test]
    fn engine_check_parses_its_options_and_the_global_model() {
        let cli = Cli::try_parse_validated_from([
            "lulu",
            "-m",
            "openai:qwen3",
            "engine",
            "check",
            "--base-url",
            "http://127.0.0.1:8080/v1",
            "--record",
            "fixtures",
            "--efforts",
        ])
        .expect("a full engine check");
        assert_eq!(cli.model.map(|model| model.id), Some("qwen3".to_string()));
        let Some(Command::Engine(EngineCommand::Check {
            base_url,
            record,
            efforts,
        })) = cli.command
        else {
            panic!("the engine check command");
        };
        assert_eq!(base_url.as_deref(), Some("http://127.0.0.1:8080/v1"));
        assert_eq!(record, Some(std::path::PathBuf::from("fixtures")));
        assert!(efforts);
        let plain = Cli::try_parse_validated_from(["lulu", "engine", "check"]).expect("a check");
        let Some(Command::Engine(EngineCommand::Check { efforts, .. })) = plain.command else {
            panic!("the engine check command");
        };
        assert!(!efforts, "the sweep costs tokens: only when asked");
        assert!(
            Cli::try_parse_validated_from(["lulu", "--session", "s", "engine", "check"]).is_err()
        );
    }

    /// `lulu keys forget` takes its own `--service`, `--yes` and the providers
    /// as typed names; `--home` is the global option; a session or a one-shot
    /// prompt does not mix with it.
    #[test]
    fn keys_forget_parses_its_options_and_provider_names() {
        let cli = Cli::try_parse_validated_from([
            "lulu",
            "--home",
            "/sandbox",
            "keys",
            "forget",
            "-y",
            "--service",
            "lulu-coding-agent:/sandbox",
            "Local Ollama",
            "anthropic",
        ])
        .expect("a full keys forget");
        assert_eq!(cli.home, Some(std::path::PathBuf::from("/sandbox")));
        let Some(Command::Keys(KeysCommand::Forget {
            service,
            yes,
            providers,
        })) = cli.command
        else {
            panic!("the keys forget command");
        };
        assert_eq!(service.as_deref(), Some("lulu-coding-agent:/sandbox"));
        assert!(yes);
        let (providers, accounts) = keys_forget::split_named(&providers);
        let names: Vec<&str> = providers.iter().map(agent::ProviderName::as_str).collect();
        assert_eq!(names, ["Local Ollama", "anthropic"]);
        assert!(accounts.is_empty());
        for bad in [
            vec!["lulu", "keys", "forget", "a:b"],
            vec!["lulu", "--session", "s", "keys", "forget"],
            vec!["lulu", "-1", "hi", "keys", "forget"],
            vec!["lulu", "-m", "openai:x", "keys", "forget"],
            vec!["lulu", "keys"],
        ] {
            assert!(
                Cli::try_parse_validated_from(bad.clone()).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn help_is_concise_and_acp_discovers_the_global_model_option() {
        let root_help = Cli::command().term_width(72).render_help().to_string();
        assert!(root_help.contains("acp     Run as an ACP agent over stdio"));
        assert!(root_help.contains("engine  Check the server behind a provider"));
        assert!(root_help.contains("keys    Manage the provider keys and server secrets kept in"));
        assert!(!root_help.contains("JSON-RPC server"));
        assert!(root_help.lines().all(|line| line.chars().count() <= 72));

        let error = Cli::try_parse_from(["lulu", "acp", "--help"])
            .expect_err("help exits through clap's display-help result");
        // Read with its line breaks folded: clap wraps the help to the terminal,
        // stdin's when the output is a file, and a narrow one splits the sentence.
        let acp_help = error
            .to_string()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(acp_help.contains("Agent Client Protocol JSON-RPC server"));
        assert!(acp_help.contains("--model <MODEL>"));
    }

    #[tokio::test]
    async fn one_shot_reports_agent_errors() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(4);
        event_tx
            .send(AgentEvent::Error {
                message: "provider unavailable".to_string(),
                source: AgentErrorSource::Run,
            })
            .await
            .unwrap();

        let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
            .await
            .expect_err("agent error must make one-shot fail");
        // The title every frontend shows (§9.10), then the cause.
        assert_eq!(
            error.to_string(),
            format!("{}: provider unavailable", Problem::Failed.title())
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));

        // A session-layer failure is `Lulu could not run the turn`.
        let (event_tx, mut event_rx) = mpsc::channel(4);
        event_tx
            .send(AgentEvent::Error {
                message: "the conversation will not load".to_string(),
                source: AgentErrorSource::Agent,
            })
            .await
            .unwrap();
        let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
            .await
            .expect_err("a session-layer error must make one-shot fail");
        assert!(error
            .to_string()
            .starts_with(&format!("{}: ", Problem::NotRun.title())));

        // A server out of memory is `The server ran out of memory`, then the
        // server's words.
        let (event_tx, mut event_rx) = mpsc::channel(4);
        event_tx
            .send(AgentEvent::Error {
                message: "Model does not fit under the dynamic memory ceiling".to_string(),
                source: AgentErrorSource::OutOfMemory,
            })
            .await
            .unwrap();
        let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
            .await
            .expect_err("a server out of memory must make one-shot fail");
        assert_eq!(
            error.to_string(),
            "The server ran out of memory: Model does not fit under the dynamic memory ceiling"
        );
    }

    /// One-shot has nobody to ask: it answers every approval `Unattended`
    /// (never a person's `Deny`), even one that offers an allow for the
    /// session, and the turn goes on to its answer.
    #[tokio::test]
    async fn one_shot_denies_every_approval() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::ApprovalRequest {
                approval_id: 3,
                tool_name: "bash".to_string(),
                label: agent::capabilities_core::tool_label(
                    "bash",
                    &serde_json::json!({"command": "cargo test"}),
                ),
                args: serde_json::json!({"command": "cargo test"}),
                call_id: "c1".to_string(),
                session_rule: Some("cargo test".to_string()),
                findings: Vec::new(),
            },
            AgentEvent::TextDelta {
                data: "It was denied.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "one-shot".to_string(),
            "run the tests".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a denied call still ends the turn");
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(
            op_rx.recv().await,
            Some(AgentOp::ApprovalResponse {
                approval_id: 3,
                answer: agent::ApprovalAnswer::Unattended,
            })
        ));
        assert_eq!(String::from_utf8(out).unwrap(), "It was denied.\n");
    }

    /// `/retry` asks the agent to run the session's last question again; the
    /// turn it runs prints like any other.
    #[tokio::test]
    async fn one_shot_retry_runs_the_last_question_again() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(4);
        for event in [
            AgentEvent::TextDelta {
                data: "the answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "20260926-retry".to_string(),
            " /retry ".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the retried turn answers");
        assert_eq!(String::from_utf8(out).unwrap(), "the answer\n");
        assert!(matches!(
            op_rx.recv().await,
            Some(AgentOp::Retry { session_id }) if session_id == "20260926-retry"
        ));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }

    /// A call being written is not the answer: stdout holds the text before
    /// it and after it, nothing of the call, and nothing reaches `err`.
    #[tokio::test]
    async fn one_shot_prints_nothing_for_a_call_being_written() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::TextDelta {
                data: "Looking.".to_string(),
            },
            AgentEvent::ToolCalling {
                verb: Some("Read".to_string()),
            },
            AgentEvent::ToolCalling { verb: None },
            AgentEvent::TextDelta {
                data: " Done.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "look".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the turn answers");
        assert_eq!(String::from_utf8(out).unwrap(), "Looking. Done.\n");
        assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    }

    /// A model's newline before each tool call is not the answer: stdout
    /// starts with the answer's first word (#759). White space after the
    /// answer has begun is the model's own and is kept.
    #[tokio::test]
    async fn one_shot_prints_no_blank_segment_before_the_answer() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let call = |id: &str| AgentEvent::ToolStart {
            label: registration::label_of("read", &serde_json::json!({"path": "a.rs"})),
            name: "read".to_string(),
            args: serde_json::json!({"path": "a.rs"}),
            call_id: id.to_string(),
        };
        let text = |data: &str| AgentEvent::TextDelta {
            data: data.to_string(),
        };
        for event in [
            text("\n"),
            call("call_1"),
            text("\n\n"),
            call("call_2"),
            text("\n\nThe file has"),
            call("call_3"),
            text("\n"),
            call("call_4"),
            text(" 12 bytes."),
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "count".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the turn answers");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "The file has\n 12 bytes.\n"
        );
        assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    }

    /// Only the blank lines go: the answer's first line keeps its indentation
    /// (an indented code block), and a segment of spaces alone prints nothing.
    #[test]
    fn a_first_segment_loses_its_blank_lines_and_keeps_its_indent() {
        let printed = |text: &str, started: bool| {
            let mut out = Vec::new();
            let wrote = print_segment(&mut out, &mut text.to_string(), started);
            (String::from_utf8(out).unwrap(), wrote)
        };
        assert_eq!(
            printed("\n \n    code", false),
            ("    code".to_string(), true)
        );
        assert_eq!(printed("    code", false), ("    code".to_string(), true));
        assert_eq!(printed("  \n\t", false), (String::new(), false));
        assert_eq!(printed("  ", false), (String::new(), false));
        assert_eq!(printed("\n next", true), ("\n next".to_string(), true));
    }

    #[tokio::test]
    async fn one_shot_waits_for_true_idle_after_output_done() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(4);
        event_tx
            .send(AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            })
            .await
            .unwrap();
        event_tx.send(AgentEvent::TurnIdle).await.unwrap();

        run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
            .await
            .expect("idle boundary completes one-shot");
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }

    #[tokio::test]
    async fn one_shot_prints_only_the_accepted_answer() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        for event in [
            AgentEvent::TextDelta {
                data: "Let me ".to_string(),
            },
            AgentEvent::TextDelta {
                data: "look.\n".to_string(),
            },
            AgentEvent::ToolStart {
                label: registration::label_of("read", &serde_json::json!({"path": "a.rs"})),
                name: "read".to_string(),
                args: serde_json::json!({"path": "a.rs"}),
                call_id: "call_1".to_string(),
            },
            AgentEvent::TextDelta {
                data: "draft".to_string(),
            },
            AgentEvent::DraftRejected {
                capability: "grounding".to_string(),
                reason: "unsupported\nmore detail".to_string(),
                draft_solid_bytes: None,
            },
            AgentEvent::TextDelta {
                data: "answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a rejection is a notice, not a failure");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Let me look.\nanswer\n",
            "stdout carries the answer, never the draft"
        );
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "↻ grounding rejected this draft: unsupported\n"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }

    /// A reply cut at the length limit and continued keeps its first part when
    /// the continuation is stopped for thinking too long (#319): only the
    /// stopped stream is the draft, so stdout carries the whole reply, joined.
    #[tokio::test]
    async fn one_shot_keeps_the_earlier_reply_when_its_continuation_is_cut() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        for event in [
            AgentEvent::TextDelta {
                data: "Hello wor".to_string(),
            },
            AgentEvent::TextDelta {
                data: "ld draft".to_string(),
            },
            AgentEvent::DraftRejected {
                capability: "lulu".to_string(),
                reason: "the reply was stopped while the model was still thinking".to_string(),
                draft_solid_bytes: Some(7),
            },
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
                recovery: agent::ThinkingRecovery::ReasoningOff,
            },
            AgentEvent::TextDelta {
                data: "ld!".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a rejection is a notice, not a failure");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Hello world!\n",
            "the earlier reply stands, the stopped stream's text does not"
        );
        assert!(
            String::from_utf8(err)
                .unwrap()
                .starts_with("↻ lulu rejected this draft"),
            "the draft is a notice on stderr"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }

    /// How far a rejected reply reaches is the transcript's: all the text
    /// since the last call, though the call's step settled between its pieces.
    #[tokio::test]
    async fn one_shot_drops_all_the_text_since_the_call_when_the_reply_is_rejected() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let args = serde_json::json!({ "path": "a.rs" });
        for event in [
            AgentEvent::TextDelta {
                data: "Before the call.\n\n".to_string(),
            },
            AgentEvent::ToolStart {
                label: registration::label_of("read", &args),
                name: "read".to_string(),
                args,
                call_id: "c1".to_string(),
            },
            AgentEvent::TextDelta {
                data: "partial".to_string(),
            },
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: r#"{"code":"ok","data":{"lines":1}}"#.to_string(),
                held: None,
            },
            AgentEvent::TextDelta {
                data: " draft".to_string(),
            },
            AgentEvent::DraftRejected {
                capability: "grounding".to_string(),
                reason: "unsupported".to_string(),
                draft_solid_bytes: None,
            },
            AgentEvent::TextDelta {
                data: "Final.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a rejection is a notice, not a failure");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Before the call.\n\nFinal.\n"
        );
    }

    /// The agent going away judges nothing: the answer held back is not
    /// printed, only the failure.
    #[tokio::test]
    async fn one_shot_prints_nothing_it_held_when_the_agent_goes_away() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        event_tx
            .send(AgentEvent::TextDelta {
                data: "a draft the gate may still reject".to_string(),
            })
            .await
            .unwrap();
        drop(event_tx);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let error = run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect_err("the agent went away");
        assert!(error.to_string().starts_with(Problem::AgentGone.title()));
        assert!(out.is_empty(), "{:?}", String::from_utf8(out));
    }

    /// The first part of a continued reply is provisional: a gate that then
    /// rejects the whole reply takes it back with the rest (#319), so stdout
    /// carries only the rewrite.
    #[tokio::test]
    async fn one_shot_takes_back_the_earlier_reply_when_the_whole_reply_is_rejected() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        for event in [
            AgentEvent::TextDelta {
                data: "Hello wor".to_string(),
            },
            AgentEvent::TextDelta {
                data: "ld draft".to_string(),
            },
            AgentEvent::DraftRejected {
                capability: "lulu".to_string(),
                reason: "the reply was stopped while the model was still thinking".to_string(),
                draft_solid_bytes: Some(7),
            },
            AgentEvent::TextDelta {
                data: "ld!".to_string(),
            },
            AgentEvent::DraftRejected {
                capability: "grounding".to_string(),
                reason: "unsupported".to_string(),
                draft_solid_bytes: None,
            },
            AgentEvent::TextDelta {
                data: "Rewritten.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a rejection is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "Rewritten.\n");
        assert_eq!(String::from_utf8(err).unwrap().lines().count(), 2);
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }

    /// Text, a thought, more text, a repeat-cut notice, a prompt-cut notice, then
    /// a rejection (#318): no piece reaches stdout, only the accepted answer.
    #[tokio::test]
    async fn one_shot_drops_a_draft_split_by_a_thought_or_a_notice() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(32);
        for event in [
            AgentEvent::TextDelta {
                data: "First.".to_string(),
            },
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
            AgentEvent::TextDelta {
                data: "Second.LOOP".to_string(),
            },
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 4,
            },
            AgentEvent::TextDelta {
                data: "Third.".to_string(),
            },
            AgentEvent::PromptCut {
                expected: 9_100,
                reported: 4_000,
            },
            AgentEvent::DraftRejected {
                capability: "grounding".to_string(),
                reason: "unsupported".to_string(),
                draft_solid_bytes: None,
            },
            AgentEvent::TextDelta {
                data: "Final.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a rejection is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "Final.\n");
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }

    /// A silent cut is the shared notice on stderr; stdout keeps only the
    /// answer.
    #[tokio::test]
    async fn one_shot_names_a_silent_cut_on_stderr() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::PromptCut {
                expected: 9_100,
                reported: 4_000,
            },
            AgentEvent::TextDelta {
                data: "answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a cut is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "→ The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit\n"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    }

    /// A thinking cut-off is named on stderr with the shared words, never in
    /// the answer on stdout.
    #[tokio::test]
    async fn one_shot_names_a_thinking_cut_off_on_stderr() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
                recovery: agent::ThinkingRecovery::ReasoningOff,
            },
            AgentEvent::TextDelta {
                data: "answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a cut-off is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn\n"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    }

    /// A thought stopped for repeating itself is named on stderr with the
    /// shared words, never in the answer on stdout.
    #[tokio::test]
    async fn one_shot_names_a_repeating_thought_on_stderr() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::ThinkingRepeat {
                thought: 1_200,
                looped: 300,
                recovery: agent::ThinkingRecovery::ReasoningOff,
            },
            AgentEvent::TextDelta {
                data: "answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a stopped thought is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking\n"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    }

    /// A thought stopped where the engine has no off switch says the model
    /// was told, on stderr, never in the answer on stdout.
    #[tokio::test]
    async fn one_shot_names_a_stopped_thought_the_model_was_told_of_on_stderr() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::ThinkingRepeat {
                thought: 1_200,
                looped: 300,
                recovery: agent::ThinkingRecovery::Told,
            },
            AgentEvent::TextDelta {
                data: "answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a stopped thought is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer\n"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    }

    /// A repeating reply that was stopped is named on stderr with the shared
    /// words, never in the answer on stdout.
    #[tokio::test]
    async fn one_shot_names_a_repeat_cut_on_stderr() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::TextDelta {
                data: "answerLOOP".to_string(),
            },
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 4,
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a repeat cut is a notice, not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped\n"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    }

    /// One-shot shows no steps (§9.6 is the TUI's and the editor's): a tool
    /// call's raw id reaches neither stdout, which a script takes as the
    /// answer, nor stderr; the steps' words stay off both too.
    #[tokio::test]
    async fn one_shot_never_prints_a_tool_id_or_a_step() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let calls = [
            ("repo_map", serde_json::json!({ "path": "." })),
            ("detect_languages", serde_json::json!({})),
        ];
        for (at, (name, args)) in calls.iter().enumerate() {
            let call_id = format!("call_{at}");
            event_tx
                .send(AgentEvent::ToolStart {
                    label: registration::label_of(name, args),
                    name: (*name).to_string(),
                    args: args.clone(),
                    call_id: call_id.clone(),
                })
                .await
                .unwrap();
            event_tx
                .send(AgentEvent::ToolEnd {
                    call_id,
                    result: r#"{"code":"ok","summary":"done"}"#.to_string(),
                    held: None,
                })
                .await
                .unwrap();
        }
        for event in [
            AgentEvent::TextDelta {
                data: "A Rust workspace.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "what is this?".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the turn finishes");
        assert_eq!(String::from_utf8(out).unwrap(), "A Rust workspace.\n");
        let err = String::from_utf8(err).unwrap();
        for word in ["repo_map", "detect_languages", "Map", "Detect"] {
            assert!(!err.contains(word), "{word}: {err:?}");
        }
    }

    /// A clamped `bash` result (`truncated`, its output cut to a head and a
    /// tail) is a step like any other: stdout carries only the answer, and
    /// stderr none of the step's words, as for a whole result.
    #[tokio::test]
    async fn one_shot_shows_a_clamped_bash_result_as_no_step() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        let args = serde_json::json!({ "command": "seq 1 6000" });
        event_tx
            .send(AgentEvent::ToolStart {
                label: registration::label_of("bash", &args),
                name: "bash".to_string(),
                args,
                call_id: "call_0".to_string(),
            })
            .await
            .unwrap();
        event_tx
            .send(AgentEvent::ToolEnd {
                call_id: "call_0".to_string(),
                result: r#"{"code":"truncated","summary":"exit=0: 1","data":{"exit":0,"output":"1\n…[9000 chars omitted]…\n6000","truncated":true,"total_bytes":25000}}"#
                    .to_string(),
                held: None,
            })
            .await
            .unwrap();
        for event in [
            AgentEvent::TextDelta {
                data: "The count ends at 6000.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "count to 6000".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the turn finishes");
        assert_eq!(String::from_utf8(out).unwrap(), "The count ends at 6000.\n");
        let err = String::from_utf8(err).unwrap();
        for word in ["bash", "Run", "omitted"] {
            assert!(!err.contains(word), "{word}: {err:?}");
        }
    }

    /// Every event variant goes through the one-shot drain without a panic.
    /// The drain names every variant, so a new one fails to compile there
    /// until it has a place; the names below list them all once. Only the
    /// answer reaches stdout, and an approval is denied.
    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    async fn every_event_variant_has_its_place_in_one_shot() {
        let events = vec![
            AgentEvent::TextDelta {
                data: "Answer.".to_string(),
            },
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
            AgentEvent::ToolStart {
                name: "read".to_string(),
                label: registration::label_of("read", &serde_json::json!({})),
                args: serde_json::json!({}),
                call_id: "c1".to_string(),
            },
            AgentEvent::ToolArgsRewritten {
                call_id: "c1".to_string(),
                label: registration::label_of("read", &serde_json::json!({"path": "b"})),
                args: serde_json::json!({"path": "b"}),
            },
            AgentEvent::HookRunning {
                label: Some("Checking the call".to_string()),
            },
            AgentEvent::ToolCalling {
                verb: Some("Read".to_string()),
            },
            AgentEvent::StreamQuiet {
                quiet_ms: Some(12_000),
            },
            AgentEvent::ToolProgress {
                call_id: "c1".to_string(),
                chunk: "a line the command printed\n".to_string(),
                spent: false,
            },
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: "{}".to_string(),
                held: None,
            },
            AgentEvent::DraftRejected {
                capability: "grounding".to_string(),
                reason: "unsupported".to_string(),
                draft_solid_bytes: None,
            },
            AgentEvent::RequestStart {
                n: 1,
                model: "m".to_string(),
                sent: std::sync::Arc::new(agent::sent::RequestSent::of_system("sys")),
            },
            AgentEvent::RequestEnd {
                n: 1,
                ending: agent::RequestEnding::Answered,
                usage: agent::model::Usage::default(),
                cache_reported: true,
                usage_reported: false,
                first_token_ms: Some(5),
                stop: None,
                broke: None,
            },
            AgentEvent::UsageUpdate {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
            AgentEvent::Compacted {
                before: 4,
                after: 2,
                in_turn: false,
                summary: None,
            },
            AgentEvent::Compacting,
            AgentEvent::PromptCut {
                expected: 9,
                reported: 4,
            },
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
                recovery: agent::ThinkingRecovery::ReasoningOff,
            },
            AgentEvent::ThinkingRepeat {
                thought: 1_200,
                looped: 300,
                recovery: agent::ThinkingRecovery::ReasoningOff,
            },
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 2_400,
            },
            AgentEvent::ContextUsage {
                used_tokens: 1,
                window_tokens: 2,
                split: agent::ContextSplit::default(),
            },
            AgentEvent::SlashCommandsUpdated {
                commands: Vec::new(),
            },
            AgentEvent::SessionSaved {
                session_id: "s".to_string(),
            },
            AgentEvent::SessionSettingChanged {
                session_id: "s".to_string(),
                name: "effort".to_string(),
                value: "high".to_string(),
                was: None,
            },
            AgentEvent::SessionCleared,
            AgentEvent::Nudged {
                kind: agent::NudgeKind::EmptyReply,
                text: Some("Your last reply was empty.".into()),
                calls: Vec::new(),
            },
            AgentEvent::Shed {
                n: 2,
                results: 1,
                tokens: 100,
                calls: Vec::new(),
            },
            AgentEvent::ModelChanged {
                was: None,
                is: None,
            },
            AgentEvent::ToolsChanged {
                added: vec!["bash".into()],
                removed: Vec::new(),
                changed: Vec::new(),
            },
            AgentEvent::WorkingSetChanged {
                session_id: "s".to_string(),
                change: agent::capabilities_core::ChangeEvent {
                    path: "a.rs".to_string(),
                    file: None,
                },
            },
            AgentEvent::ApprovalRequest {
                approval_id: 7,
                tool_name: "bash".to_string(),
                label: agent::capabilities_core::tool_label("bash", &serde_json::json!({})),
                args: serde_json::json!({}),
                call_id: "c2".to_string(),
                session_rule: None,
                findings: Vec::new(),
            },
            AgentEvent::TextDelta {
                data: "Final.".to_string(),
            },
            AgentEvent::TurnIncomplete {
                ending: agent::TurnIncomplete {
                    reason: agent::IncompleteReason::Stalled,
                    promised: String::new(),
                    recovery_spent: false,
                },
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::Error {
                message: "boom".to_string(),
                source: AgentErrorSource::Run,
            },
        ];
        let mut names: Vec<&str> = events
            .iter()
            .map(|event| match event {
                AgentEvent::TextDelta { .. } => "TextDelta",
                AgentEvent::ThinkingDelta { .. } => "ThinkingDelta",
                AgentEvent::ToolStart { .. } => "ToolStart",
                AgentEvent::ToolArgsRewritten { .. } => "ToolArgsRewritten",
                AgentEvent::ToolCalling { .. } => "ToolCalling",
                AgentEvent::HookRunning { .. } => "HookRunning",
                AgentEvent::StreamQuiet { .. } => "StreamQuiet",
                AgentEvent::ToolProgress { .. } => "ToolProgress",
                AgentEvent::ToolEnd { .. } => "ToolEnd",
                AgentEvent::DraftRejected { .. } => "DraftRejected",
                AgentEvent::TurnIncomplete { .. } => "TurnIncomplete",
                AgentEvent::RequestStart { .. } => "RequestStart",
                AgentEvent::RequestEnd { .. } => "RequestEnd",
                AgentEvent::UsageUpdate { .. } => "UsageUpdate",
                AgentEvent::Done { .. } => "Done",
                AgentEvent::TurnIdle => "TurnIdle",
                AgentEvent::Error { .. } => "Error",
                AgentEvent::Compacted { .. } => "Compacted",
                AgentEvent::Compacting => "Compacting",
                AgentEvent::PromptCut { .. } => "PromptCut",
                AgentEvent::ThinkingCut { .. } => "ThinkingCut",
                AgentEvent::ThinkingRepeat { .. } => "ThinkingRepeat",
                AgentEvent::RepeatCut { .. } => "RepeatCut",
                AgentEvent::ContextUsage { .. } => "ContextUsage",
                AgentEvent::SlashCommandsUpdated { .. } => "SlashCommandsUpdated",
                AgentEvent::SessionSaved { .. } => "SessionSaved",
                AgentEvent::SessionSettingChanged { .. } => "SessionSettingChanged",
                AgentEvent::SessionSettingKept { .. } => "SessionSettingKept",
                AgentEvent::SessionReset { .. } => "SessionReset",
                AgentEvent::SessionCleared => "SessionCleared",
                AgentEvent::WorkingSetChanged { .. } => "WorkingSetChanged",
                AgentEvent::ApprovalRequest { .. } => "ApprovalRequest",
                AgentEvent::Nudged { .. } => "Nudged",
                AgentEvent::Shed { .. } => "Shed",
                AgentEvent::ModelChanged { .. } => "ModelChanged",
                AgentEvent::ToolsChanged { .. } => "ToolsChanged",
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 34, "one of each variant");

        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(events.len());
        for event in events {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "s".to_string(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await;
        assert_eq!(
            outcome.expect_err("the error ends it").to_string(),
            "The turn failed: boom"
        );
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(
            op_rx.recv().await,
            Some(AgentOp::ApprovalResponse { approval_id: 7, .. })
        ));
        let stdout = String::from_utf8(out).unwrap();
        assert!(
            stdout.contains("Answer."),
            "the answer reaches stdout: {stdout:?}"
        );
        assert!(
            !stdout.contains("hmm")
                && !stdout.contains("Final.")
                && !stdout.contains("the command printed"),
            "{stdout:?}"
        );
    }

    /// An incomplete turn never puts its narration on stdout (text before a
    /// tool call is still printed), and the run fails with the notice.
    #[tokio::test]
    async fn one_shot_fails_an_incomplete_turn_and_keeps_its_narration_off_stdout() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(16);
        for event in [
            AgentEvent::TextDelta {
                data: "Checking.".to_string(),
            },
            AgentEvent::ToolStart {
                label: registration::label_of("read", &serde_json::json!({"path": "a.rs"})),
                name: "read".to_string(),
                args: serde_json::json!({"path": "a.rs"}),
                call_id: "call_1".to_string(),
            },
            AgentEvent::TextDelta {
                data: "Let me read the remaining crates:".to_string(),
            },
            AgentEvent::TurnIncomplete {
                ending: agent::TurnIncomplete {
                    reason: agent::IncompleteReason::Stalled,
                    promised: "Let me read the remaining crates:".to_string(),
                    recovery_spent: false,
                },
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let error = run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect_err("an incomplete turn is not a successful one-shot");
        let ending = agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: "Let me read the remaining crates:".to_string(),
            recovery_spent: false,
        };
        assert_eq!(
            error.to_string(),
            format!(
                "{}: {}",
                Problem::incomplete(&ending).title(),
                ending.detail()
            )
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Checking.\n",
            "stdout never carries the narration"
        );
        assert!(err.is_empty());
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));

        // With nothing printed before it, stdout stays empty.
        let (event_tx, mut event_rx) = mpsc::channel(16);
        for event in [
            AgentEvent::TextDelta {
                data: "Let me look:".to_string(),
            },
            AgentEvent::TurnIncomplete {
                ending: agent::TurnIncomplete {
                    reason: agent::IncompleteReason::MaxTokens,
                    promised: String::new(),
                    recovery_spent: true,
                },
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let error = run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect_err("an incomplete turn is not a successful one-shot");
        assert!(out.is_empty(), "{:?}", String::from_utf8_lossy(&out));
        // The second strike fails with its problem, in the words every
        // frontend shows.
        let ending = agent::TurnIncomplete {
            reason: agent::IncompleteReason::MaxTokens,
            promised: String::new(),
            recovery_spent: true,
        };
        assert_eq!(
            error.to_string(),
            format!(
                "{}: {}",
                Problem::incomplete(&ending).title(),
                ending.detail()
            )
        );
        let title = ending.title();
        assert!(error.to_string().contains(title));
        // That title is the one `agent::present` gives every frontend.
        assert_eq!(
            title,
            Problem::Incomplete { again: true }.title(),
            "the second strike's title"
        );
    }

    /// One-shot `/status` prints the shared report, the model's engine and
    /// limits in the words `/model` and ACP's `/settings` use, and runs no
    /// turn.
    #[tokio::test]
    async fn one_shot_status_prints_the_engine_and_limits() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (_event_tx, mut event_rx) = mpsc::channel(4);
        let cfg = agent::config::Config::default();
        let gpt: agent::model::ModelRef = "openai:gpt-4o".parse().unwrap();
        let agent = tokio::spawn({
            let cfg = cfg.clone();
            let gpt = gpt.clone();
            async move {
                let Some(AgentOp::StatusSnapshot { reply, .. }) = op_rx.recv().await else {
                    panic!("a status snapshot, not a turn");
                };
                let report =
                    agent::status_report::status_report(&cfg, Some(&gpt), 0, Vec::new(), None, &[])
                        .await;
                let _ = reply.send(report);
                op_rx.recv().await.is_none()
            }
        });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "s-1".to_string(),
            "/status".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the status prints");
        drop(op_tx);
        assert!(agent.await.unwrap(), "no turn after the status");
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("## Limits"), "{out}");
        for field in ["Reply room", "Thinking allowance", "Tool result cap"] {
            assert!(out.contains(&format!("| {field} |")), "{field} in {out}");
        }
        let facts = agent::model_facts::ModelFacts::for_model(&gpt, &cfg);
        for row in agent::present::model_fact_rows(&facts) {
            assert!(
                out.contains(&format!("| {} | {} |", row.field, row.value)),
                "{} in {out}",
                row.field
            );
        }
        assert!(err.is_empty());
    }

    /// One-shot `/status` prints the `changed files` row the io capability
    /// contributes (#459), counting what the session's tools wrote.
    #[tokio::test]
    async fn one_shot_status_counts_the_files_the_session_wrote() {
        use agent::capabilities_core::{Capability, CapabilityContext};

        let workspace = tempfile::tempdir().unwrap();
        let io =
            capability_io::LocalIo::with_workspace(vec![workspace.path().to_path_buf()]).unwrap();
        let ctx = CapabilityContext::detached();
        let tools = io.tools();
        let write = tools.iter().find(|tool| tool.def.name == "write").unwrap();
        (write.handler)(
            ctx.clone(),
            serde_json::json!({"path": "note.txt", "content": "x\n"}),
        )
        .await
        .unwrap();

        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (_event_tx, mut event_rx) = mpsc::channel(4);
        let cfg = agent::config::Config::default();
        let agent = tokio::spawn(async move {
            let Some(AgentOp::StatusSnapshot { reply, .. }) = op_rx.recv().await else {
                panic!("a status snapshot, not a turn");
            };
            let report =
                agent::status_report::status_report(&cfg, None, 1, io.status_rows(&ctx), None, &[])
                    .await;
            let _ = reply.send(report);
        });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "s-1".to_string(),
            "/status".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("the status prints");
        agent.await.unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("| changed files | 1 (1 added) |"), "{out}");
        assert!(err.is_empty());
    }

    /// A compaction inside the turn is the shared notice on stderr, as the
    /// TUI and the editor say it; one after a turn (housekeeping) prints
    /// nothing; stdout carries only the answer either way.
    #[tokio::test]
    async fn one_shot_says_an_in_turn_compaction_on_stderr() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::Compacting,
            AgentEvent::Compacted {
                before: 30,
                after: 2,
                in_turn: true,
                summary: None,
            },
            AgentEvent::TextDelta {
                data: "answer".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::Compacted {
                before: 9,
                after: 3,
                in_turn: false,
                summary: None,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "s-1".to_string(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a compaction is not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        let err = String::from_utf8(err).unwrap();
        let notice = err
            .find(agent::present::COMPACTING)
            .expect("the notice on stderr");
        let compacted = err
            .find("Compacted 30 messages → 2")
            .expect("the result on stderr");
        assert!(notice < compacted, "the notice first: {err}");
        assert!(err.contains("Compacted 30 messages → 2"), "{err}");
        assert!(!err.contains("Compacted 9"), "{err}");
    }

    /// A setting change mid-turn is not answer text: stdout carries only the
    /// answer, whole, and nothing is reported.
    #[tokio::test]
    async fn one_shot_keeps_a_setting_change_off_stdout() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::TextDelta {
                data: "ans".to_string(),
            },
            AgentEvent::SessionSettingChanged {
                session_id: "s-1".to_string(),
                name: "mode".to_string(),
                value: "bypass".to_string(),
                was: None,
            },
            AgentEvent::TextDelta {
                data: "w".to_string(),
            },
            AgentEvent::SessionSettingChanged {
                session_id: "s-1".to_string(),
                name: agent::EFFORT_SETTING.to_string(),
                value: "high".to_string(),
                was: None,
            },
            AgentEvent::TextDelta {
                data: "er".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        run_one_shot_to(
            &op_tx,
            &mut event_rx,
            "s-1".to_string(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await
        .expect("a setting change is not a failure");
        assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
        assert!(err.is_empty());
    }

    #[tokio::test]
    async fn one_shot_keeps_the_text_before_an_error() {
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(8);
        for event in [
            AgentEvent::TextDelta {
                data: "Half an answer".to_string(),
            },
            AgentEvent::Error {
                source: AgentErrorSource::Run,
                message: "model unreachable".to_string(),
            },
        ] {
            event_tx.send(event).await.unwrap();
        }

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = run_one_shot_to(
            &op_tx,
            &mut event_rx,
            String::new(),
            "hello".to_string(),
            &mut out,
            &mut err,
        )
        .await;
        assert!(result.is_err());
        assert_eq!(String::from_utf8(out).unwrap(), "Half an answer\n");
    }

    #[tokio::test]
    async fn one_shot_reports_event_channel_closure() {
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(1);
        drop(event_tx);

        let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
            .await
            .expect_err("channel closure before Done must make one-shot fail");
        assert!(error.to_string().contains("before completing"));
        assert!(error.to_string().starts_with(Problem::AgentGone.title()));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
        assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
    }
}
