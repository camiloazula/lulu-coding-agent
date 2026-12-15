//! The skills sheet (§10 `/skills`): the Agent Skills the session's
//! profile finds, by folder. Every skill is a toggle, on or off, a global one
//! too: `enter` flips it in the config, and an off skill is offered nowhere
//! else. The row's note says its trust and its folder; trust is changed by
//! `/skills trust` and `/skills untrust`, or by the question a project skill
//! asks before it loads. A skill in one of lulu's own folders is removed with
//! `ctrl+d`, after its question. Under Folders, each folder the session
//! lists with how many skills it holds, then the reload row: a convention's
//! folder or one the user added is a toggle (`enter` turns it on or off, its
//! words beside the label), and `ctrl+d` on one the user added stops reading
//! it, after its question; lulu's own folders and a plugin's are quiet facts.
//! A folder is added with `/skills folder add <path>`: the sheet has no field.
//! What the rows say and every change are the skills capability's
//! (`capability_skills::sheet`, `capability_skills::ops`), the same in every
//! frontend.

use std::path::PathBuf;
use std::sync::Arc;

use agent::Config;
use capability_skills::ops::{self, Command, Place, Removal, SkillFormNext};
use capability_skills::sheet::{self, Entry, FolderRow};
use lulu_sdk::capabilities::plugins::session_skill_roots;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use agent::config_writer::ConfigWriter;

/// The line under a folder row while it has the focus: how a folder is
/// added, since the sheet has no field to type one in.
const ADD_FOLDER_HINT: &str = "Add a folder with /skills folder add <path>";

#[derive(Debug)]
pub(crate) struct SkillsSheet {
    found: Vec<Entry>,
    /// The folders the sheet lists, as last read.
    folders: Vec<FolderRow>,
    workspace_dirs: Arc<[PathBuf]>,
    /// The session's profile, whose skill folders the sheet lists.
    profile: agent::config::Profile,
    sheet: Sheet,
}

impl SkillsSheet {
    pub(crate) fn new(
        cfg: &Config,
        profile: agent::config::Profile,
        workspace_dirs: Arc<[PathBuf]>,
    ) -> Self {
        let (found, folders) = read(cfg, profile, &workspace_dirs);
        let sheet = Sheet::new("Skills", Scope::Saved, rows(&found, &folders))
            .with_note(sheet::NOTE)
            .deleting();
        Self {
            found,
            folders,
            workspace_dirs,
            profile,
            sheet,
        }
    }

    /// The sheet with `text` typed into its filter, as `/skills <text>`
    /// opens it: the list narrows to the rows it names (`reload`, a skill's
    /// name), the first of them focused.
    pub(crate) fn filtered(mut self, text: &str) -> Self {
        self.sheet.paste(text);
        self
    }

    /// Discover the skills again, keeping the focus on its row.
    fn rebuild(&mut self, cfg: &Config) {
        let (found, folders) = read(cfg, self.profile, &self.workspace_dirs);
        self.sheet.set_rows(rows(&found, &folders));
        self.found = found;
        self.folders = folders;
    }

    /// Turn the skill or the folder of row `id` on or off.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn switch(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let change = self
            .found
            .iter()
            .find(|found| found.id() == id)
            .map(Entry::switch)
            .or_else(|| {
                self.folders
                    .iter()
                    .find(|folder| folder.id() == id)
                    .and_then(FolderRow::switch)
            });
        let Some(change) = change else {
            return PanelAction::None;
        };
        agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| change.apply(c));
        self.rebuild(cfg);
        PanelAction::SkillsRefresh
    }

    /// Remove the row `id` after its question: a skill from lulu's folder
    /// (the one in that row's folder, as the skills capability removes it),
    /// or a folder the user added from the places skills are read.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn remove(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let plugin_roots = session_skill_roots(cfg, &self.workspace_dirs);
        let place = Place {
            config: cfg,
            profile: self.profile,
            workspace_dirs: &self.workspace_dirs,
            plugin_roots: &plugin_roots,
        };
        let step = if let Some(entry) = self.found.iter().find(|found| found.id() == id) {
            match Removal::of(entry) {
                Ok(removal) => removal.confirm(&place),
                Err(words) => SkillFormNext::Refuse(words),
            }
        } else if let Some(folder) = self.folders.iter().find(|folder| folder.id() == id) {
            // The folder's own words, as `/skills folder remove` says them.
            match &folder.key {
                Some(key) => ops::run(Command::FolderRemove(key.clone()), &place),
                None => return PanelAction::None,
            }
        } else {
            return PanelAction::None;
        };
        match step {
            SkillFormNext::Save(saved) => {
                agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
                    for change in &saved.changes {
                        change.apply(c);
                    }
                });
                self.rebuild(cfg);
                PanelAction::SkillsRefreshWith(saved.words)
            }
            SkillFormNext::Refuse(words) => PanelAction::Message(words),
            SkillFormNext::Open(_) | SkillFormNext::Ask(_) => PanelAction::None,
        }
    }
}

/// What the session lists: the skills `profile` finds and the folders it
/// reads them from, under `cfg`.
fn read(
    cfg: &Config,
    profile: agent::config::Profile,
    workspace_dirs: &[PathBuf],
) -> (Vec<Entry>, Vec<FolderRow>) {
    let plugin_roots = session_skill_roots(cfg, workspace_dirs);
    let found = sheet::entries(cfg, profile, workspace_dirs, &plugin_roots);
    let folders = sheet::folder_rows(cfg, profile, workspace_dirs, &plugin_roots, &found);
    (found, folders)
}

/// Project skills first, then global ones, each a toggle under its root's
/// name with its trust and folder as its note; then each folder the session
/// lists and the reload action, under Folders. A folder with a switch is a
/// toggle with its words beside the label (an off one says `off` as the
/// toggle does); one without is a quiet fact.
fn rows(found: &[Entry], folders: &[FolderRow]) -> Vec<Row> {
    let mut rows: Vec<Row> = found
        .iter()
        .map(|found| {
            let skill = &found.skill;
            let row = Row::toggle(&found.id(), &skill.name, found.on)
                .detail(&found.detail())
                .describe(&first_chars(&skill.description, 72))
                .in_group(found.group());
            if found.removable() {
                row.asking(&ops::remove_question(&skill.name))
            } else {
                row.undeletable()
            }
        })
        .collect();
    rows.extend(folders.iter().map(folder_row));
    rows.push(
        Row::action(sheet::RELOAD_ID, sheet::RELOAD_LABEL, false)
            .describe(sheet::RELOAD_DESCRIPTION)
            .undeletable()
            .in_group(sheet::FOLDERS_GROUP),
    );
    rows
}

/// One folder under Folders.
fn folder_row(folder: &FolderRow) -> Row {
    let row = if folder.switch().is_some() {
        let words = if folder.on {
            folder.words()
        } else {
            String::new()
        };
        Row::toggle(&folder.id(), &folder.label, folder.on).describe(&words)
    } else {
        Row::fact(&folder.id(), &folder.label, Some(&folder.words())).quiet()
    }
    .detail(ADD_FOLDER_HINT)
    .in_group(sheet::FOLDERS_GROUP);
    if folder.removable() {
        row.asking(&ops::folder_remove_question(&folder.label))
    } else {
        row.undeletable()
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn first_chars(s: &str, max: usize) -> String {
    crate::ui_text::truncate_to_width(s.trim_end(), max)
}

impl SheetOwner for SkillsSheet {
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
            SheetEvent::Toggle(id) => self.switch(&id, cfg, global_cfg, writer),
            SheetEvent::Delete(id) => self.remove(&id, cfg, global_cfg, writer),
            SheetEvent::Run(id) if id == sheet::RELOAD_ID => {
                self.rebuild(cfg);
                PanelAction::SkillsRefresh
            }
            SheetEvent::Close => PanelAction::Close,
            _ => PanelAction::None,
        }
    }
}

/// A listing of the sheet that reads neither the home nor a workspace, for
/// the golden screen: its folders and skills are the fixture's, so the screen
/// is the same on every machine.
#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests;
