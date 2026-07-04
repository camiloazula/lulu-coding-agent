//! `/prompt show|edit|reset|path`.

use crate::app::App;

use super::sys_msg;

pub(crate) fn prompt(app: &mut App, arg: &str) {
    let path = dirs_next::home_dir().map_or_else(
        || std::path::PathBuf::from("SYSTEM_PROMPT.md"),
        |h| h.join(".lulu").join("SYSTEM_PROMPT.md"),
    );
    match arg {
        "" | "show" => {
            let cur = app
                .config
                .system_prompt
                .clone()
                .or_else(|| std::fs::read_to_string(&path).ok());
            match cur {
                Some(text) if !text.trim().is_empty() => {
                    sys_msg(
                        app,
                        format!("System prompt ({}):\n\n{}", path.display(), text),
                    );
                }
                _ => sys_msg(
                    app,
                    format!(
                    "No custom system prompt set.\nDefault is used. To customize, write to:\n  {}",
                    path.display()
                ),
                ),
            }
        }
        "reset" => {
            if path.exists() {
                match std::fs::remove_file(&path) {
                    Ok(()) => sys_msg(
                        app,
                        format!("System prompt reset. Removed {}", path.display()),
                    ),
                    Err(e) => sys_msg(app, format!("Failed to remove prompt file: {e}")),
                }
            } else {
                sys_msg(app, "No custom system prompt file to reset.");
            }
        }
        "edit" => {
            sys_msg(app, format!(
                "To edit the system prompt, run from outside Lulu:\n  $EDITOR {}\n(In-CLI editor not yet wired.)",
                path.display()
            ));
        }
        "path" => sys_msg(app, format!("{}", path.display())),
        _ => sys_msg(app, "Usage: /prompt [show|edit|reset|path]"),
    }
}
