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
                    agent::panics::message(payload.as_ref())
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
mod cli_tests;
