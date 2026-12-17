//! How a sandboxed command is launched: the launcher program, what a
//! plugin's program may reach, and the command pointed at the launcher.

use std::path::PathBuf;

use super::{
    blocked, canonical, failure_mark, platform, LaunchError, Plan, PlanInput, Settings, INSIDE_VAR,
    PLAN_VAR, PLATFORM_HAS_SANDBOX,
};

/// Point `process` at the launcher with `plan`. The caller checked [`blocked`].
pub(crate) fn launch(
    process: &mut tokio::process::Command,
    plan: &Plan,
) -> Result<(), LaunchError> {
    platform::launch(process, plan)
}

/// The program a sandboxed run starts: the launcher.
pub(crate) fn program() -> Option<PathBuf> {
    platform::launcher()
}

/// What a plugin's program may reach beyond what every one of them may
/// ([`Launch::program`]): the plugin's own folder, which it reads, its data
/// folder, which it writes, and the network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramAccess {
    /// Folders it reads, though a hidden one holds them: the plugin's folder.
    pub reads: Vec<PathBuf>,
    /// Folders it reads and writes, though a hidden one holds them: the
    /// plugin's data folder.
    pub writes: Vec<PathBuf>,
    /// Whether it may use the network at all.
    pub network: bool,
    /// Where its build tools keep their caches (`npx`, `uvx`, `pip`, XDG):
    /// a folder in one of `writes`, made as it starts. A program writes no
    /// cache another program reads, so none can change what `npx` starts
    /// for another plugin, in the sandbox or out of it.
    pub cache: Option<PathBuf>,
}

/// The variables that point a program's build tools at [`ProgramAccess::cache`],
/// each to a folder of its own there.
const CACHE_VARS: &[(&str, &str)] = &[
    ("XDG_CACHE_HOME", "xdg"),
    ("npm_config_cache", "npm"),
    ("UV_CACHE_DIR", "uv"),
    ("UV_PYTHON_INSTALL_DIR", "uv-python"),
    ("PIP_CACHE_DIR", "pip"),
];

/// A program a plugin runs, started in the OS sandbox: the launcher, handed a
/// plan it applies before it becomes the program (`docs/design/sandbox.md`,
/// "Plugins"). The caller starts [`Self::launcher`] with no arguments (the
/// plan names the program and its arguments), sets the working directory,
/// the pipes and the environment as for the program itself, and calls
/// [`Self::arm`] last.
#[derive(Debug, Clone)]
pub struct Launch {
    launcher: PathBuf,
    plan: String,
    nonce: String,
    cache: Option<PathBuf>,
}

impl Launch {
    /// How `program args…` starts under `settings`: `Ok(None)` runs it as it
    /// is (the sandbox is off, or the platform has none, Windows); `Err` says
    /// why it must not run at all, as a refused `bash` command does (no
    /// launcher in this program, a kernel without the sandbox, a launcher
    /// the program could write). Fail-safe: never a bare start in its place.
    ///
    /// The error is the refusal's reason without its fix: an MCP server's
    /// start error is its status in `mcp_list_servers`, which the model reads.
    /// The person reads the fix where the sandbox is shown (`/status`,
    /// Settings › Security, the session's opening notice).
    ///
    /// # Errors
    ///
    /// The sandbox is on and cannot be applied.
    pub fn program(
        program: &str,
        args: &[String],
        access: &ProgramAccess,
        settings: &Settings,
    ) -> Result<Option<Self>, LaunchError> {
        if !settings.enabled || !PLATFORM_HAS_SANDBOX {
            return Ok(None);
        }
        if let Some(refusal) = blocked() {
            return Err(LaunchError::Refused { refusal });
        }
        let launcher = platform::launcher().ok_or(LaunchError::NoLauncher)?;
        let input = PlanInput::current(&[], settings);
        let plan = Plan::for_program(program.to_string(), args.to_vec(), &input, access);
        if let Some(refusal) = plan.refusal(input.home.as_deref(), &launcher) {
            return Err(LaunchError::Refused { refusal });
        }
        let json = serde_json::to_string(&plan)?;
        // Only in a folder the plan opened to write, and made now (nono
        // grants what is there); one anywhere else gets no cache variables.
        let cache = access.cache.as_ref().filter(|cache| {
            cache.parent().is_some_and(|parent| {
                plan.reopen_write
                    .iter()
                    .any(|dir| canonical(parent).starts_with(dir))
            })
        });
        if let Some(cache) = cache {
            std::fs::create_dir_all(cache).map_err(|error| LaunchError::Cache {
                cache: cache.clone(),
                error,
            })?;
        }
        Ok(Some(Self {
            launcher,
            plan: json,
            nonce: plan.nonce,
            cache: cache.cloned(),
        }))
    }

    /// The program to start: the launcher.
    #[must_use]
    pub fn launcher(&self) -> &std::path::Path {
        &self.launcher
    }

    /// The variables to set in the launcher's environment, last of all (an
    /// `env_clear` after them would drop the plan): the plan, the cache
    /// folders ([`ProgramAccess::cache`]), and whether lulu itself runs in a
    /// sandbox (lulu working on lulu), which the launcher reads to run inside
    /// it.
    #[must_use]
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![(PLAN_VAR.to_string(), self.plan.clone())];
        if let Some(cache) = &self.cache {
            for (name, folder) in CACHE_VARS {
                env.push((
                    (*name).to_string(),
                    cache.join(folder).to_string_lossy().into_owned(),
                ));
            }
        }
        if let Some(inside) = std::env::var_os(INSIDE_VAR) {
            env.push((
                INSIDE_VAR.to_string(),
                inside.to_string_lossy().into_owned(),
            ));
        }
        env
    }

    /// Set [`Self::env`] on `process`.
    pub fn arm(&self, process: &mut tokio::process::Command) {
        for (name, value) in self.env() {
            process.env(name, value);
        }
    }

    /// What a line on stderr starts with when the launcher could not apply
    /// the plan; the reason follows it. The program never sees the nonce.
    #[must_use]
    pub fn failure_mark(&self) -> String {
        failure_mark(&self.nonce)
    }

    /// The reason in `line`, when it is the launcher's refusal of this plan.
    #[must_use]
    pub fn failure<'a>(&self, line: &'a str) -> Option<&'a str> {
        line.strip_prefix(&self.failure_mark()).map(str::trim)
    }
}
