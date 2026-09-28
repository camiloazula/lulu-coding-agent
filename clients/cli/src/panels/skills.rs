//! `SkillsPanel`: browse discovered Agent Skills and trust/untrust project ones.

use std::path::PathBuf;
use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use agent::Config;
use capability_skills::{Skill, SkillRoot, SkillTrustState, SkillsConfigExt};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, pad, render_hints, render_table_list, split_panel, PanelAction,
};
use crate::theme::theme;

#[derive(Debug, Clone)]
struct Row {
    skill: Skill,
    trust: SkillTrustState,
}

#[derive(Debug)]
pub(crate) struct SkillsPanel {
    rows: Vec<Row>,
    idx: usize,
    workspace_dirs: Arc<[PathBuf]>,
    /// The session's profile, whose skill folders the panel lists.
    profile: agent::config::Profile,
}

impl SkillsPanel {
    pub(crate) fn new(
        cfg: &Config,
        profile: agent::config::Profile,
        workspace_dirs: Arc<[PathBuf]>,
    ) -> Self {
        let rows = build_rows(cfg, profile, &workspace_dirs);
        Self {
            rows,
            idx: 0,
            workspace_dirs,
            profile,
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (body, footer) = split_panel(area);
        let selected = self.idx.min(self.rows.len().saturating_sub(1));
        render_table_list(frame, body, self.rows.len(), selected, |i, is_sel| {
            let row = &self.rows[i];
            let skill = &row.skill;
            let root = skill.root.as_str();
            let trust = row.trust.as_str();
            let marker = match skill.root {
                SkillRoot::Global => "● ",
                SkillRoot::Project => match row.trust {
                    SkillTrustState::Trusted => "☑ ",
                    SkillTrustState::Session => "◐ ",
                    SkillTrustState::Untrusted => "☐ ",
                },
            };
            let name_color = if is_sel {
                theme().accent
            } else if matches!(
                row.trust,
                SkillTrustState::Trusted | SkillTrustState::Session
            ) {
                theme().text
            } else {
                theme().muted
            };
            Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(marker.to_string(), Style::default().fg(theme().accent)),
                Span::styled(
                    pad(&skill.name, 22),
                    Style::default().fg(name_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(pad(root, 8), Style::default().fg(theme().hint)),
                Span::styled(pad(trust, 10), Style::default().fg(theme().hint)),
                Span::styled(
                    first_chars(&skill.description, 72),
                    Style::default().fg(theme().hint),
                ),
            ])
        });

        render_hints(
            frame,
            footer,
            &[
                ("↑↓", "navigate"),
                ("↵/space", "trust/untrust"),
                ("r", "reload"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if handle_arrow_navigation(key, &mut self.idx, self.rows.len()) {
            return PanelAction::None;
        }

        if matches!(key.code, KeyCode::Char('r' | 'R')) {
            self.rebuild(cfg);
            return PanelAction::SkillsRefresh;
        }

        let toggle = matches!(key.code, KeyCode::Enter | KeyCode::Char(' '));
        if !toggle {
            return PanelAction::None;
        }
        let Some(row) = self.rows.get(self.idx).cloned() else {
            return PanelAction::None;
        };
        if row.skill.root == SkillRoot::Global {
            return PanelAction::None;
        }
        let Some(key) = capability_skills::skill_trust_key(&row.skill) else {
            return PanelAction::None;
        };
        let hash = row.skill.content_hash.clone();
        match row.trust {
            SkillTrustState::Trusted => {
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.remove_skill_trust_pin(&key);
                });
            }
            SkillTrustState::Session | SkillTrustState::Untrusted => {
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.set_skill_trust_pin(key.clone(), hash.clone());
                });
            }
        }
        self.rebuild(cfg);
        PanelAction::SkillsRefresh
    }

    fn rebuild(&mut self, cfg: &Config) {
        let selected = self.rows.get(self.idx).map(|row| row.skill.name.clone());
        self.rows = build_rows(cfg, self.profile, &self.workspace_dirs);
        self.idx = selected
            .and_then(|name| self.rows.iter().position(|row| row.skill.name == name))
            .unwrap_or(0)
            .min(self.rows.len().saturating_sub(1));
    }
}

fn build_rows(
    cfg: &Config,
    profile: agent::config::Profile,
    workspace_dirs: &[PathBuf],
) -> Vec<Row> {
    capability_skills::discover_for_profile(profile, workspace_dirs)
        .into_iter()
        .map(|skill| {
            let trust = capability_skills::trust_state_from_config(&skill, cfg);
            Row { skill, trust }
        })
        .collect()
}

fn first_chars(s: &str, max: usize) -> String {
    crate::ui_text::truncate_to_width(s.trim_end(), max)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut panel = SkillsPanel::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(cfg
            .skills_trusted_pins()
            .keys()
            .any(|key| key.ends_with(":project")));
        assert!(matches!(panel.rows[0].trust, SkillTrustState::Trusted));

        assert!(matches!(
            panel.handle_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
            PanelAction::SkillsRefresh
        ));
        assert!(!cfg
            .skills_trusted_pins()
            .keys()
            .any(|key| key.ends_with(":project")));
        assert!(matches!(panel.rows[0].trust, SkillTrustState::Untrusted));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn reload_key_rescans_rows() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "one");
        let workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);

        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::new(
            std::env::temp_dir().join(format!("lulu-skills-panel-reload-{}", std::process::id())),
        );
        let mut panel = SkillsPanel::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs);
        assert_eq!(panel.rows.len(), 1);

        write_project_skill(workspace.path(), "two");
        assert!(matches!(
            panel.handle_key(
                KeyEvent::from(KeyCode::Char('r')),
                &mut cfg,
                &mut global_cfg,
                &writer
            ),
            PanelAction::SkillsRefresh
        ));
        assert_eq!(panel.rows.len(), 2);
    }
}
