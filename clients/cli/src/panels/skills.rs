//! The skills sheet (§10 `/skills`): the Agent Skills the session's
//! profile finds, by folder. A project skill is a toggle, its trust: `enter`
//! pins it trusted in the config or removes the pin. A global skill is
//! always trusted, so it is locked. The last row reloads the folders.

use std::path::PathBuf;
use std::sync::Arc;

use agent::Config;
use capability_skills::{Skill, SkillRoot, SkillTrustState, SkillsConfigExt};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use agent::config_writer::ConfigWriter;

/// The reload row's id; a skill's is `root:name`.
const RELOAD: &str = "reload";

#[derive(Debug, Clone)]
struct Found {
    skill: Skill,
    trust: SkillTrustState,
}

#[derive(Debug)]
pub(crate) struct SkillsSheet {
    found: Vec<Found>,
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
        let found = discover(cfg, profile, &workspace_dirs);
        let sheet = Sheet::new("Skills", Scope::Saved, rows(&found)).with_note(
            "Project skills ask before they load until you trust them; global skills are always trusted.",
        );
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
        self.found = discover(cfg, self.profile, &self.workspace_dirs);
        self.sheet.set_rows(rows(&self.found));
    }

    /// Pin or unpin the trust of the project skill row `id`.
    fn toggle_trust(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(found) = self.found.iter().find(|found| row_id(&found.skill) == id) else {
            return PanelAction::None;
        };
        if found.skill.root == SkillRoot::Global {
            return PanelAction::None;
        }
        let Some(key) = capability_skills::skill_trust_key(&found.skill) else {
            return PanelAction::None;
        };
        let hash = found.skill.content_hash.clone();
        match found.trust {
            SkillTrustState::Trusted => {
                agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.remove_skill_trust_pin(&key);
                });
            }
            SkillTrustState::Session | SkillTrustState::Untrusted => {
                agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.set_skill_trust_pin(key.clone(), hash.clone());
                });
            }
        }
        self.rebuild(cfg);
        PanelAction::SkillsRefresh
    }
}

fn discover(
    cfg: &Config,
    profile: agent::config::Profile,
    workspace_dirs: &[PathBuf],
) -> Vec<Found> {
    capability_skills::discover_for_profile(profile, workspace_dirs)
        .into_iter()
        .map(|skill| {
            let trust = capability_skills::trust_state_from_config(&skill, cfg);
            Found { skill, trust }
        })
        .collect()
}

/// Project skills first, then global ones, each under its folder's name;
/// then the reload action.
fn rows(found: &[Found]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (root, group) in [
        (SkillRoot::Project, "Project"),
        (SkillRoot::Global, "Global"),
    ] {
        for found in found.iter().filter(|found| found.skill.root == root) {
            let skill = &found.skill;
            let row = if root == SkillRoot::Global {
                Row::locked(&row_id(skill), &skill.name)
            } else {
                // `on` is a pin in the config; a grant for this session only
                // is not one, so it shows `off` and says so.
                let row = Row::toggle(
                    &row_id(skill),
                    &skill.name,
                    found.trust == SkillTrustState::Trusted,
                );
                match found.trust {
                    SkillTrustState::Trusted => row.detail("Trusted: loads without asking"),
                    SkillTrustState::Session => {
                        row.detail("Trusted for this session only; enter trusts it for good")
                    }
                    SkillTrustState::Untrusted => row.detail("Untrusted: asks before it loads"),
                }
            };
            rows.push(
                row.describe(&first_chars(&skill.description, 72))
                    .in_group(group),
            );
        }
    }
    rows.push(
        Row::action(RELOAD, "Reload", false)
            .describe("Look for skills again")
            .in_group("Folders"),
    );
    rows
}

/// A skill's row id: its folder and its name, since a project skill and a
/// global one may share a name.
fn row_id(skill: &Skill) -> String {
    format!("{}:{}", skill.root.as_str(), skill.name)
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
            SheetEvent::Toggle(id) => self.toggle_trust(&id, cfg, global_cfg, writer),
            SheetEvent::Run(id) if id == RELOAD => {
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
    fn project_skill_toggle_writes_and_removes_trust_pin() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "project");
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);

        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let path = std::env::temp_dir().join(format!(
            "lulu-skills-panel-{}-{}.yaml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let writer = ConfigWriter::new(path.clone());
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
        assert!(cfg.skills_trusted_pins().is_empty());
        assert_eq!(panel.sheet.filter_text(), " ");
        panel.sheet.handle_key(KeyEvent::from(KeyCode::Backspace));

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(cfg
            .skills_trusted_pins()
            .keys()
            .any(|key| key.ends_with(":project")));
        assert!(matches!(panel.found[0].trust, SkillTrustState::Trusted));
        assert_eq!(
            panel.sheet.focused().map(|row| &row.kind),
            Some(&crate::panels::sheet::RowKind::Toggle { on: true })
        );

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(!cfg
            .skills_trusted_pins()
            .keys()
            .any(|key| key.ends_with(":project")));
        assert!(matches!(panel.found[0].trust, SkillTrustState::Untrusted));
        std::fs::remove_file(path).ok();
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
            Some(RELOAD)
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
        panel.sheet.set_focus(RELOAD);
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
            Some(RELOAD),
            "the focus stays on the reload row"
        );
    }
}
