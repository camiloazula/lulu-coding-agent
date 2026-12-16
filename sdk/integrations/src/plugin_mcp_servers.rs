//! The MCP servers plugins add, handed from the plugins capability to the MCP
//! capability without either depending on the other.
//!
//! The plugins capability contributes a [`PluginMcpServers`]
//! (`Capability::provide`);
//! bundle assembly puts it in `CapabilityResources`
//! and the MCP capability binds it. The plugins capability has already decided
//! which plugins count (on, and trusted), parsed each `mcp.json`, expanded the
//! placeholders and checked that no program or folder leaves the plugin, so the
//! MCP capability starts what it is given and does not read a plugin again.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::error::SpawnError;
use crate::SecretFromStore;

/// How one plugin server is reached. Every path is absolute and every
/// placeholder is expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a handful of servers per rebuild, each moved once into the MCP capability: boxing the stdio variant would only move its allocation"
)]
pub enum PluginMcpTransport {
    /// A program the MCP capability spawns.
    Stdio {
        /// A bare name found on `PATH`, or the absolute path of a program
        /// inside the plugin.
        command: String,
        args: Vec<String>,
        /// Includes `PLUGIN_ROOT` and `PLUGIN_DATA`.
        env: BTreeMap<String, String>,
        /// Inside the plugin's folder or its data folder.
        cwd: PathBuf,
        /// The plugin's folder: `command`, when it is a path, stays in it.
        root: PathBuf,
        /// The plugin's data folder: `cwd` stays in it or in `root`. The
        /// MCP capability checks both again, links resolved, each time it
        /// spawns the server, since the loader saw the folder earlier.
        data: PathBuf,
        /// Asked each time the server is about to spawn: an `Err` says why it
        /// must not (the plugin changed since it was trusted), and is what the
        /// server's status shows. `None` for a plugin that needs no check.
        guard: Option<SpawnGuard>,
        /// The plugin asked for lulu's egress proxy for this server: the
        /// live address is appended (or set) as the server spawns.
        egress: Option<EgressProxy>,
        /// The secrets the plugin's `secrets` stanza declares for this
        /// server: each is read from the credential store as the server
        /// spawns and set in its environment, never written anywhere.
        secrets: Vec<SecretFromStore>,
        /// How the server starts in the OS sandbox, asked as it spawns.
        /// `None` starts it as it is: the plugin declared it outside the
        /// sandbox (`outside_sandbox`), the sandbox is off, or this host
        /// isolates its programs itself.
        sandbox: Option<SpawnSandbox>,
    },
    /// A streamable-HTTP endpoint: absolute, `https` unless loopback.
    Http {
        url: String,
        /// Sent as given; they carry no secret.
        headers: BTreeMap<String, String>,
    },
}

/// A question asked just before a plugin's stdio server spawns. Two guards
/// are equal when their keys are, whatever they ask: a rescan that makes a new
/// guard with the same key (the plugin's pin) does not restart the server,
/// and a guard with a new key (the plugin trusted to new content) does.
#[derive(Clone)]
pub struct SpawnGuard {
    key: String,
    check: std::sync::Arc<dyn Fn() -> Result<(), SpawnError> + Send + Sync>,
}

impl SpawnGuard {
    #[must_use]
    pub fn new(
        key: impl Into<String>,
        check: impl Fn() -> Result<(), SpawnError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            check: std::sync::Arc::new(check),
        }
    }

    /// `Ok` when the server may spawn; else why not, in words to show.
    ///
    /// # Errors
    ///
    /// The plugin may no longer run.
    pub fn check(&self) -> Result<(), SpawnError> {
        (self.check)()
    }
}

impl std::fmt::Debug for SpawnGuard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("SpawnGuard")
            .field(&self.key)
            .finish()
    }
}

impl PartialEq for SpawnGuard {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for SpawnGuard {}

/// How a plugin's stdio server starts in the OS sandbox
/// (`docs/design/sandbox.md`, "Plugins"). The plugins capability builds it
/// (it applies the sandbox through the io capability's launcher); the MCP
/// capability asks it as the server spawns, with the command line the server
/// starts with (the egress proxy's argument included), so neither depends on
/// the other. Two are equal when their keys are: a rescan under the same
/// settings does not restart the server, and a change of the settings does.
#[derive(Clone)]
pub struct SpawnSandbox {
    key: String,
    #[expect(
        clippy::type_complexity,
        reason = "one closure, named once: a trait for it would only move the signature"
    )]
    start: std::sync::Arc<
        dyn Fn(&str, &[String]) -> Result<Option<SandboxedSpawn>, SpawnError> + Send + Sync,
    >,
}

/// What a server starts as in the sandbox: the launcher, with no arguments
/// of its own (its plan names the program and its arguments).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxedSpawn {
    /// The program to start in the server's place.
    pub program: PathBuf,
    /// Variables to set last, after every other change to the environment:
    /// an `env_clear` after them would drop the plan.
    pub env: Vec<(String, String)>,
    /// What a line on stderr starts with when the launcher could not apply
    /// the sandbox; the reason follows it.
    pub failure_mark: String,
}

impl SandboxedSpawn {
    /// The reason in `line`, when it is the launcher's refusal.
    #[must_use]
    pub fn failure<'a>(&self, line: &'a str) -> Option<&'a str> {
        line.strip_prefix(&self.failure_mark).map(str::trim)
    }
}

impl SpawnSandbox {
    #[must_use]
    pub fn new(
        key: impl Into<String>,
        start: impl Fn(&str, &[String]) -> Result<Option<SandboxedSpawn>, SpawnError>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            start: std::sync::Arc::new(start),
        }
    }

    /// How `command args…` starts: in the sandbox, or `None` as it is.
    ///
    /// # Errors
    ///
    /// The sandbox is on and cannot be applied: the server must not start,
    /// and the reason is what its status shows.
    pub fn start(
        &self,
        command: &str,
        args: &[String],
    ) -> Result<Option<SandboxedSpawn>, SpawnError> {
        (self.start)(command, args)
    }
}

impl std::fmt::Debug for SpawnSandbox {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("SpawnSandbox")
            .field(&self.key)
            .finish()
    }
}

impl PartialEq for SpawnSandbox {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for SpawnSandbox {}

/// Where lulu's egress proxy for plugins listens. The plugins capability
/// implements it; the MCP capability asks for the address as a server spawns,
/// which starts the proxy if it is not running, so the port is never written
/// into a config and is never guessed.
#[async_trait::async_trait]
pub trait EgressProxyHost: Send + Sync {
    /// The proxy's `127.0.0.1:<port>`, started now when it is not running.
    ///
    /// # Errors
    ///
    /// The proxy cannot run (it is shut down, or the port cannot be bound).
    async fn address(&self) -> Result<String, SpawnError>;
}

/// How the live proxy address reaches a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressHow {
    /// One argument appended to the server's `args`: this text with
    /// `{proxy}` replaced by `127.0.0.1:<port>`.
    Arg(String),
    /// An environment variable set to `http://127.0.0.1:<port>`.
    Env(String),
}

/// A server's request for the egress proxy, and the way to reach it.
#[derive(Clone)]
pub struct EgressProxy {
    how: EgressHow,
    host: std::sync::Arc<dyn EgressProxyHost>,
}

impl EgressProxy {
    #[must_use]
    pub fn new(how: EgressHow, host: std::sync::Arc<dyn EgressProxyHost>) -> Self {
        Self { how, host }
    }

    #[must_use]
    pub fn how(&self) -> &EgressHow {
        &self.how
    }

    /// The proxy's address, started if need be.
    ///
    /// # Errors
    ///
    /// See [`EgressProxyHost::address`].
    pub async fn address(&self) -> Result<String, SpawnError> {
        self.host.address().await
    }

    /// Add the proxy at `address` to a server about to spawn: the argument
    /// appended, or the variable set. Nothing else changes.
    pub fn apply(&self, address: &str, args: &mut Vec<String>, env: &mut BTreeMap<String, String>) {
        match &self.how {
            EgressHow::Arg(template) => args.push(template.replace("{proxy}", address)),
            EgressHow::Env(name) => {
                env.insert(name.clone(), format!("http://{address}"));
            }
        }
    }
}

impl std::fmt::Debug for EgressProxy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("EgressProxy")
            .field(&self.how)
            .finish()
    }
}

/// Two requests are equal when they ask the same way of the same proxy: a
/// rescan that makes the same request does not restart the server.
impl PartialEq for EgressProxy {
    fn eq(&self, other: &Self) -> bool {
        self.how == other.how && std::sync::Arc::ptr_eq(&self.host, &other.host)
    }
}

impl Eq for EgressProxy {}

/// One server a plugin's `mcp.json` declares and the loader accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMcpServer {
    /// The plugin's name, shown as the source of the server.
    pub plugin: String,
    /// The server's name inside the plugin's `mcpServers`.
    pub name: String,
    pub transport: PluginMcpTransport,
    /// The canonical tools this server serves for the plugin, from its
    /// `tools` stanza: only the names the plugin owns (the plugins capability
    /// decides ownership), so a shadowed claimant's server carries none.
    pub aliases: Vec<crate::ToolAlias>,
    /// This server's tools lulu neither lists nor calls, each with why: the
    /// tool an alias names when the config switches its canonical name off
    /// ([`crate::CanonicalTool::switched_off`]), or when another plugin owns
    /// the name, so the search is reachable under one name only. (The owner's
    /// alias tool is not here: it is reserved, and the MCP capability finds it
    /// in `aliases`.)
    pub withheld_tools: Vec<WithheldTool>,
}

/// A server tool lulu neither lists nor calls, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithheldTool {
    /// The tool's name on the server.
    pub tool: String,
    pub reason: WithheldReason,
}

/// Why a server's tool is withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WithheldReason {
    /// The config switches off the canonical name the tool's alias names.
    SwitchedOff,
    /// Another plugin owns the canonical name: its server serves it.
    ServedBy {
        canonical: crate::CanonicalTool,
        plugin: String,
    },
}

impl WithheldReason {
    /// The reason in words, for a server's row: `switched off by the config`,
    /// `web_search is served by lulu-exa`.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::SwitchedOff => "switched off by the config".to_owned(),
            Self::ServedBy { canonical, plugin } => {
                format!("{} is served by {plugin}", canonical.as_str())
            }
        }
    }
}

impl PluginMcpServer {
    /// The name the server goes by among the configured servers:
    /// `<plugin>/<server>`, so it never shadows one the user configured.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}/{}", self.plugin, self.name)
    }
}

/// The servers plugins add under a config.
pub trait PluginMcpServers: Send + Sync {
    /// The servers of the plugins that are on and trusted under `cfg`, in
    /// plugin order (global before project, each by name) and the order
    /// each `mcp.json` lists its servers in. A plugin that is off, untrusted, shadowed or rejected, or whose
    /// `mcp.json` is invalid, contributes none; an entry the loader refused is
    /// not here (the plugin's row says why). Each plugin's data folder exists
    /// when this returns.
    ///
    /// The answer follows `cfg` and the disk, not what the plugins capability
    /// last configured, so MCP gets it right in the same rebuild as a switch
    /// even though plugins is configured after it.
    fn mcp_servers(&self, cfg: &config::Config) -> Vec<PluginMcpServer>;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::{EgressHow, EgressProxy, EgressProxyHost, WithheldReason};

    struct Fixed;

    #[async_trait::async_trait]
    impl EgressProxyHost for Fixed {
        async fn address(&self) -> Result<String, super::SpawnError> {
            Ok("127.0.0.1:4000".to_owned())
        }
    }

    /// The same request of the same proxy is equal, so a rescan keeps the
    /// server; another proxy (a rebuilt capability's) or another way is not,
    /// so the server restarts with the live address.
    #[test]
    fn a_request_equals_only_the_same_way_to_the_same_proxy() {
        let host: Arc<dyn EgressProxyHost> = Arc::new(Fixed);
        let arg = || EgressHow::Arg("--proxy-server={proxy}".to_owned());
        let one = EgressProxy::new(arg(), Arc::clone(&host));
        assert_eq!(one, EgressProxy::new(arg(), Arc::clone(&host)));
        assert_ne!(one, EgressProxy::new(arg(), Arc::new(Fixed)));
        assert_ne!(
            one,
            EgressProxy::new(EgressHow::Env("HTTPS_PROXY".to_owned()), host)
        );
    }

    #[test]
    fn a_withheld_reason_says_who_serves_the_name() {
        assert_eq!(
            WithheldReason::SwitchedOff.words(),
            "switched off by the config"
        );
        assert_eq!(
            WithheldReason::ServedBy {
                canonical: crate::CanonicalTool::WebSearch,
                plugin: "lulu-exa".to_owned(),
            }
            .words(),
            "web_search is served by lulu-exa"
        );
    }

    #[tokio::test]
    async fn the_address_is_appended_or_set_and_nothing_else_changes() {
        let host: Arc<dyn EgressProxyHost> = Arc::new(Fixed);
        let by_arg = EgressProxy::new(EgressHow::Arg("--p={proxy}".to_owned()), Arc::clone(&host));
        let address = by_arg.address().await.unwrap();
        let (mut args, mut env) = (vec!["--own".to_owned()], BTreeMap::new());
        by_arg.apply(&address, &mut args, &mut env);
        assert_eq!(args, ["--own", "--p=127.0.0.1:4000"]);
        assert!(env.is_empty());

        let by_env = EgressProxy::new(EgressHow::Env("HTTPS_PROXY".to_owned()), host);
        let (mut args, mut env) = (vec!["--own".to_owned()], BTreeMap::new());
        by_env.apply(&address, &mut args, &mut env);
        assert_eq!(args, ["--own"]);
        assert_eq!(
            env,
            BTreeMap::from([("HTTPS_PROXY".to_owned(), "http://127.0.0.1:4000".to_owned())])
        );
    }
}
