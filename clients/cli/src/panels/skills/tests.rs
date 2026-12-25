//! The skills sheet: switching skills and folders, removing, reloading, filtering.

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

/// Write the project skill `name` in `workspace`, and leave the developer's own
/// global skills out of what the sheet finds.
fn write_project_skill(workspace: &std::path::Path, name: &str) {
    crate::panels::plugins::testing::fixtures::scratch_home();
    let dir = workspace.join(".agents").join("skills").join(name);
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

    // `space` is not the toggle's key (enter toggles): it is
    // filter text.
    assert!(matches!(
        panel.take_key(
            KeyEvent::from(KeyCode::Char(' ')),
            &mut cfg,
            &mut global_cfg,
            &writer
        ),
        PanelAction::None
    ));
    assert!(cfg.skills_off().is_empty());
    assert_eq!(panel.sheet.filter_text(), " ");
    panel.sheet.apply_key(KeyEvent::from(KeyCode::Backspace));

    assert!(matches!(
        panel.take_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
        PanelAction::SkillsRefresh
    ));
    assert!(
        cfg.skills_off()
            .iter()
            .any(|key| std::path::Path::new(key).ends_with("project")),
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
        panel.take_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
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
        panel.take_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
        PanelAction::None
    ));
    assert!(workspace.path().join(".agents/skills/theirs").exists());

    panel.sheet.set_focus("project:mine");
    assert!(matches!(
        panel.take_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
        PanelAction::None
    ));
    assert!(dir.exists(), "asked first");
    let action = panel.take_key(enter_key(), &mut cfg, &mut global_cfg, &writer);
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
        panel.take_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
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
        panel.take_key(enter_key(), &mut cfg, &mut global_cfg, &writer),
        PanelAction::SkillsRefresh
    ));
    assert!(panel.found.iter().all(|found| found.skill.name != "theirs"));

    // Lulu's own folder is a quiet fact: no switch, and `enter` leaves it.
    panel.sheet.set_focus("folder:.lulu/skills");
    let row = panel.sheet.focused().unwrap();
    assert!(matches!(row.kind, RowKind::Value { .. }) && row.quiet && row.keys.undeletable);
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
    agent::config_writer::apply_config_change(&mut cfg, &mut global_cfg, &writer, |change| {
        change.set_skill_folder("tools", true);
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
            panel.take_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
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
        panel.take_key(ctrl_d, &mut cfg, &mut global_cfg, &writer),
        PanelAction::None
    ));
    assert_eq!(panel.sheet.asked(), Some("folder:tools"));
    assert_eq!(
        panel.sheet.focused().map(|row| row.question.words.as_str()),
        Some("Stop reading skills from tools? The folder stays on disk.")
    );
    assert!(!cfg.skills_folders().is_empty(), "asked first");
    let action = panel.take_key(enter_key(), &mut cfg, &mut global_cfg, &writer);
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
        panel.take_key(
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
    let plain = SkillsSheet::new(&cfg, agent::config::DEFAULT_PROFILE, workspace_dirs).filtered("");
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
    // A bare `r` filters; it never reloads.
    assert!(matches!(
        panel.take_key(
            KeyEvent::from(KeyCode::Char('r')),
            &mut cfg,
            &mut global_cfg,
            &writer
        ),
        PanelAction::None
    ));
    assert_eq!(panel.found.len(), 1);
    panel.sheet.apply_key(KeyEvent::from(KeyCode::Backspace));
    panel.sheet.set_focus(sheet::RELOAD_ID);
    assert!(matches!(
        panel.take_key(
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
