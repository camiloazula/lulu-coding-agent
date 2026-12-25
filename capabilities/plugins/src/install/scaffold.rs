//! `lulu plugin new`: a new plugin's folder, and the example hook it prints.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::discovery::{Roots, DATA_FOLDER};
use crate::manifest::{valid_name, MCP_SCHEMA_ID, SCHEMA_ID};
use crate::plugin::Scope;

use super::{make_root, InstallError};

/// The example `before_tool` entry `lulu plugin new` prints beside the empty
/// `dev.lulu/hooks.json`, in the three ways to write a hook's command. JSON has
/// no comments, so this is where an author sees that a hook is not Rust-only.
#[must_use]
pub fn hook_example() -> String {
    let mut text = String::from(
        "dev.lulu/hooks.json declares no hooks yet. To add a gate, put an entry under \"hooks\":\n\n  \"before_tool\": { \"command\": [\"./dev.lulu/gate\"], \"matcher\": \"bash\" }\n\nThe command is any program that reads one JSON-RPC line and writes one. Three ways to write it:\n",
    );
    for (what, command) in HOOK_COMMANDS {
        let _ = writeln!(text, "  {command}    {what}");
    }
    text
}

/// The command forms `lulu plugin new` shows, with what each runs.
pub const HOOK_COMMANDS: [(&str, &str); 3] = [
    ("a built binary", r#"["./dev.lulu/gate"]"#),
    ("a Python script", r#"["python3", "./dev.lulu/gate.py"]"#),
    ("a Node script", r#"["node", "./dev.lulu/gate.js"]"#),
];

/// Scaffold a conforming plugin called `name` in the plugin root of `scope`:
/// `plugin.json`, an empty `skills/`, an `mcp.json` with no servers and a
/// `dev.lulu/hooks.json` with no hooks. Returns its folder.
///
/// # Errors
///
/// `name` is not a plugin name, the folder exists, or it cannot be written.
pub fn new_plugin(name: &str, roots: &Roots, scope: Scope) -> Result<PathBuf, InstallError> {
    if !valid_name(name) || (scope == Scope::Global && name == DATA_FOLDER) {
        return Err(InstallError::BadName {
            name: name.to_owned(),
        });
    }
    let root = make_root(roots, scope)?;
    let dir = root.join(name);
    if std::fs::symlink_metadata(&dir).is_ok() {
        return Err(InstallError::Exists { path: dir });
    }
    // A plugin that was here and was deleted by hand left its record: the new
    // one did not come from there.
    super::InstallRecord::forget(&roots.installs_root, &crate::trust::switch_key(&dir));
    let manifest = serde_json::json!({
        "$schema": SCHEMA_ID,
        "name": name,
        "version": "0.1.0",
        "description": format!("The {name} plugin."),
    });
    let mcp = serde_json::json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": {} });
    let hooks = serde_json::json!({ "protocol": 1, "hooks": {} });
    let write = |relative: &'static str, value: &serde_json::Value| -> Result<(), InstallError> {
        let text = serde_json::to_string_pretty(value).map_err(InstallError::Encode)?;
        std::fs::write(dir.join(relative), format!("{text}\n"))
            .map_err(|error| InstallError::Write { relative, error })
    };
    // Made here first, so a failure below removes only what this made.
    std::fs::create_dir(&dir).map_err(|error| InstallError::MakePlugin {
        path: dir.clone(),
        error,
    })?;
    let made = (|| {
        std::fs::create_dir(dir.join("skills")).map_err(InstallError::MakePart)?;
        std::fs::create_dir(dir.join("dev.lulu")).map_err(InstallError::MakePart)?;
        write("plugin.json", &manifest)?;
        write("mcp.json", &mcp)?;
        write("dev.lulu/hooks.json", &hooks)
    })();
    if let Err(why) = made {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(why);
    }
    Ok(dir)
}
