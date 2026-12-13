use super::*;
use crate::loader::{overlay_project, read_global, unique_path_for_tests};
use std::path::Path;

mod guards;
mod user_settings;

/// A config file with `text`, removed when the test ends.
struct TempFile(PathBuf);

impl TempFile {
    fn with(text: &str) -> Self {
        let path = unique_path_for_tests();
        std::fs::write(&path, text).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

/// The config a run gets from the user's `global` file and a project's file.
fn merged(global: &str, project: &str) -> Config {
    let global = TempFile::with(global);
    let project = TempFile::with(project);
    let base = read_global(global.path()).expect("the global file");
    overlay_project(&base, project.path()).expect("the project file")
}

fn setting(cfg: &Config, capability: &str, key: &str) -> String {
    cfg.capability_config_str(capability, key, "<unset>")
}

fn project_keys(global: &str, project: &str) -> Vec<String> {
    let global = TempFile::with(global);
    let project = TempFile::with(project);
    let global = read_global(global.path()).expect("the global file");
    project_settings_in(project.path().to_path_buf(), &global)
        .map(|ignored| ignored.keys)
        .unwrap_or_default()
}

/// The user's projects, as a list of `(name, folders)`.
fn projects(cfg: &Config) -> Vec<(String, Vec<String>)> {
    cfg.projects
        .iter()
        .map(|project| {
            let folders = project
                .folders
                .iter()
                .map(|folder| folder.display().to_string())
                .collect();
            (project.name.clone(), folders)
        })
        .collect()
}
