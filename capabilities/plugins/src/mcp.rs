//! The file-level check of a plugin's `mcp.json`: the part of "a component of
//! the wrong kind invalidates that type" that belongs to discovery. Each
//! server entry is judged by the MCP loader (a later ticket), one by one.

use serde_json::Value;

use crate::manifest::MCP_SCHEMA_ID;

/// Whether `bytes`, the text of an `mcp.json`, is one of this spec version: a
/// JSON object whose `$schema` is the 1.0.0 MCP schema and whose `mcpServers`
/// is an object. The text of the error is what the plugin's row says.
pub(crate) fn check(bytes: &[u8]) -> Result<(), String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("mcp.json is not valid JSON: {error}"))?;
    let Value::Object(map) = value else {
        return Err("mcp.json is not a JSON object".to_owned());
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| *key != "$schema" && *key != "mcpServers")
    {
        return Err(format!(
            "mcp.json has a field the 1.0.0 MCP schema does not allow ({unknown}): MCP is off for this plugin"
        ));
    }
    match map.get("$schema") {
        Some(Value::String(id)) if id == MCP_SCHEMA_ID => {}
        Some(_) => {
            return Err(format!(
                "mcp.json $schema is not the Agent Plugins 1.0.0 MCP schema ({MCP_SCHEMA_ID}): MCP is off for this plugin"
            ));
        }
        None => return Err("mcp.json has no $schema: MCP is off for this plugin".to_owned()),
    }
    if !map.get("mcpServers").is_some_and(Value::is_object) {
        return Err("mcp.json has no mcpServers object".to_owned());
    }
    Ok(())
}
