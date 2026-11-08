//! The plugins sheet (`/plugins`): the Agent Plugins the session finds, in
//! lulu's plugin folders and the workspace's. Every plugin is a toggle, on or
//! off; under it, a project plugin offers Trust (or Untrust), then each hook it
//! declares with its matcher, `async` mark, timeout and the result of its last
//! check, each entry the loader refused, and its skills and servers by count.
//! `enter` flips a plugin in the config, and `ctrl+d` removes its folder after
//! its question. What the rows say and every change are the plugins
//! capability's (`capability_plugins::sheet`, `capability_plugins::ops`), the
//! same in every frontend.

use std::path::PathBuf;
use std::sync::Arc;

use agent::config_writer::ConfigWriter;
use agent::Config;
use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, Step};
use lulu_sdk::capabilities::plugins::sheet::{self, Entry};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;

/// The id of a plugin's trust action row.
fn trust_id(entry: &Entry) -> String {
    format!("trust:{}", entry.id())
}

#[derive(Debug)]
pub(crate) struct PluginsSheet {
    found: Vec<Entry>,
    workspace_dirs: Arc<[PathBuf]>,
    /// The session's profile, which the skills count after a change reads.
    profile: agent::config::Profile,
    sheet: Sheet,
}

impl PluginsSheet {
    pub(crate) fn new(
        cfg: &Config,
        profile: agent::config::Profile,
        workspace_dirs: Arc<[PathBuf]>,
    ) -> Self {
        let found = sheet::entries(cfg, &workspace_dirs);
        let sheet = Sheet::new("Plugins", Scope::Saved, rows(&found))
            .with_note(sheet::NOTE)
            .deleting();
        Self {
            found,
            workspace_dirs,
            profile,
            sheet,
        }
    }

    /// The sheet with `text` typed into its filter, as `/plugins <text>`
    /// opens it.
    pub(crate) fn filtered(mut self, text: &str) -> Self {
        self.sheet.paste(text);
        self
    }

    /// Read the plugins again, keeping the focus on its row.
    fn rebuild(&mut self, cfg: &Config) {
        self.found = sheet::entries(cfg, &self.workspace_dirs);
        self.sheet.set_rows(rows(&self.found));
    }

    fn place<'a>(&'a self, cfg: &'a Config) -> Place<'a> {
        Place {
            config: cfg,
            profile: self.profile,
            workspace_dirs: &self.workspace_dirs,
            skill_names: Some(capability_skills::skill_names),
        }
    }

    /// Carry out `command` through the plugins capability's one flow: write
    /// what it changes and reload the agent, or say why nothing was done.
    fn carry_out(
        &mut self,
        command: Command,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let step = ops::run(command, &self.place(cfg));
        self.follow(step, cfg, global_cfg, writer)
    }

    fn follow(
        &mut self,
        step: Step,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match step {
            Step::Save(saved) => {
                agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
                    for change in &saved.changes {
                        change.apply(c);
                    }
                });
                self.rebuild(cfg);
                PanelAction::PluginsRefresh(saved.words)
            }
            // The sheet asked before it got here (`ctrl+d`'s question).
            Step::Ask(removal) => {
                let step = removal.confirm(&self.place(cfg));
                self.follow(step, cfg, global_cfg, writer)
            }
            Step::Refuse(words) => PanelAction::Message(words),
            Step::Open(_) => PanelAction::None,
        }
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.found.iter().find(|entry| entry.id() == id)
    }
}

/// Global plugins first, then project ones, as the capability lists them;
/// each plugin a toggle under its scope's name with its state and folder as
/// its note, then its trust action, its hooks and refused entries and its
/// parts as quiet rows beneath. Then the reload action.
fn rows(found: &[Entry]) -> Vec<Row> {
    let mut rows = Vec::new();
    for entry in found {
        let id = entry.id();
        let toggle = if entry.can_switch {
            Row::toggle(&id, &entry.name, entry.on)
        } else {
            Row::locked(&id, &entry.name)
        };
        let toggle = toggle
            .detail(&entry.detail)
            .describe(&first_chars(&entry.description, 72))
            .in_group(entry.group());
        rows.push(match entry.remove_command() {
            Some(_) => toggle.asking(&ops::remove_question(&entry.name)),
            None => toggle.undeletable(),
        });
        // Trust is asked for where it is missing; taking a pin away is
        // `/plugins untrust <name>`, as `/skills untrust` is.
        if entry.can_trust && !entry.pinned {
            rows.push(
                Row::action(&trust_id(entry), entry.trust_label(), false)
                    .describe(entry.trust_description())
                    .undeletable()
                    .keyed(&entry.name)
                    .in_group(entry.group()),
            );
        }
        let beneath = |rows: &mut Vec<Row>, key: usize, label: &str, words: &str, failed: bool| {
            let row = Row::fact(&format!("{id}:{key}"), label, Some(words))
                .quiet()
                .undeletable()
                .keyed(&entry.name)
                .in_group(entry.group());
            rows.push(if failed { row.failing() } else { row });
        };
        let mut key = 0;
        for hook in &entry.hooks {
            beneath(
                &mut rows,
                key,
                &format!("  {}", hook.point),
                &hook.rest(),
                hook.check.failed(),
            );
            key += 1;
        }
        for refused in &entry.refused {
            beneath(
                &mut rows,
                key,
                &format!("  {}", refused.point),
                &format!("refused: {} · {}", refused.reason, refused.outcome()),
                true,
            );
            key += 1;
        }
        for line in &entry.server_lines {
            beneath(&mut rows, key, "  runs", line, false);
            key += 1;
        }
        let parts = entry.parts_words();
        if !parts.is_empty() {
            beneath(&mut rows, key, "  includes", &parts, false);
            key += 1;
        }
        // What the loader found about its skills and servers (MCP turned
        // off, a skill skipped): the reason a count or a line is missing.
        for note in &entry.notes {
            let failed = note.starts_with("rejected") || note.starts_with("type invalid");
            beneath(&mut rows, key, "  note", note, failed);
            key += 1;
        }
    }
    rows.push(
        Row::action(sheet::RELOAD_ID, sheet::RELOAD_LABEL, false)
            .describe(sheet::RELOAD_DESCRIPTION)
            .undeletable()
            .in_group(sheet::ACTIONS_GROUP),
    );
    rows
}

fn first_chars(s: &str, max: usize) -> String {
    crate::ui_text::truncate_to_width(s.trim_end(), max)
}

impl SheetOwner for PluginsSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match event {
            SheetEvent::Toggle(id) => {
                let Some(command) = self.entry(&id).map(|entry| entry.switch_command(!entry.on))
                else {
                    return PanelAction::None;
                };
                self.carry_out(command, cfg, global_cfg, writer)
            }
            SheetEvent::Delete(id) => {
                let Some(command) = self.entry(&id).and_then(Entry::remove_command) else {
                    return PanelAction::None;
                };
                self.carry_out(command, cfg, global_cfg, writer)
            }
            SheetEvent::Run(id) if id == sheet::RELOAD_ID => {
                self.carry_out(Command::Reload, cfg, global_cfg, writer)
            }
            SheetEvent::Run(id) => {
                let Some(command) = self
                    .found
                    .iter()
                    .find(|entry| trust_id(entry) == id)
                    .and_then(Entry::trust_toggle)
                else {
                    return PanelAction::None;
                };
                self.carry_out(command, cfg, global_cfg, writer)
            }
            SheetEvent::Close => PanelAction::Close,
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
#[path = "plugins/tests.rs"]
pub(crate) mod testing;
