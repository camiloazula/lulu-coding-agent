//! How an MCP server is doing, as the MCP capability reports it and every
//! frontend reads it. One type, so a frontend never copies the capability's
//! status field by field.

/// How one MCP server is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerStatus {
    /// The key the capability keeps the server under: the user's own name, or
    /// `<plugin>/<server>`. Everything keyed by the server (its key accounts,
    /// its config entry, a test) uses this.
    pub id: String,
    /// What the model is shown and people read: the name the capability gives
    /// the server, a plugin's main server going by the plugin's name alone.
    pub name: String,
    pub transport: &'static str,
    pub trusted: bool,
    pub connected: bool,
    pub protocol_version: Option<String>,
    pub implementation: Option<String>,
    /// `ready`, or `error: ...` for a server that failed.
    pub status: String,
    /// The plugin that declared the server; `None` for one the user configured.
    pub source: Option<String>,
    /// One note per secret the server declares, as its last spawn found it in
    /// the credential store (`key set: <label>`, `key missing: <label>`, `no
    /// key (optional): <label>`); empty before it spawned. Never a value.
    pub keys: Vec<String>,
    /// One note per canonical tool the server serves for its plugin, once
    /// discovery has listed its tools: `serves web_search`, or `web_search:
    /// tool not found: <tool>` when it does not list the tool the alias names.
    pub aliases: Vec<String>,
}
