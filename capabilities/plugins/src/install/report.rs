//! What an install reports: what it did to the plugin root, and the plugin it
//! installed, part by part.

use std::path::PathBuf;

use super::parts_listing::{shown, shown_version};
use super::prepared::put_back_words;
use crate::ops;
use crate::plugin::{Plugin, Scope};
use crate::probe::Report;

/// What an install did to the plugin root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// No plugin of that name was there.
    New,
    /// A greater `version` replaced the installed one, in place.
    Updated {
        from: Option<String>,
        to: Option<String>,
    },
    /// `--force` replaced what was there.
    Replaced,
}

/// A plugin an install put in a plugin root, and what it checked.
#[derive(Debug, Clone)]
pub struct AddReport {
    pub name: String,
    pub scope: Scope,
    /// The plugin's folder.
    pub dir: PathBuf,
    pub installed: Installed,
    /// The manifest's `version`, as written.
    pub version: Option<String>,
    /// Each hook as `before_tool  ./dev.lulu/gate`, an `async` one marked.
    /// These and the lists below hold the plugin's words as they are shown.
    pub hooks: Vec<String>,
    pub skills: Vec<String>,
    /// Servers by their `<plugin>/<server>` name.
    pub servers: Vec<String>,
    /// The servers its `outside_sandbox` lets out of the OS sandbox, each as
    /// `<plugin>/<server>: <why>`: said at install, as on the sheet.
    pub outside_sandbox: Vec<String>,
    /// The variables its servers declare a key in, each server as
    /// `<plugin>/<server>: BRAVE_API_KEY (Brave API key)`: what the person
    /// will be asked for, said before they are (and with `key_store: env`
    /// what they will be asked to allow lulu to read from its environment).
    pub secrets: Vec<String>,
    /// What the check found: the schema half always, the probe for a global
    /// plugin.
    pub check: Report,
    /// The plugins the install put back in its root, which updates that did
    /// not end had moved aside.
    pub put_back: Vec<String>,
}

impl AddReport {
    /// What to report of `plugin`, installed at `dir` and checked.
    pub(super) fn of(
        plugin: &Plugin,
        name: String,
        scope: Scope,
        dir: PathBuf,
        installed: Installed,
        check: Report,
    ) -> Self {
        Self {
            name,
            scope,
            dir,
            installed,
            version: plugin.manifest.version.clone(),
            hooks: plugin
                .hooks
                .entries
                .iter()
                .map(|(point, spec)| {
                    format!(
                        "{}  {}{}",
                        point.as_str(),
                        shown(&spec.command.join(" ")),
                        if spec.is_async { "  (async)" } else { "" }
                    )
                })
                .collect(),
            skills: plugin.skills.iter().map(|name| shown(name)).collect(),
            servers: plugin
                .mcp_servers
                .iter()
                .map(|server| shown(&server.id()))
                .collect(),
            outside_sandbox: plugin
                .hooks
                .outside_sandbox
                .iter()
                .filter(|declared| {
                    plugin
                        .mcp_servers
                        .iter()
                        .any(|server| server.name == declared.server)
                })
                .map(|declared| {
                    shown(&format!(
                        "{}/{}: {}",
                        plugin.name, declared.server, declared.why
                    ))
                })
                .collect(),
            secrets: plugin
                .server_secrets()
                .iter()
                .map(|secrets| shown(&secrets.asks_for()))
                .collect(),
            check,
            put_back: Vec::new(),
        }
    }

    /// Whether the plugin is installed and a hook or a component the check
    /// found is broken: the folder stays so the author can fix it.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.check.failed()
    }

    /// What to print: the check, then what was installed.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.check.lines();
        lines.extend(self.put_back.iter().map(|name| put_back_words(name)));
        let label = ops::folder_label(&self.dir, self.scope);
        let version = self.version.as_deref().map_or_else(String::new, |version| {
            format!(" {}", shown_version(version))
        });
        let verb = match &self.installed {
            Installed::New => format!("Installed plugin {}{version}", self.name),
            Installed::Updated { from, to } => format!(
                "Updated plugin {} from {} to {}",
                self.name,
                from.as_deref()
                    .map_or_else(|| "an unversioned release".to_owned(), shown_version),
                to.as_deref()
                    .map_or_else(|| "an unversioned release".to_owned(), shown_version)
            ),
            Installed::Replaced => format!("Replaced plugin {}{version}", self.name),
        };
        if self.failed() {
            lines.push(format!(
                "{} is in {label}/{} but its check failed: fix it, then run `lulu plugin check {}`.",
                self.name, self.name, self.name
            ));
        } else {
            lines.push(format!("{verb} in {label}/{}.", self.name));
        }
        lines.push(parts_line("hooks", &self.hooks));
        lines.push(parts_line("skills", &self.skills));
        lines.push(parts_line("servers", &self.servers));
        for outside in &self.outside_sandbox {
            lines.push(format!("Runs outside the OS sandbox: {outside}"));
        }
        for asked in &self.secrets {
            lines.push(format!("Asks for a key: {asked}"));
        }
        if self.scope == Scope::Project {
            lines.push(format!(
                "{} is a project plugin: it asks before it loads, and nothing of it has run. \
                 /plugins trust {} in a session trusts it.",
                self.name, self.name
            ));
        }
        lines
    }
}

fn parts_line(what: &str, parts: &[String]) -> String {
    if parts.is_empty() {
        format!("  {what}: none")
    } else {
        format!("  {what}: {}", parts.join("; "))
    }
}
