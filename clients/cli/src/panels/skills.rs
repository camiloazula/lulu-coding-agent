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
use capability_skills::ops::{self, Command, Place, Removal, Step};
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
                Err(words) => Step::Refuse(words),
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
pub(crate) mod testing {
    use std::path::PathBuf;

    use capability_skills::sheet::{Entry, FolderRow};
    use capability_skills::{Folder, Skill, SkillRoot, SkillTrustState};

    use super::*;

    /// A skill `name` in `folder` under `/work/space` (a project one) or the
    /// home.
    fn skill(name: &str, root: SkillRoot, folder: Folder, dir: &str) -> Entry {
        Entry {
            skill: Skill {
                name: name.to_string(),
                description: format!("What {name} does"),
                body: String::new(),
                body_truncated: false,
                dir: PathBuf::from(dir).join(name),
                root,
                folder,
                workspace: (root == SkillRoot::Project).then(|| PathBuf::from("/work/space")),
                content_hash: name.to_string(),
            },
            trust: SkillTrustState::Untrusted,
            on: true,
        }
    }

    fn folder(label: &str, folder: Folder, count: usize, on: bool, exists: bool) -> FolderRow {
        let key = matches!(folder, Folder::Convention | Folder::Added).then(|| label.to_string());
        FolderRow {
            label: label.to_string(),
            count,
            exists,
            on,
            folder,
            key,
        }
    }

    /// The sheet of a session in `/work/space`: the Agents profile's folders
    /// on, the other conventions' off, a global folder and a project one the
    /// user added, a plugin's, and lulu's own.
    pub(crate) fn listing() -> SkillsSheet {
        let found = vec![
            skill(
                "lint",
                SkillRoot::Project,
                Folder::Convention,
                "/work/space/.agents/skills",
            ),
            skill(
                "release",
                SkillRoot::Project,
                Folder::Added,
                "/work/space/.github/skills",
            ),
            skill(
                "review",
                SkillRoot::Global,
                Folder::Lulu,
                "/home/me/.lulu/skills",
            ),
        ];
        let folders = vec![
            folder("~/.lulu/skills", Folder::Lulu, 1, true, true),
            folder("~/.agents/skills", Folder::Convention, 0, true, false),
            folder("~/.claude/skills", Folder::Convention, 4, false, true),
            folder("~/.codex/skills", Folder::Convention, 0, false, false),
            folder("~/shared-skills", Folder::Added, 3, true, true),
            folder(
                "~/.lulu/plugins/notes/skills",
                Folder::Plugin("notes".to_string()),
                2,
                true,
                true,
            ),
            folder(".lulu/skills", Folder::Lulu, 0, true, true),
            folder(".agents/skills", Folder::Convention, 1, true, true),
            folder(".claude/skills", Folder::Convention, 0, false, false),
            folder(".codex/skills", Folder::Convention, 0, false, false),
            folder(".github/skills", Folder::Added, 1, true, true),
        ];
        let sheet = Sheet::new("Skills", Scope::Saved, rows(&found, &folders))
            .with_note(sheet::NOTE)
            .deleting();
        SkillsSheet {
            found,
            folders,
            workspace_dirs: Arc::from(vec![PathBuf::from("/work/space")]),
            profile: agent::config::DEFAULT_PROFILE,
            sheet,
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use crossterm::event::{KeyCode, KeyEvent};

    use capability_skills::SkillsConfigExt as _;

    use super::*;
    use crate::panels::sheet::{RowKind, SheetOwner};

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
            Some(&RowKind::Toggle { on: false })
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

    /// `enter` on a convention's folder turns it on and off in the config and
    /// rereads the skills; lulu's own folder has no switch.
    #[test]
    fn enter_turns_a_conventions_folder_on_and_off() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "mine");
        let dir = workspace.path().join(".claude/skills/theirs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: theirs\ndescription: Theirs\n---\nBody\n",
        )
        .unwrap();
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();
        let mut panel = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);
        let folder = "folder:.claude/skills";
        let words = |panel: &SkillsSheet| {
            let row = panel.sheet.rows().iter().find(|row| row.id == folder);
            row.map(|row| (row.kind.clone(), row.description.clone()))
                .unwrap()
        };
        assert!(panel.found.iter().all(|found| found.skill.name != "theirs"));
        assert_eq!(
            words(&panel),
            (RowKind::Toggle { on: false }, String::new()),
            "off says so by its switch alone"
        );

        panel.sheet.set_focus(folder);
        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert_eq!(
            cfg.skills_folders()
                .iter()
                .map(|folder| (folder.path.as_str(), folder.on))
                .collect::<Vec<_>>(),
            [(".claude/skills", true)]
        );
        assert!(panel.found.iter().any(|found| found.skill.name == "theirs"));
        assert_eq!(
            words(&panel),
            (RowKind::Toggle { on: true }, "1 skill".to_string()),
            "on says how many skills it holds"
        );
        assert_eq!(
            panel.sheet.focused().map(|row| row.id.as_str()),
            Some(folder)
        );

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(panel.found.iter().all(|found| found.skill.name != "theirs"));

        // Lulu's own folder is a quiet fact: no switch, and `enter` leaves it.
        panel.sheet.set_focus("folder:.lulu/skills");
        let row = panel.sheet.focused().unwrap();
        assert!(matches!(row.kind, RowKind::Value { .. }) && row.quiet && row.undeletable);
    }

    /// `ctrl+d` on a folder the user added asks, then stops reading it in the
    /// capability's words; a convention's folder and lulu's own offer none.
    #[test]
    fn ctrl_d_stops_reading_a_folder_the_user_added_after_its_question() {
        let workspace = tempfile::tempdir().unwrap();
        let tools = workspace.path().join("tools/one");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::write(
            tools.join("SKILL.md"),
            "---\nname: one\ndescription: One\n---\nBody\n",
        )
        .unwrap();
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();
        agent::config_writer::apply_config_change(&mut cfg, &mut global_cfg, &writer, |c| {
            c.set_skill_folder("tools", true);
        });
        let mut panel = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);
        let ctrl_d = KeyEvent::new(KeyCode::Char('d'), crossterm::event::KeyModifiers::CONTROL);

        for undeletable in [
            "folder:.agents/skills",
            "folder:.claude/skills",
            "folder:.lulu/skills",
        ] {
            panel.sheet.set_focus(undeletable);
            assert!(matches!(
                panel.handle_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
                PanelAction::None
            ));
            assert_eq!(panel.sheet.asked(), None, "{undeletable} is not removable");
        }

        panel.sheet.set_focus("folder:tools");
        assert!(
            panel.found.iter().any(|found| found.skill.name == "one"),
            "the added folder's skill is listed"
        );
        assert!(matches!(
            panel.handle_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
            PanelAction::None
        ));
        assert_eq!(panel.sheet.asked(), Some("folder:tools"));
        assert_eq!(
            panel.sheet.focused().map(|row| row.question.as_str()),
            Some("Stop reading skills from tools? The folder stays on disk.")
        );
        assert!(!cfg.skills_folders().is_empty(), "asked first");
        let action = panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer);
        assert!(
            matches!(&action, PanelAction::SkillsRefreshWith(words)
                if words == "No longer reading skills from tools; the folder itself is untouched."),
            "{action:?}"
        );
        assert!(cfg.skills_folders().is_empty());
        assert!(tools.exists(), "the folder stays on disk");
        assert!(panel.found.iter().all(|found| found.skill.name != "one"));
        assert!(panel
            .sheet
            .rows()
            .iter()
            .all(|row| row.id != "folder:tools"));
    }

    /// Reload is the last row, under the folders: reachable by the cursor
    /// past every convention's folder.
    #[test]
    fn reload_is_reachable_below_the_folders() {
        let workspace = tempfile::tempdir().unwrap();
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();
        let mut panel = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);
        assert_eq!(
            panel.sheet.rows().last().map(|row| row.id.as_str()),
            Some(sheet::RELOAD_ID)
        );
        for _ in 0..panel.sheet.rows().len() {
            panel.handle_key(
                KeyEvent::from(KeyCode::Down),
                &mut cfg,
                &mut global_cfg,
                &writer,
            );
        }
        assert_eq!(
            panel.sheet.focused().map(|row| row.id.as_str()),
            Some(sheet::RELOAD_ID)
        );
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
