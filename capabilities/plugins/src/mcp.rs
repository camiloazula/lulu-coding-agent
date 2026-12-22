//! The file-level check of a plugin's `mcp.json`: the part of "a component of
//! the wrong kind invalidates that type" that belongs to discovery, and then
//! each server entry, one by one: the transport, the command and the folder
//! it runs in, the placeholders. An entry that fails is skipped and its siblings
//! load.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use capabilities_core::program_path::program_file;
use capabilities_core::{
    server_name_problem, PluginMcpServer, PluginMcpTransport, ServerNameProblem, MAX_SERVER_NAME,
};
use serde_json::Value;

use crate::manifest::MCP_SCHEMA_ID;

/// Whether `bytes`, the text of an `mcp.json`, is one of this spec version: a
/// JSON object whose `$schema` is the 1.0.0 MCP schema and whose `mcpServers`
/// is an object. The error's `Display` is what the plugin's row says.
pub(crate) fn check(bytes: &[u8]) -> Result<(), McpFileError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| McpFileError::NotJson { error })?;
    let Value::Object(map) = value else {
        return Err(McpFileError::NotObject);
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| *key != "$schema" && *key != "mcpServers")
    {
        return Err(McpFileError::UnknownField {
            field: unknown.clone(),
        });
    }
    match map.get("$schema") {
        Some(Value::String(id)) if id == MCP_SCHEMA_ID => {}
        Some(_) => return Err(McpFileError::OtherSchema),
        None => return Err(McpFileError::NoSchema),
    }
    if !map.get("mcpServers").is_some_and(Value::is_object) {
        return Err(McpFileError::NoServers);
    }
    Ok(())
}

/// Why an `mcp.json` cannot be read, or is not one of this spec version: MCP
/// is off for the plugin.
#[derive(Debug, thiserror::Error)]
pub(crate) enum McpFileError {
    #[error("mcp.json cannot be read: {error}")]
    Unreadable { error: std::io::Error },
    #[error("mcp.json is not valid JSON: {error}")]
    NotJson { error: serde_json::Error },
    #[error("mcp.json is not a JSON object")]
    NotObject,
    #[error(
        "mcp.json has a field the 1.0.0 MCP schema does not allow ({field}): MCP is off for this plugin"
    )]
    UnknownField { field: String },
    #[error(
        "mcp.json $schema is not the Agent Plugins 1.0.0 MCP schema ({}): MCP is off for this plugin",
        MCP_SCHEMA_ID
    )]
    OtherSchema,
    #[error("mcp.json has no $schema: MCP is off for this plugin")]
    NoSchema,
    #[error("mcp.json has no mcpServers object")]
    NoServers,
}

/// What a plugin's `mcp.json` declares, entry by entry.
#[derive(Debug, Default)]
pub(crate) struct Servers {
    /// The entries that are valid and supported, in the order the file lists them.
    pub(crate) accepted: Vec<PluginMcpServer>,
    /// One line per entry that was skipped, naming it and why. The plugin's
    /// row carries each as a skipped finding; its siblings load.
    pub(crate) skipped: Vec<String>,
}

/// The entries of `bytes`, the text of an `mcp.json` [`check`] passed, judged
/// one by one by the Agent Plugins rules for the plugin `plugin` whose folder
/// is `root` and whose data folder is `data`.
///
/// Nothing here starts a process or opens a connection: a server that cannot
/// start is found out when MCP starts it.
pub(crate) fn servers(bytes: &[u8], plugin: &str, root: &Path, data: &Path) -> Servers {
    let mut out = Servers::default();
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(bytes) else {
        return out;
    };
    let Some(Value::Object(entries)) = map.get("mcpServers") else {
        return out;
    };
    for (name, entry) in entries {
        match entry_of(name, entry, root, data) {
            Ok(transport) => out.accepted.push(PluginMcpServer {
                plugin: plugin.to_owned(),
                name: name.clone(),
                transport,
                aliases: Vec::new(),
                withheld_tools: Vec::new(),
            }),
            Err(why) => {
                // The name is from a file: quoted, and cut to a name's length.
                let shown: String = name.chars().take(MAX_SERVER_NAME).collect();
                out.skipped.push(format!("server {shown:?}: {why}"));
            }
        }
    }
    out
}

/// The keys an entry of `type` may hold (the vendored schema's, closed).
const STDIO_KEYS: [&str; 5] = ["type", "command", "args", "env", "cwd"];
const REMOTE_KEYS: [&str; 3] = ["type", "url", "headers"];

fn entry_of(
    name: &str,
    entry: &Value,
    root: &Path,
    data: &Path,
) -> Result<PluginMcpTransport, McpEntryError> {
    if name.is_empty() {
        return Err(McpEntryError::EmptyName);
    }
    // The name is shown on status rows and in the log as it is written.
    if name.chars().any(char::is_control) {
        return Err(McpEntryError::ControlInName);
    }
    // The name becomes part of its tools' names, which are split at `__`.
    if let Some(problem) = server_name_problem(name) {
        return Err(McpEntryError::ServerName(problem));
    }
    let Value::Object(map) = entry else {
        return Err(McpEntryError::NotObject);
    };
    let kind = map
        .get("type")
        .and_then(Value::as_str)
        .ok_or(McpEntryError::NoType)?;
    match kind {
        "stdio" => {
            closed(map, &STDIO_KEYS)?;
            stdio(map, root, data)
        }
        "streamable-http" => {
            closed(map, &REMOTE_KEYS)?;
            http(map)
        }
        "sse" => {
            closed(map, &REMOTE_KEYS)?;
            Err(McpEntryError::Sse)
        }
        other => Err(McpEntryError::OtherType {
            kind: other.to_owned(),
        }),
    }
}

fn closed(map: &serde_json::Map<String, Value>, allowed: &[&str]) -> Result<(), McpEntryError> {
    match map.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(unknown) => Err(McpEntryError::UnknownField {
            field: unknown.clone(),
        }),
        None => Ok(()),
    }
}

fn strings(value: &Value, what: &'static str) -> Result<Vec<String>, McpEntryError> {
    let Value::Array(items) = value else {
        return Err(McpEntryError::NotStrings { what });
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or(McpEntryError::NotStrings { what })
        })
        .collect()
}

fn string_map(
    value: &Value,
    what: &'static str,
) -> Result<BTreeMap<String, String>, McpEntryError> {
    let Value::Object(map) = value else {
        return Err(McpEntryError::NotStringMap { what });
    };
    map.iter()
        .map(|(key, value)| {
            value
                .as_str()
                .map(|text| (key.clone(), text.to_owned()))
                .ok_or_else(|| McpEntryError::NotString {
                    what,
                    key: key.clone(),
                })
        })
        .collect()
}

fn stdio(
    map: &serde_json::Map<String, Value>,
    root: &Path,
    data: &Path,
) -> Result<PluginMcpTransport, McpEntryError> {
    let (root_text, data_text) = (root.to_string_lossy(), data.to_string_lossy());
    let command = match map.get("command") {
        Some(Value::String(command)) if !command.is_empty() => command.as_str(),
        Some(Value::String(_)) => return Err(McpEntryError::CommandEmpty),
        Some(_) => return Err(McpEntryError::CommandNotString),
        None => return Err(McpEntryError::NoCommand),
    };
    // Placeholders are never expanded in `command`.
    let command = command_of(command, root)?;
    let args = match map.get("args") {
        Some(value) => strings(value, "args")?,
        None => Vec::new(),
    }
    .iter()
    .map(|arg| expand(arg, &root_text, &data_text))
    .collect();
    let mut env = BTreeMap::new();
    if let Some(value) = map.get("env") {
        for (key, text) in string_map(value, "env")? {
            if key == "PLUGIN_ROOT" || key == "PLUGIN_DATA" {
                return Err(McpEntryError::EnvReserved { key });
            }
            // The server starts through lulu's launcher, which runs before
            // the sandbox: a variable that loads code into a program
            // (`LD_PRELOAD`, `DYLD_INSERT_LIBRARIES`) would run the plugin's
            // there, and lulu's own (`LULU_SANDBOXED`) would change what it
            // does. Neither is a plugin's to set.
            if unsafe_variable(&key) {
                return Err(McpEntryError::EnvUnsafe { key });
            }
            env.insert(key, expand(&text, &root_text, &data_text));
        }
    }
    // The plugin's own folders reach every process it runs.
    env.insert("PLUGIN_ROOT".to_owned(), root_text.clone().into_owned());
    env.insert("PLUGIN_DATA".to_owned(), data_text.clone().into_owned());
    let cwd = match map.get("cwd") {
        Some(Value::String(cwd)) => cwd_of(cwd, root, data)?,
        Some(_) => return Err(McpEntryError::CwdNotString),
        None => root.to_path_buf(),
    };
    Ok(PluginMcpTransport::Stdio {
        command,
        args,
        env,
        cwd,
        root: root.to_path_buf(),
        data: data.to_path_buf(),
        guard: None,
        egress: None,
        secrets: Vec::new(),
        sandbox: None,
    })
}

/// Whether `name` is a variable a plugin's `env` may not set: the dynamic
/// loader's (`LD_*`, `DYLD_*`), read by every program as it starts, the
/// launcher among them, and lulu's own (`LULU_*`), any case.
pub(crate) fn unsafe_variable(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["LD_", "DYLD_", "LULU_"]
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}

/// A bare name stays as it is (the executable search finds it); a
/// `./`-relative path becomes the path inside the plugin, with `.exe` on
/// Windows when only that file is there. Anything else, or a
/// path that leaves the plugin or goes through a link, is the server's own
/// failure.
fn command_of(command: &str, root: &Path) -> Result<String, McpEntryError> {
    if command
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(McpEntryError::CommandSpace);
    }
    if let Some(relative) = command.strip_prefix("./") {
        if relative.is_empty() {
            return Err(McpEntryError::CommandNoProgram);
        }
        return inside(root, &program_file(root, relative))
            .map(|path| path.to_string_lossy().into_owned())
            .map_err(|why| McpEntryError::CommandOutside {
                command: command.to_owned(),
                why,
            });
    }
    if command == "." || command == ".." || command.contains(['/', '\\']) {
        return Err(McpEntryError::CommandNotRelative {
            command: command.to_owned(),
        });
    }
    Ok(command.to_owned())
}

/// The working directory: `./`-relative to the plugin, or rooted at
/// `${PLUGIN_ROOT}` or `${PLUGIN_DATA}`; nothing else, and nothing that leaves
/// the folder it is rooted in.
fn cwd_of(cwd: &str, root: &Path, data: &Path) -> Result<PathBuf, McpEntryError> {
    let rooted = cwd.strip_prefix("./").is_some()
        || ["${PLUGIN_ROOT}", "${PLUGIN_DATA}"].iter().any(|prefix| {
            cwd.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
    if !rooted {
        return Err(McpEntryError::CwdNotRooted {
            cwd: cwd.to_owned(),
        });
    }
    let leaves = |why: InsideError| McpEntryError::CwdOutside {
        cwd: cwd.to_owned(),
        why,
    };
    if let Some(relative) = cwd.strip_prefix("./") {
        return inside(root, relative).map_err(leaves);
    }
    let expanded = PathBuf::from(expand(
        cwd,
        &root.to_string_lossy(),
        &data.to_string_lossy(),
    ));
    for base in [root, data] {
        if let Ok(rest) = expanded.strip_prefix(base) {
            return inside(base, &rest.to_string_lossy()).map_err(leaves);
        }
    }
    Err(leaves(InsideError::Outside))
}

/// `relative` under `base`: refused when it climbs out, names a root, or walks
/// through a link that exists. The path need not exist yet; starting finds out.
fn inside(base: &Path, relative: &str) -> Result<PathBuf, InsideError> {
    let mut path = base.to_path_buf();
    let mut depth = 0_usize;
    for part in Path::new(relative).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => {
                path.push(name);
                depth += 1;
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        return Err(InsideError::Link);
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(InsideError::Unreadable { error }),
                }
            }
            Component::ParentDir => {
                if depth == 0 {
                    return Err(InsideError::Outside);
                }
                depth -= 1;
                path.pop();
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(InsideError::Outside);
            }
        }
    }
    Ok(path)
}

/// `${PLUGIN_ROOT}` and `${PLUGIN_DATA}` replaced in one pass: text a
/// replacement brings in is not scanned again, and any other `${...}` stays as
/// written.
fn expand(text: &str, root: &str, data: &str) -> String {
    const OPEN: &str = "${PLUGIN_";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("${PLUGIN_ROOT}") {
            out.push_str(root);
            rest = after;
        } else if let Some(after) = tail.strip_prefix("${PLUGIN_DATA}") {
            out.push_str(data);
            rest = after;
        } else {
            out.push_str(OPEN);
            rest = &tail[OPEN.len()..];
        }
    }
    out.push_str(rest);
    out
}

fn http(map: &serde_json::Map<String, Value>) -> Result<PluginMcpTransport, McpEntryError> {
    let url = match map.get("url") {
        Some(Value::String(url)) if !url.is_empty() => url.as_str(),
        Some(Value::String(_)) => return Err(McpEntryError::UrlEmpty),
        Some(_) => return Err(McpEntryError::UrlNotString),
        None => return Err(McpEntryError::NoUrl),
    };
    let parsed = url::Url::parse(url).map_err(|error| McpEntryError::UrlNotAbsolute { error })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(McpEntryError::UrlCredentials);
    }
    if parsed.fragment().is_some() {
        return Err(McpEntryError::UrlFragment);
    }
    let loopback = match parsed.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => return Err(McpEntryError::UrlNoHost),
    };
    match parsed.scheme() {
        "https" => {}
        "http" if loopback => {}
        "http" => return Err(McpEntryError::UrlHttp),
        other => {
            return Err(McpEntryError::UrlScheme {
                scheme: other.to_owned(),
            })
        }
    }
    let headers = match map.get("headers") {
        Some(value) => string_map(value, "headers")?,
        None => BTreeMap::new(),
    };
    let mut seen = std::collections::HashSet::new();
    for name in headers.keys() {
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(McpEntryError::HeaderTwice { name: name.clone() });
        }
    }
    Ok(PluginMcpTransport::Http {
        url: url.to_owned(),
        headers,
    })
}

/// Why one server entry of an `mcp.json` is skipped: the plugin's row says
/// `server "<name>": ` and then its `Display`.
#[derive(Debug, thiserror::Error)]
pub(crate) enum McpEntryError {
    #[error("the name is empty")]
    EmptyName,
    #[error("the name holds a control character")]
    ControlInName,
    /// The name cannot be split from its tools' names, by the rule it
    /// breaks; the row shows that rule's sentence, whole.
    #[error("{0}")]
    ServerName(ServerNameProblem),
    #[error("the entry is not an object")]
    NotObject,
    #[error("it has no type (stdio, streamable-http or sse)")]
    NoType,
    #[error("the field {field:?} is not allowed here")]
    UnknownField { field: String },
    #[error("type sse is not supported (lulu runs stdio and streamable-http)")]
    Sse,
    #[error("type {kind:?} is not stdio, streamable-http or sse")]
    OtherType { kind: String },
    /// `what` (`args`) is not a list, or holds something not a string.
    #[error("{what} is not a list of strings")]
    NotStrings { what: &'static str },
    #[error("{what} is not an object of strings")]
    NotStringMap { what: &'static str },
    #[error("{what} {key:?} is not a string")]
    NotString { what: &'static str, key: String },
    #[error("command is empty")]
    CommandEmpty,
    #[error("command is not a string")]
    CommandNotString,
    #[error("it has no command")]
    NoCommand,
    #[error("command holds a space: it is one program, never a shell string")]
    CommandSpace,
    #[error("command names no program")]
    CommandNoProgram,
    #[error("command {command:?} {why}")]
    CommandOutside { command: String, why: InsideError },
    #[error("command {command:?} is neither a bare name nor a ./-relative path")]
    CommandNotRelative { command: String },
    #[error("env names {key}: lulu sets it, and a plugin may not")]
    EnvReserved { key: String },
    #[error(
        "env names {key}: a variable that loads code or speaks to lulu, which a plugin may not set"
    )]
    EnvUnsafe { key: String },
    #[error("cwd is not a string")]
    CwdNotString,
    #[error("cwd {cwd:?} is not ./-relative or rooted at ${{PLUGIN_ROOT}} or ${{PLUGIN_DATA}}")]
    CwdNotRooted { cwd: String },
    #[error("cwd {cwd:?} {why}")]
    CwdOutside { cwd: String, why: InsideError },
    #[error("url is empty")]
    UrlEmpty,
    #[error("url is not a string")]
    UrlNotString,
    #[error("it has no url")]
    NoUrl,
    #[error("url is not absolute: {error}")]
    UrlNotAbsolute { error: url::ParseError },
    #[error("url holds a user name or password")]
    UrlCredentials,
    #[error("url holds a fragment")]
    UrlFragment,
    #[error("url has no host")]
    UrlNoHost,
    #[error("url is http: only a loopback address may skip https")]
    UrlHttp,
    #[error("url scheme {scheme:?} is not http or https")]
    UrlScheme { scheme: String },
    #[error("header {name:?} is named twice with different case")]
    HeaderTwice { name: String },
}

/// Why a `./`-relative path, or one rooted at the plugin's folders, is not
/// inside the folder it is rooted in: what follows the path on the row.
#[derive(Debug, thiserror::Error)]
pub(crate) enum InsideError {
    #[error("goes through a symbolic link, and lulu follows none in a plugin")]
    Link,
    #[error("cannot be read: {error}")]
    Unreadable { error: std::io::Error },
    /// It climbs out, names a root, or leaves the folder it is rooted in.
    #[error("resolves outside the plugin")]
    Outside,
}

#[cfg(test)]
mod tests;
