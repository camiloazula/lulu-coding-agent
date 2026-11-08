//! The skills sheet (§10 `/skills`): the Agent Skills the session's
//! profile finds, by folder. Every skill is a toggle, on or off, a global one
//! too: `enter` flips it in the config, and an off skill is offered nowhere
//! else. The row's note says its trust and its folder; trust is changed by
//! `/skills trust` and `/skills untrust`, or by the question a project skill
//! asks before it loads. A skill in one of lulu's own folders is removed with
//! `ctrl+d`, after its question. Under Folders, each folder the session reads
//! with how many skills it holds, then the reload row. What the rows say and
//! every change are the skills capability's (`capability_skills::sheet`,
//! `capability_skills::ops`), the same in every frontend.

use std::path::PathBuf;
use std::sync::Arc;

use agent::Config;
use capability_skills::ops::{Place, Removal, Step};
use capability_skills::sheet::{self, Entry};
use capability_skills::PluginSkillRoot;
use lulu_sdk::capabilities::plugins::session_skill_roots;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use agent::config_writer::ConfigWriter;

#[derive(Debug)]
pub(crate) struct SkillsSheet {
    found: Vec<Entry>,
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
        let plugin_roots = session_skill_roots(cfg, &workspace_dirs);
        let found = sheet::entries(cfg, profile, &workspace_dirs, &plugin_roots);
        let rows = rows(&found, profile, &workspace_dirs, &plugin_roots);
        let sheet = Sheet::new("Skills", Scope::Saved, rows)
            .with_note(sheet::NOTE)
            .deleting();
        Self {
            found,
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
        let plugin_roots = session_skill_roots(cfg, &self.workspace_dirs);
        self.found = sheet::entries(cfg, self.profile, &self.workspace_dirs, &plugin_roots);
        self.sheet.set_rows(rows(
            &self.found,
            self.profile,
            &self.workspace_dirs,
            &plugin_roots,
        ));
    }

    /// Turn the skill of row `id` on or off.
    fn switch(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(change) = self
            .found
            .iter()
            .find(|found| found.id() == id)
            .map(Entry::switch)
        else {
            return PanelAction::None;
        };
        agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| change.apply(c));
        self.rebuild(cfg);
        PanelAction::SkillsRefresh
    }

    /// Remove the skill of row `id` from lulu's folder, after its question:
    /// the one in that row's folder, as the skills capability removes it.
    fn remove(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(entry) = self.found.iter().find(|found| found.id() == id) else {
            return PanelAction::None;
        };
        let plugin_roots = session_skill_roots(cfg, &self.workspace_dirs);
        let place = Place {
            config: cfg,
            profile: self.profile,
            workspace_dirs: &self.workspace_dirs,
            plugin_roots: &plugin_roots,
        };
        let step = match Removal::of(entry) {
            Ok(removal) => removal.confirm(&place),
            Err(words) => Step::Refuse(words),
        };
        match step {
            Step::Save(saved) => {
                agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
                    for change in &saved.changes {
                        change.apply(c);
                    }
                });
                self.rebuild(cfg);
                PanelAction::SkillsRefreshWith(saved.words)
            }
            Step::Refuse(words) => PanelAction::Message(words),
            Step::Open(_) | Step::Ask(_) => PanelAction::None,
        }
    }
}

/// Project skills first, then global ones, each a toggle under its root's
/// name with its trust and folder as its note; then each folder the session
/// reads and the reload action, under Folders.
fn rows(
    found: &[Entry],
    profile: agent::config::Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<Row> {
    let mut rows: Vec<Row> = found
        .iter()
        .map(|found| {
            let skill = &found.skill;
            let row = Row::toggle(&found.id(), &skill.name, found.on)
                .detail(&found.detail())
                .describe(&first_chars(&skill.description, 72))
                .in_group(found.group());
            if found.removable() {
                row.asking(&capability_skills::ops::remove_question(&skill.name))
            } else {
                row.undeletable()
            }
        })
        .collect();
    rows.extend(
        sheet::folder_rows(profile, workspace_dirs, plugin_roots, found)
            .iter()
            .map(|folder| {
                Row::fact(&folder.id(), &folder.label, Some(&folder.words()))
                    .quiet()
                    .undeletable()
                    .in_group(sheet::FOLDERS_GROUP)
            }),
    );
    rows.push(
        Row::action(sheet::RELOAD_ID, sheet::RELOAD_LABEL, false)
            .describe(sheet::RELOAD_DESCRIPTION)
            .undeletable()
            .in_group(sheet::FOLDERS_GROUP),
    );
    rows
}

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

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent};

    use capability_skills::SkillsConfigExt as _;

    use super::*;
    use crate::panels::sheet::SheetOwner;

    #[test]
    fn descriptions_truncate_by_terminal_cells() {
        let clipped = first_chars("你你你", 5);
        assert_eq!(clipped, "你你…");
        assert_eq!(crate::ui_text::display_width(&clipped), 5);
    }

    fn write_project_skill(workspace: &std::path::Path, name: &str) {
        let dir = workspace.join(".agents/skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test skill\n---\nBody\n"),
        )
        .unwrap();
    }

    fn enter_key() -> KeyEvent {
        KeyEvent::from(KeyCode::Enter)
    }

    #[test]
    fn enter_turns_a_skill_off_and_on_and_leaves_its_trust() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "project");
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);

        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();
        let mut panel = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);

        // `space` is not the toggle's key (§9.12: enter toggles): it is
        // filter text.
        assert!(matches!(
            panel.handle_key(
                KeyEvent::from(KeyCode::Char(' ')),
                &mut cfg,
                &mut global_cfg,
                &writer
            ),
            PanelAction::None
        ));
        assert!(cfg.skills_off().is_empty());
        assert_eq!(panel.sheet.filter_text(), " ");
        panel.sheet.handle_key(KeyEvent::from(KeyCode::Backspace));

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(
            cfg.skills_off().iter().any(|key| key.ends_with("/project")),
            "switched by its folder"
        );
        assert!(!panel.found[0].on);
        assert_eq!(
            panel.sheet.focused().map(|row| &row.kind),
            Some(&crate::panels::sheet::RowKind::Toggle { on: false })
        );
        assert!(
            cfg.skills_trusted_pins().is_empty(),
            "the switch is not trust"
        );

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(cfg.skills_off().is_empty());
        assert!(panel.found[0].on);
    }

    /// `ctrl+d` on a skill in lulu's own folder asks, then removes it; one in
    /// another agent's folder offers no `ctrl+d`.
    #[test]
    fn ctrl_d_removes_a_lulu_skill_after_its_question() {
        let workspace = tempfile::tempdir().unwrap();
        let dir = workspace.path().join(".lulu/skills/mine");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: mine\ndescription: Mine\n---\nBody\n",
        )
        .unwrap();
        write_project_skill(workspace.path(), "theirs");
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();
        let mut panel = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);
        let ctrl_d = KeyEvent::new(KeyCode::Char('d'), crossterm::event::KeyModifiers::CONTROL);

        panel.sheet.set_focus("project:theirs");
        assert!(matches!(
            panel.handle_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
            PanelAction::None
        ));
        assert!(workspace.path().join(".agents/skills/theirs").exists());

        panel.sheet.set_focus("project:mine");
        assert!(matches!(
            panel.handle_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
            PanelAction::None
        ));
        assert!(dir.exists(), "asked first");
        let action = panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer);
        assert!(
            matches!(&action, PanelAction::SkillsRefreshWith(words) if words == "Removed skill mine."),
            "{action:?}"
        );
        assert!(!dir.exists());
        assert!(panel.found.iter().all(|found| found.skill.name != "mine"));
    }

    /// `/skills <text>` opens the sheet with `text` in its filter: `reload`
    /// lands on the Reload row, a skill's name on that skill's row.
    #[test]
    fn an_argument_filters_the_sheet_to_the_rows_it_names() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "one");
        write_project_skill(workspace.path(), "two");
        let workspace_dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
        let cfg = Config::default();

        let reload = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs.clone())
            .filtered("reload");
        assert_eq!(reload.sheet.filter_text(), "reload");
        assert_eq!(
            reload.sheet.focused().map(|row| row.id.as_str()),
            Some(sheet::RELOAD_ID)
        );

        let two = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs.clone())
            .filtered("two");
        assert_eq!(
            two.sheet.focused().map(|row| row.label.as_str()),
            Some("two")
        );

        // No argument: the sheet as `/skills` opens it, unfiltered.
        let plain =
            SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs).filtered("");
        assert_eq!(plain.sheet.filter_text(), "");
    }

    #[test]
    fn the_reload_row_rescans_the_folders() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "one");
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);

        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();
        let mut panel = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);
        assert_eq!(panel.found.len(), 1);

        write_project_skill(workspace.path(), "two");
        // A bare `r` filters (§6.1); it never reloads.
        assert!(matches!(
            panel.handle_key(
                KeyEvent::from(KeyCode::Char('r')),
                &mut cfg,
                &mut global_cfg,
                &writer
            ),
            PanelAction::None
        ));
        assert_eq!(panel.found.len(), 1);
        panel.sheet.handle_key(KeyEvent::from(KeyCode::Backspace));
        panel.sheet.set_focus(sheet::RELOAD_ID);
        assert!(matches!(
            panel.handle_key(
                KeyEvent::from(KeyCode::Enter),
                &mut cfg,
                &mut global_cfg,
                &writer
            ),
            PanelAction::SkillsRefresh
        ));
        assert_eq!(panel.found.len(), 2);
        assert_eq!(
            panel.sheet.focused().map(|row| row.id.as_str()),
            Some(sheet::RELOAD_ID),
            "the focus stays on the reload row"
        );
    }
}
