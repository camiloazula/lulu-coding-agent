//! Parsing a hooks declaration: its protocol, its hook points and each entry,
//! with the command an entry runs checked.

use std::path::{Component, Path};
use std::time::Duration;

use capabilities_core::plugin_wire::HookPoint;
use serde::Deserialize;
use serde_json::Value;

use super::stanzas::{parse_egress, parse_outside_sandbox, parse_secrets, parse_tools};
use super::{
    HookEntryError, HookMode, HookNote, HookSpec, HooksError, Matcher, PluginHooks, RefusedEntry,
    MAX_STATUS_MESSAGE, MAX_TIMEOUT, PROTOCOL,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    command: Vec<String>,
    timeout_ms: Option<u64>,
    matcher: Option<String>,
    #[serde(rename = "async", default)]
    is_async: bool,
    status_message: Option<String>,
    mode: Option<HookMode>,
}

/// Parse the text of a `hooks.json`.
///
/// # Errors
///
/// The declaration is invalid whole.
pub fn parse_hooks_text(text: &[u8]) -> Result<PluginHooks, HooksError> {
    let value: Value =
        serde_json::from_slice(text).map_err(|error| HooksError::NotJson(error.to_string()))?;
    parse_hooks(&value)
}

/// Parse a hooks declaration, `{ "protocol": 1, "hooks": { ... } }`.
///
/// # Errors
///
/// The declaration is invalid whole: not an object, a missing or foreign
/// `protocol`, an unknown field, a `hooks` that is not an object, or an
/// unknown hook point.
pub fn parse_hooks(value: &Value) -> Result<PluginHooks, HooksError> {
    let Value::Object(map) = value else {
        return Err(HooksError::NotObject);
    };
    if let Some(unknown) = map.keys().find(|key| {
        !matches!(
            key.as_str(),
            "protocol" | "hooks" | "egress_proxy" | "secrets" | "tools" | "outside_sandbox"
        )
    }) {
        return Err(HooksError::UnknownField(unknown.clone()));
    }
    match map.get("protocol") {
        None => return Err(HooksError::MissingProtocol),
        Some(protocol) if protocol.as_u64() == Some(u64::from(PROTOCOL)) => {}
        Some(protocol) => return Err(HooksError::Protocol(protocol.to_string())),
    }
    let mut hooks = PluginHooks::default();
    // A request for the proxy that cannot be read is not skipped: the plugin
    // asked for its browser to be guarded, and running it unguarded would
    // say otherwise. The declaration is invalid whole, as any it cannot read.
    if let Some(stanza) = map.get("egress_proxy") {
        hooks.egress_proxy = Some(parse_egress(stanza).map_err(HooksError::EgressProxy)?);
    }
    // The same for a secret: a plugin that asked for a key and ran without
    // one would say otherwise.
    if let Some(stanza) = map.get("secrets") {
        hooks.secrets = parse_secrets(stanza).map_err(HooksError::Secrets)?;
    }
    // An alias that cannot be read is that entry's failure alone: it asked
    // for no guard, so nothing runs unguarded without it.
    if let Some(stanza) = map.get("tools") {
        parse_tools(stanza, &mut hooks);
    }
    // A server let out of the sandbox: a stanza that cannot be read
    // could have named any of them, so none starts (the declaration is
    // refused, and with it the plugin's MCP servers).
    if let Some(stanza) = map.get("outside_sandbox") {
        hooks.outside_sandbox =
            parse_outside_sandbox(stanza).map_err(HooksError::OutsideSandbox)?;
    }
    let entries = match map.get("hooks") {
        None => return Ok(hooks),
        Some(Value::Object(entries)) => entries,
        Some(_) => return Err(HooksError::HooksNotObject),
    };
    // An unknown hook point invalidates the whole declaration, so find it
    // before reading any entry.
    let mut points = Vec::with_capacity(entries.len());
    for (name, entry) in entries {
        let point =
            HookPoint::parse(name).ok_or_else(|| HooksError::UnknownHookPoint(name.clone()))?;
        points.push((point, entry));
    }
    for (point, entry) in points {
        match parse_entry(point, entry) {
            Ok((spec, notes)) => {
                hooks.entries.insert(point, spec);
                hooks
                    .noted
                    .extend(notes.into_iter().map(|message| HookNote { point, message }));
            }
            Err(reason) => hooks.refused.push(RefusedEntry {
                point,
                reason: reason.to_string(),
            }),
        }
    }
    hooks.refused.sort_by_key(|refused| refused.point);
    hooks.noted.sort_by_key(|note| note.point);
    Ok(hooks)
}

/// Parse one entry: the hook and what the row should say about it, or why it
/// is refused.
fn parse_entry(point: HookPoint, entry: &Value) -> Result<(HookSpec, Vec<String>), HookEntryError> {
    if !entry.is_object() {
        return Err(HookEntryError::NotObject);
    }
    if entry.get("command").is_some_and(Value::is_string) {
        return Err(HookEntryError::CommandString);
    }
    let raw: RawEntry = serde_json::from_value(entry.clone()).map_err(HookEntryError::Decode)?;
    let command_outside_root = check_command(&raw.command)?;

    if raw.timeout_ms == Some(0) {
        return Err(HookEntryError::TimeoutZero);
    }
    let matcher = match raw.matcher {
        None => None,
        Some(_) if !point.is_tool_hook() => {
            return Err(HookEntryError::MatcherNotTool {
                point: point.as_str(),
            });
        }
        Some(source) => Some(Matcher::compile(&source).map_err(HookEntryError::Matcher)?),
    };
    if raw.is_async && !point.allows_async() {
        return Err(HookEntryError::AsyncNotAllowed {
            point: point.as_str(),
        });
    }
    if let Some(message) = &raw.status_message {
        if message.chars().count() > MAX_STATUS_MESSAGE {
            return Err(HookEntryError::StatusTooLong);
        }
        if message.chars().any(char::is_control) {
            return Err(HookEntryError::StatusLines);
        }
    }
    let mut notes = Vec::new();
    if command_outside_root {
        notes.push(format!(
            "command {:?} leaves the plugin folder, so the hook fails each time it runs",
            raw.command.first().map_or("", String::as_str)
        ));
    }
    let timeout = match raw.timeout_ms.map(Duration::from_millis) {
        None => point.default_timeout(),
        Some(asked) if asked > MAX_TIMEOUT => {
            notes.push(format!(
                "timeout_ms {} is above {}, so the hook runs with {}",
                asked.as_millis(),
                MAX_TIMEOUT.as_millis(),
                MAX_TIMEOUT.as_millis()
            ));
            MAX_TIMEOUT
        }
        Some(asked) => asked,
    };
    let spec = HookSpec {
        command: raw.command,
        timeout,
        timeout_given: raw.timeout_ms.is_some(),
        matcher,
        is_async: raw.is_async,
        status_message: raw.status_message,
        mode: raw.mode.unwrap_or(HookMode::Command),
        command_outside_root,
    };
    Ok((spec, notes))
}

/// Check `command`: a non-empty list whose first token is a bare name or a
/// `./`-relative path, never a shell string. Returns whether a `./` path
/// climbs out of the plugin folder.
fn check_command(command: &[String]) -> Result<bool, HookEntryError> {
    let Some(program) = command.first() else {
        return Err(HookEntryError::CommandEmpty);
    };
    if program.is_empty() {
        return Err(HookEntryError::ProgramEmpty);
    }
    if program
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(HookEntryError::ProgramSpace);
    }
    if let Some(relative) = program.strip_prefix("./") {
        if relative.is_empty() {
            return Err(HookEntryError::NoProgram);
        }
        // A root or a drive after the `./` (`.//etc/x`) would make a path
        // join drop the plugin folder: it counts as outside, as `..` does.
        let climbs = Path::new(relative)
            .components()
            .fold((0_i32, false), |(depth, out), part| match part {
                Component::ParentDir => (depth - 1, out || depth <= 0),
                Component::Normal(_) => (depth + 1, out),
                Component::RootDir | Component::Prefix(_) => (depth, true),
                Component::CurDir => (depth, out),
            });
        return Ok(climbs.1);
    }
    let bare = program != "." && program != ".." && !program.contains(['/', '\\']);
    if bare {
        Ok(false)
    } else {
        Err(HookEntryError::ProgramNotRelative {
            program: program.clone(),
        })
    }
}

#[cfg(test)]
mod launcher_variable_tests {
    use serde_json::json;

    use super::{parse_hooks, HooksError};

    /// A secret or the egress proxy's variable is set in the server's
    /// launcher before the sandbox applies, as an `mcp.json` `env` is: one
    /// the dynamic loader or lulu reads refuses the declaration.
    #[test]
    fn a_secret_or_a_proxy_variable_the_launcher_reads_is_refused() {
        for name in ["DYLD_INSERT_LIBRARIES", "LD_PRELOAD", "LULU_SANDBOXED"] {
            let secret = parse_hooks(&json!({"protocol": 1, "secrets": [
                {"server": "s", "env": name, "label": "key"}
            ]}));
            assert!(
                matches!(secret, Err(HooksError::Secrets(_))),
                "{name}: {secret:?}"
            );
            let proxy =
                parse_hooks(&json!({"protocol": 1, "egress_proxy": {"server": "s", "env": name}}));
            assert!(
                matches!(proxy, Err(HooksError::EgressProxy(_))),
                "{name}: {proxy:?}"
            );
        }
        assert!(parse_hooks(
            &json!({"protocol": 1, "egress_proxy": {"server": "s", "env": "HTTPS_PROXY"}})
        )
        .is_ok());
    }
}
