//! `/project`: the project of the folder the session runs in, shown or
//! changed. What it shows and refuses is the SDK's (`agent::project::command`,
//! through `agent::project::set`, the same path and words as the app's
//! dialog); this module saves the change to the user's own config alone, never
//! to a repository's `.lulu/config.yaml`, through the TUI's config writer.
//! The session works in the folders it started with, so a change says to
//! restart lulu.

use std::path::{Path, PathBuf};

use agent::project::command::{self, ProjectAnswer, ProjectRequest};

use crate::app::App;
use crate::sanitize::sanitize_text;

use super::feedback::{error_msg, sys_msg};

/// `/project` with whatever followed it.
pub(crate) fn project(app: &mut App, arg: &str) {
    let request = match ProjectRequest::parse(arg) {
        Ok(request) => with_home(request, std::env::home_dir().as_deref()),
        Err(usage) => {
            error_msg(app, usage.to_string());
            return;
        }
    };
    let cwd = app
        .settings
        .workspace_dirs
        .first()
        .cloned()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let mut config = (*app.settings.global_config).clone();
    // The list is read from the file again, after what was handed to the
    // writer has reached it: the app, or an edit by hand, may have changed it
    // since this session read it, and the save writes `projects` whole, so the
    // list held would put back what they took out. An unreadable file keeps
    // the list held (the writer says what is wrong with it when it writes).
    if app.settings.config_writer.flush().is_ok() {
        if let Ok(read) = agent::config::load_config_files(app.settings.config_writer.path(), None)
        {
            config.projects = read.projects;
        }
    }
    let home = std::env::home_dir();
    let outcome = command::run(
        &mut config,
        &cwd,
        &app.settings.workspace_dirs,
        home.as_deref(),
        request,
    );
    match outcome {
        ProjectAnswer::Show(words) => sys_msg(app, sanitize_text(&words).into_owned()),
        ProjectAnswer::Refused(words) => error_msg(app, sanitize_text(&words).into_owned()),
        ProjectAnswer::Saved { words } => {
            let projects = config.projects;
            let settings = &mut app.settings;
            agent::config_writer::apply_config_change(
                &mut settings.config,
                &mut settings.global_config,
                &settings.config_writer,
                |cfg| cfg.projects.clone_from(&projects),
            );
            sys_msg(app, sanitize_text(&words).into_owned());
        }
    }
}

/// The request with a leading `~` in its path spelled as the home folder: the
/// terminal's line is not expanded by a shell.
fn with_home(request: ProjectRequest, home: Option<&Path>) -> ProjectRequest {
    let expand = |path: String| -> String {
        let Some(home) = home else {
            return path;
        };
        match path.strip_prefix('~') {
            Some("") => home.display().to_string(),
            // `~\lib` too on Windows, where `\` separates.
            Some(rest) if rest.starts_with(std::path::is_separator) => {
                let under = PathBuf::from(home).join(&rest[1..]);
                if cfg!(windows) {
                    // `~/a/b` under `C:\Users\me` mixes the two separators.
                    under
                        .components()
                        .collect::<PathBuf>()
                        .display()
                        .to_string()
                } else {
                    under.display().to_string()
                }
            }
            _ => path,
        }
    };
    match request {
        ProjectRequest::Add(path) => ProjectRequest::Add(expand(path)),
        ProjectRequest::Remove(path) => ProjectRequest::Remove(expand(path)),
        other => other,
    }
}

#[cfg(test)]
mod tests;
