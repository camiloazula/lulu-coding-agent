//! `lulu plugin add | check | list | search | new | remove`: install and manage
//! plugin folders from the shell.
//!
//! What each command does is the plugins capability's
//! (`capability_plugins::install`, `probe`, `registry`), the same for every
//! client; this module only reads the arguments, asks the question a command
//! that installs, deletes or runs a plugin's code asks, prints, and maps the
//! outcome to an exit status like `lulu keys forget`: 0 done, 1 refused or not
//! confirmed, 2 for a wrong invocation.
//!
//! The commands run after the home is chosen and before any agent exists: they
//! read the config and the plugin folders and start nothing but `git` and,
//! for a plugin that may run, its hooks.

use std::io::{BufRead, IsTerminal as _, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;
use lulu_sdk::capabilities::plugins::install::{
    self, Consent, ConsentFlags, InstallError, InstallPlan, Pending,
};
use lulu_sdk::capabilities::plugins::manifest::valid_name;
use lulu_sdk::capabilities::plugins::ops::Place;
use lulu_sdk::capabilities::plugins::{
    probe, PluginsConfigExt as _, Roots, Scope, Source, DEFAULT_REGISTRY,
};

use super::keys_forget::{ask, say, shown, ConfirmAnswer};

#[derive(Subcommand, Debug)]
pub(crate) enum PluginCommand {
    /// Install a plugin from the registry, a folder or a git repository
    ///
    /// SOURCE is a registry name (`lulu-chrome`, or `lulu-chrome@0.2.0` for a
    /// release), a folder to copy (`./my-plugin`), or a git address
    /// (`https://host/repo.git`, `git@host:path`, or a local repository with a
    /// `#`). After the address, `#<plugin>` names the plugin's folder in a
    /// repository that holds several, and `#<plugin>@<tag>` a release: the git
    /// tag `<plugin>/v<tag>`. A bare name is looked up in the registry's
    /// `index.json` (`capabilities.plugins.configurations.registry` names another registry);
    /// write `./name` for a folder with a name like a registry's.
    ///
    /// It refuses a folder with no valid `plugin.json`, or whose name is not
    /// its folder's. It will not replace an installed plugin unless the new
    /// `version` is a greater semantic version (then it updates in place and keeps the
    /// plugin's data) or `--force` is given. A global plugin is checked before
    /// it is called installed: a failed hook exits 1 and leaves the folder.
    /// With `--project` the plugin goes in this folder's `.lulu/plugins`, only
    /// its files are checked, and nothing of it runs until it is trusted.
    ///
    /// Before anything of it runs, it prints what would be installed and asks.
    /// `--yes` installs without asking, and is the only way through without a
    /// terminal. A plugin with a server outside the OS sandbox also needs
    /// `--allow-outside-sandbox`: `--yes` alone never agrees to that.
    Add {
        /// A registry name, a folder, or a git address with an optional
        /// `#<plugin>[@<tag>]`
        source: String,
        /// Install into this folder's `.lulu/plugins` instead of the home's
        #[arg(long)]
        project: bool,
        /// Replace an installed plugin whatever its version
        #[arg(long)]
        force: bool,
        /// Install without asking
        #[arg(short, long)]
        yes: bool,
        /// Let its servers run outside the OS sandbox, where it has such one
        #[arg(long)]
        allow_outside_sandbox: bool,
    },
    /// Validate a plugin and probe its hooks
    ///
    /// Checks `plugin.json` and `mcp.json` against the Agent Plugins 1.0.0
    /// schemas, printing each violation and each field or namespace ignored.
    /// Then it runs the plugin's code to probe it: `plugin/describe` on every
    /// hook command, which must agree with the manifest, then each declared
    /// hook with a fixture input. One line per hook; the result is kept for
    /// the Plugins sheet. For a project plugin you have not trusted it asks
    /// before it runs anything.
    Check {
        /// The plugin's name
        name: String,
        /// Do not ask before running an untrusted project plugin
        #[arg(short, long)]
        yes: bool,
    },
    /// List the plugins found, with the last check of their hooks
    List,
    /// Search the registry's index
    ///
    /// Prints the plugins whose name, description, hooks or language hold every
    /// word. It installs nothing.
    Search {
        /// Words to look for
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Scaffold a plugin: a manifest, `skills/`, `mcp.json` and an empty hooks file
    New {
        /// The new plugin's name
        name: String,
        /// Make it in this folder's `.lulu/plugins` instead of the home's
        #[arg(long)]
        project: bool,
    },
    /// Remove a plugin's folder
    ///
    /// Asks first, unless `--yes` is given, which is the only way through
    /// without a terminal. Removes only a plugin folder directly under a
    /// plugin root. The plugin's data stays unless `--data` is given.
    Remove {
        /// The plugin's name
        name: String,
        /// Do not ask before removing
        #[arg(short, long)]
        yes: bool,
        /// Also delete the plugin's data folder
        #[arg(long)]
        data: bool,
    },
}

/// What a command works from.
struct Env {
    config: agent::Config,
    workspace: Vec<PathBuf>,
    roots: Roots,
    registry: String,
    interactive: bool,
    /// Where the plugins' server secrets are kept (the OS keyring), for
    /// `list`'s key lines.
    keys: Option<std::sync::Arc<dyn agent::credentials::CredentialStore>>,
}

/// Where a command that asks reads its answer, and where it writes its
/// results (`out`) and refusals (`err`).
struct Streams<'a> {
    input: &'a mut dyn BufRead,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

/// Run `command` against the real process: environment, stdin, stdout.
pub(crate) async fn run(command: &PluginCommand) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("lulu: cannot read the working directory: {error}");
            return ExitCode::from(2);
        }
    };
    let config = agent::config::load_config();
    let roots = Roots::lulu(std::slice::from_ref(&cwd));
    let key_source = crate::startup::key_source::from_env();
    for warning in key_source.warnings() {
        eprintln!("lulu: {}", shown(warning));
    }
    let env = Env {
        registry: config
            .plugins_registry()
            .unwrap_or_else(|| DEFAULT_REGISTRY.to_owned()),
        config,
        workspace: vec![cwd],
        roots,
        interactive: std::io::stdin().is_terminal(),
        keys: Some(std::sync::Arc::clone(&key_source.store)),
    };
    let stdin = std::io::stdin();
    let code = run_command(
        command,
        &env,
        &mut stdin.lock(),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await;
    ExitCode::from(code)
}

/// Do what `command` says and return the exit status. Everything it says goes
/// to `out` (results) or `err` (refusals), every untrusted string through
/// [`shown`].
async fn run_command(
    command: &PluginCommand,
    env: &Env,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let streams = &mut Streams { input, out, err };
    match command {
        PluginCommand::Add {
            source,
            project,
            force,
            yes,
            allow_outside_sandbox,
        } => {
            let asked = AddAsked {
                source,
                scope: scope_of(*project),
                force: *force,
                flags: ConsentFlags {
                    yes: *yes,
                    outside_sandbox: *allow_outside_sandbox,
                },
            };
            add(asked, env, streams).await
        }
        PluginCommand::Check { name, yes } => check(name, *yes, env, streams).await,
        PluginCommand::List => {
            let store = env.keys.as_deref();
            for line in install::list_lines(&env.config, &env.workspace, store) {
                say(streams.out, &shown(&line));
            }
            0
        }
        PluginCommand::Search { words } => search(words, env, streams.out, streams.err),
        PluginCommand::New { name, project } => new(name, *project, env, streams.out, streams.err),
        PluginCommand::Remove { name, yes, data } => remove(name, *yes, *data, env, streams),
    }
}

fn scope_of(project: bool) -> Scope {
    if project {
        Scope::Project
    } else {
        Scope::Global
    }
}

fn refuse(err: &mut dyn Write, message: &str) -> u8 {
    say(err, &format!("lulu: {}", shown(message)));
    1
}

/// What `lulu plugin add` was asked.
struct AddAsked<'a> {
    source: &'a str,
    scope: Scope,
    force: bool,
    flags: ConsentFlags,
}

/// Fetch and read the plugin, print what installing it would do, and install
/// it on a yes: nothing of it runs before one.
async fn add(asked: AddAsked<'_>, env: &Env, streams: &mut Streams<'_>) -> u8 {
    let source = match Source::parse(asked.source) {
        Ok(source) => source,
        Err(message) => {
            say(
                streams.err,
                &format!("lulu: {}", shown(&message.to_string())),
            );
            return 2;
        }
    };
    let prepared = install::prepare(install::PrepareRequest {
        source: &source,
        registry: &env.registry,
        roots: &env.roots,
        scope: asked.scope,
        force: asked.force,
        sandbox: Some(&capability_io::sandbox::Settings::from_config(&env.config)),
        pins: &env.config.plugins_trusted_pins(),
    })
    .await;
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(message) => return refuse(streams.err, &message.to_string()),
    };
    for line in prepared.plan().lines() {
        say(streams.out, &shown(&line.text));
    }
    let Some(consent) = consent_to(prepared.plan(), asked.flags, env.interactive, streams) else {
        return 1;
    };
    match prepared.apply(consent, &env.config.secret_env_vars()).await {
        Ok(report) => {
            for line in report.lines() {
                say(streams.out, &shown(&line));
            }
            u8::from(report.failed())
        }
        Err(message) => refuse(streams.err, &message.to_string()),
    }
}

/// The yes to `plan`, from the flags or from the person at the terminal.
/// `None` once it has said why there is none.
fn consent_to(
    plan: &InstallPlan,
    flags: ConsentFlags,
    interactive: bool,
    streams: &mut Streams<'_>,
) -> Option<Consent> {
    if flags.yes {
        return match plan.agreed_by_flags(flags) {
            Ok(consent) => Some(consent),
            Err(InstallError::OutsideSandboxNotAgreed { .. }) if interactive => {
                allow_outside_sandbox(plan, streams)
            }
            Err(refusal) => {
                refuse(streams.err, &refusal.to_string());
                None
            }
        };
    }
    // What to pass to install it with nobody to ask.
    let pass = if flags.outside_sandbox || plan.outside_servers().is_empty() {
        "Pass --yes to install it without asking."
    } else {
        "Pass --yes and --allow-outside-sandbox to install it without asking."
    };
    if !interactive {
        say(
            streams.out,
            &format!(
                "Nothing was installed: stdin is not a terminal, so there is nobody to ask. {pass}"
            ),
        );
        return None;
    }
    match ask(streams.input, streams.out, &shown(&plan.question())) {
        ConfirmAnswer::Yes => Some(plan.agreed_by_answer()),
        ConfirmAnswer::No => {
            say(streams.out, "Nothing was installed.");
            None
        }
        ConfirmAnswer::Silent => {
            say(
                streams.out,
                &format!("No answer: nothing was installed. {pass}"),
            );
            None
        }
    }
}

/// `--yes` was given without `--allow-outside-sandbox`, at a terminal: ask
/// for what it does not agree to.
fn allow_outside_sandbox(plan: &InstallPlan, streams: &mut Streams<'_>) -> Option<Consent> {
    let name = &plan.name;
    let servers = plan.outside_servers();
    let question = match servers.as_slice() {
        [server] => format!("{name}'s server {server} runs outside the OS sandbox. Allow it?"),
        _ => format!(
            "{name}'s servers {} run outside the OS sandbox. Allow them?",
            servers.join(", ")
        ),
    };
    match ask(streams.input, streams.out, &shown(&question)) {
        ConfirmAnswer::Yes => Some(plan.agreed_by_answer()),
        ConfirmAnswer::No => {
            say(streams.out, "Nothing was installed.");
            None
        }
        ConfirmAnswer::Silent => {
            say(
                streams.out,
                "No answer: nothing was installed. Pass --allow-outside-sandbox as well to \
                 install it without asking.",
            );
            None
        }
    }
}

async fn check(name: &str, yes: bool, env: &Env, streams: &mut Streams<'_>) -> u8 {
    let Streams { input, out, err } = streams;
    let Some(found) = install::find_plugin(&env.config, &env.roots, name) else {
        return refuse(
            err,
            &format!("No plugin named {name}; `lulu plugin list` lists them."),
        );
    };
    let schema = probe::schema_report(&found);
    if schema.rejected.is_some() {
        for line in schema.lines() {
            say(out, &shown(&line));
        }
        return 1;
    }
    let secret_env = env.config.secret_env_vars();
    if probe::needs_trust(&found, &env.config.plugins_trusted_pins()) && !yes {
        // Probing runs the plugin's code, and this one is not trusted.
        let question = format!(
            "{name} is a project plugin you have not trusted. Checking it runs its hooks, which are its code. Run them?"
        );
        let answer = if env.interactive {
            ask(input, out, &shown(&question))
        } else {
            say(out, &shown(&question));
            ConfirmAnswer::Silent
        };
        if !matches!(answer, ConfirmAnswer::Yes) {
            for line in schema.lines() {
                say(out, &shown(&line));
            }
            say(
                out,
                "The hooks were not probed: nothing of an untrusted plugin runs without your word. \
                 Pass --yes to probe them.",
            );
            return 1;
        }
    }
    let report = probe::check(
        &found,
        &env.roots,
        true,
        &secret_env,
        Some(&capability_io::sandbox::Settings::from_config(&env.config)),
    )
    .await;
    for line in report.lines() {
        say(out, &shown(&line));
    }
    u8::from(report.failed())
}

fn search(words: &[String], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match install::search(&env.registry, words, &env.roots) {
        Ok(lines) if lines.is_empty() => {
            say(
                out,
                &shown(&format!(
                    "No plugin in the registry matches {}.",
                    words.join(" ")
                )),
            );
            0
        }
        Ok(lines) => {
            for line in lines {
                say(out, &shown(&line));
            }
            0
        }
        Err(message) => refuse(err, &message.to_string()),
    }
}

fn new(name: &str, project: bool, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    if !valid_name(name) {
        say(
            err,
            &format!(
                "lulu: `{}` is not a plugin name: 1 to 64 of a-z, 0-9, `-` and `.`, starting and ending with a letter or digit",
                shown(name)
            ),
        );
        return 2;
    }
    match install::new_plugin(name, &env.roots, scope_of(project)) {
        Ok(dir) => {
            say(
                out,
                &shown(&format!("Created plugin {name} in {}", dir.display())),
            );
            say(out, "");
            for line in install::hook_example().lines() {
                say(out, line);
            }
            0
        }
        Err(message) => refuse(err, &message.to_string()),
    }
}

fn remove(name: &str, yes: bool, data: bool, env: &Env, streams: &mut Streams<'_>) -> u8 {
    let Streams { input, out, err } = streams;
    let place = Place {
        config: &env.config,
        home: agent::StorageDirs::lulu_home(),
        profile: agent::config::Profile::Off,
        workspace_dirs: &env.workspace,
        skill_names: None,
    };
    let pending = match Pending::of(name, &place) {
        Ok(pending) => pending,
        Err(message) => return refuse(err, &message.to_string()),
    };
    let question = pending.question(data);
    if !yes && !env.interactive {
        say(out, &shown(&question));
        say(
            out,
            "Nothing was removed: stdin is not a terminal, so there is nobody to ask. \
             Pass --yes to remove it without asking.",
        );
        return 1;
    }
    if !yes {
        match ask(input, out, &shown(&question)) {
            ConfirmAnswer::Yes => {}
            ConfirmAnswer::No => {
                say(out, "Nothing was removed.");
                return 1;
            }
            ConfirmAnswer::Silent => {
                say(
                    out,
                    "No answer: nothing was removed. Pass --yes to remove it without asking.",
                );
                return 1;
            }
        }
    }
    let removed = match pending.confirm(&place, &env.roots, data) {
        Ok(removed) => removed,
        Err(message) => return refuse(err, &message.to_string()),
    };
    // The switch and the pin go from the user-global config; a plugin never
    // switched off or pinned leaves the file alone. The folder is gone, so
    // this runs even when its data could not go.
    let mut global = agent::config::load_global_config();
    let saved = install::apply_removal_changes(
        &removed.changes,
        &mut global,
        agent::config::save_user_config,
    );
    say(out, &shown(&removed.words));
    let mut code = 0;
    if let Some(message) = &removed.data_error {
        code = refuse(err, &format!("the folder is gone, but {message}"));
    }
    if let Err(error) = saved {
        code = refuse(
            err,
            &format!("the folder is gone but the config could not be updated: {error}"),
        );
    }
    code
}

#[cfg(test)]
mod tests;
