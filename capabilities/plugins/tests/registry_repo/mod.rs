//! A registry that is a local git repository, and a home to install into.

use std::path::{Path, PathBuf};
use std::process::Command;

use capability_plugins::{RootSpec, Roots, Scope};
use serde_json::{json, Value};
use tempfile::TempDir;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";

/// `git <args>` in `dir`, with no configuration of the developer's, and what
/// it printed.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_CONFIG"] {
        command.env_remove(name);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A registry repository and a home, in one temporary folder.
pub(crate) struct Registry {
    pub(crate) tmp: TempDir,
    pub(crate) repo: PathBuf,
    pub(crate) home: PathBuf,
    pub(crate) work: PathBuf,
    pub(crate) roots: Roots,
}

impl Registry {
    pub(crate) fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("registry");
        let home = tmp.path().join("home");
        let work = tmp.path().join("work");
        for dir in [&repo, &home, &work] {
            std::fs::create_dir_all(dir).unwrap();
        }
        git(&repo, &["init", "--quiet", "--initial-branch", "main"]);
        let roots = Roots {
            roots: vec![
                RootSpec {
                    base: home.clone(),
                    relative: "plugins",
                    scope: Scope::Global,
                },
                RootSpec {
                    base: work.clone(),
                    relative: ".lulu/plugins",
                    scope: Scope::Project,
                },
            ],
            data_root: home.join("plugins").join("data"),
            checks_root: home.join("plugin-checks"),
            installs_root: home.join("plugin-installs"),
            trust_root: home.join("plugin-trust"),
        };
        Self {
            tmp,
            repo,
            home,
            work,
            roots,
        }
    }

    /// The registry's address.
    pub(crate) fn address(&self) -> String {
        self.repo.display().to_string()
    }

    /// Write `plugin.json` of the plugin `name` at `version`, in its folder.
    pub(crate) fn plugin(&self, name: &str, version: &str) {
        let manifest = json!({
            "$schema": SCHEMA,
            "name": name,
            "version": version,
            "description": "a test plugin",
        });
        self.file(&format!("{name}/plugin.json"), &manifest.to_string());
    }

    pub(crate) fn file(&self, relative: &str, text: &str) {
        let path = self.repo.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Commit everything, and the commit's id.
    pub(crate) fn commit(&self) -> String {
        git(&self.repo, &["add", "--all"]);
        git(
            &self.repo,
            &["commit", "--quiet", "--allow-empty", "-m", "change"],
        );
        git(&self.repo, &["rev-parse", "HEAD"])
    }

    pub(crate) fn tag(&self, tag: &str) {
        git(&self.repo, &["tag", "--force", tag]);
    }

    /// Write `index.json`, listing `plugins`.
    pub(crate) fn index(&self, plugins: &Value) {
        let index = json!({"version": 1, "plugins": plugins});
        self.file("index.json", &index.to_string());
    }

    /// Write `pins.json`, giving `commits`.
    pub(crate) fn pins(&self, commits: &Value) {
        let pins = json!({"version": 1, "commits": commits});
        self.file("pins.json", &pins.to_string());
    }
}
