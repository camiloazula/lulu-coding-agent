//! What the Skills sheet lists and does: trust, switches, folder rows, plugins' skills.

use super::*;

fn write_skill(workspace: &Path, folder: &str, name: &str) {
    let dir = workspace.join(folder).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Test skill\n---\nBody\n"),
    )
    .unwrap();
}

fn entry_named(cfg: &Config, dirs: &[PathBuf], name: &str) -> Entry {
    crate::tests::scratch_home();
    entries(cfg, config::DEFAULT_PROFILE, dirs, &[])
        .into_iter()
        .find(|entry| entry.skill.name == name)
        .unwrap()
}

#[test]
fn a_project_skill_asks_until_its_trust_is_pinned_and_then_unpinned() {
    let workspace = tempfile::tempdir().unwrap();
    write_skill(workspace.path(), ".agents/skills", "project");
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();

    let entry = entry_named(&cfg, &dirs, "project");
    assert_eq!(entry.group(), "Project");
    assert_eq!(
        entry.detail(),
        "Asks before it loads · .agents/skills · shared with other agents"
    );
    assert!(entry.can_trust() && !entry.pinned());
    entry.trust_change(true).unwrap().apply(&mut cfg);
    assert!(cfg
        .skills_trusted_pins()
        .keys()
        .any(|key| key.ends_with(":project")));

    let entry = entry_named(&cfg, &dirs, "project");
    assert_eq!(entry.trust_words(), "Trusted: loads without asking");
    entry.trust_change(false).unwrap().apply(&mut cfg);
    assert!(cfg.skills_trusted_pins().is_empty());
}

#[test]
fn every_skill_switches_on_and_off_a_global_one_too() {
    let mut cfg = Config::default();
    let global = Entry {
        skill: Skill {
            name: "global".to_string(),
            description: "d".to_string(),
            body: String::new(),
            body_truncated: false,
            dir: PathBuf::from("/nowhere/.claude/skills/global"),
            root: SkillRoot::Global,
            folder: Folder::Convention,
            workspace: None,
            content_hash: "h".to_string(),
        },
        trust: SkillTrustState::Trusted,
        on: true,
        homes: SkillHomes::machine(),
    };
    assert_eq!(global.group(), "Global");
    assert_eq!(global.id(), "global:global");
    assert!(!global.can_trust(), "a global skill is always trusted");
    assert_eq!(global.trust_change(true), None);
    assert_eq!(
        global.managed_by().as_deref(),
        Some("managed by Claude Code")
    );
    assert!(
        !global.removable(),
        "lulu never removes another agent's skill"
    );

    global.switch().apply(&mut cfg);
    assert!(
        cfg.skills_off().contains("/nowhere/.claude/skills/global"),
        "turned off, by its folder"
    );
    let off = Entry {
        on: false,
        ..global
    };
    off.switch().apply(&mut cfg);
    assert!(
        cfg.skills_off().is_empty(),
        "on again, and the list is gone"
    );
}

/// A skill is switched by its own folder: lulu's `review` off leaves the
/// `.claude/skills/review` it hides on, for the profile that reads it
/// alone.
#[test]
fn skills_of_one_name_in_two_folders_are_switched_apart() {
    let workspace = tempfile::tempdir().unwrap();
    write_skill(workspace.path(), ".lulu/skills", "review");
    write_skill(workspace.path(), ".claude/skills", "review");
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();
    let entry = entry_named(&cfg, &dirs, "review");
    assert!(entry.on && entry.removable());
    assert_eq!(entry.folder_label(), ".lulu/skills");
    entry.switch().apply(&mut cfg);
    let off = cfg.skills_off();
    assert_eq!(off, [switch_key(&entry.skill)].into());
    assert!(!off.contains(
        &workspace
            .path()
            .join(".claude/skills/review")
            .display()
            .to_string()
    ));
    assert!(!entry_named(&cfg, &dirs, "review").on);
}

#[test]
fn the_folder_rows_say_how_many_skills_each_folder_holds() {
    crate::tests::scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    write_skill(workspace.path(), ".lulu/skills", "one");
    write_skill(workspace.path(), ".lulu/skills", "two");
    let dirs = [workspace.path().to_path_buf()];
    let found = entries(&Config::default(), Profile::Claude, &dirs, &[]);
    let rows = folder_rows(&Config::default(), Profile::Claude, &dirs, &[], &found);
    let project: Vec<(String, String)> = rows
        .iter()
        .filter(|row| !row.label.starts_with('~') && !row.label.starts_with('/'))
        .map(|row| (row.label.clone(), row.words()))
        .collect();
    assert_eq!(
        project,
        [
            (".lulu/skills".to_string(), "2 skills".to_string()),
            (".claude/skills".to_string(), "missing".to_string()),
            (".agents/skills".to_string(), "off".to_string()),
            (".codex/skills".to_string(), "off".to_string()),
        ]
    );
    assert_eq!(
        rows[0].folder,
        Folder::Lulu,
        "lulu's global folder comes first"
    );
}

#[test]
fn project_skills_come_before_global_ones() {
    crate::tests::scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    write_skill(workspace.path(), ".agents/skills", "one");
    let found = entries(
        &Config::default(),
        config::DEFAULT_PROFILE,
        &[workspace.path().to_path_buf()],
        &[],
    );
    let roots: Vec<_> = found.iter().map(|entry| entry.skill.root).collect();
    let mut sorted = roots.clone();
    sorted.sort_by_key(|root| std::cmp::Reverse(*root));
    assert_eq!(roots, sorted);
}

/// A plugin's folder: `<plugin>/skills/<name>/SKILL.md`.
fn plugin_root(dir: &Path, plugin: &str, skills: &[&str]) -> PluginSkillRoot {
    for name in skills {
        write_skill(dir, "skills", name);
    }
    PluginSkillRoot {
        plugin: plugin.to_string(),
        plugin_dir: dir.to_path_buf(),
    }
}

/// A fixture plugin with two skills shows them in the sheet with the
/// plugin named: trusted as the plugin is, a folder lulu never writes.
#[test]
fn a_plugins_skills_are_listed_with_the_plugin_as_their_source() {
    // A global plugin: `<lulu home>/plugins/<folder>`.
    let plugin = crate::tests::scratch_home().join("plugins/sheet-notes");
    let root = plugin_root(&plugin, "notes", &["one", "two"]);
    let dirs: [PathBuf; 0] = [];
    let found = entries(
        &Config::default(),
        Profile::Off,
        &dirs,
        std::slice::from_ref(&root),
    );
    let mine: Vec<&Entry> = found
        .iter()
        .filter(|entry| entry.plugin() == Some("notes"))
        .collect();
    assert_eq!(mine.len(), 2);
    let one = mine.iter().find(|entry| entry.skill.name == "one").unwrap();
    assert_eq!(one.skill.folder, Folder::Plugin("notes".to_string()));
    assert_eq!(one.trust, SkillTrustState::Trusted);
    assert!(!one.removable() && !one.can_trust());
    assert_eq!(one.managed_by().as_deref(), Some("plugin notes"));
    assert!(
        one.detail().starts_with("Always trusted · ") && one.detail().ends_with(" · plugin notes"),
        "{}",
        one.detail()
    );
    // Written from the home, as lulu's own global folder is, never as a
    // project plugin's.
    assert_eq!(
        one.folder_label(),
        tilde(&SkillHomes::machine(), &plugin.join("skills"))
    );

    // The Folders rows list the plugin's folder with its count.
    let rows = folder_rows(&Config::default(), Profile::Off, &dirs, &[root], &found);
    let row = rows
        .iter()
        .find(|row| row.folder == Folder::Plugin("notes".to_string()))
        .unwrap();
    assert_eq!(row.count, 2);
    assert_eq!(row.words(), "2 skills");
}

/// A project plugin's folder is written from its workspace, as a project
/// skill's is.
#[test]
fn a_project_plugins_folder_reads_from_its_workspace() {
    let workspace = Path::new("/work/space");
    let folder = workspace.join(".lulu/plugins/notes/skills");
    assert_eq!(
        folder_label(
            &SkillHomes::machine(),
            &folder,
            None,
            &Folder::Plugin("notes".to_string())
        ),
        ".lulu/plugins/notes/skills"
    );
}

/// A project folder the user added is shown relative to its workspace at
/// any depth, its skills ask before they load, and the pin is keyed
/// `{workspace}:{name}` as every project skill's is: a pin written for a
/// `.agents/skills` skill before folders were the user's still matches.
#[test]
fn an_added_project_folder_of_any_depth_is_untrusted_until_pinned_by_the_workspace_key() {
    let workspace = tempfile::tempdir().unwrap();
    write_skill(workspace.path(), "a/b/c/skills", "deep");
    write_skill(workspace.path(), "tools", "shallow");
    write_skill(workspace.path(), ".agents/skills", "plain");
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();
    cfg.set_skill_folder("a/b/c/skills", true);
    cfg.set_skill_folder("tools", true);

    let deep = entry_named(&cfg, &dirs, "deep");
    assert_eq!(deep.skill.folder, Folder::Added);
    assert_eq!(deep.trust, SkillTrustState::Untrusted);
    assert_eq!(deep.folder_label(), "a/b/c/skills");
    assert_eq!(
        deep.detail(),
        "Asks before it loads · a/b/c/skills · a folder you added"
    );
    assert_eq!(entry_named(&cfg, &dirs, "shallow").folder_label(), "tools");
    let key = format!("{}:deep", workspace.path().display());
    assert_eq!(skill_trust_key(&deep.skill), Some(key.clone()));
    assert!(
        !deep.removable(),
        "lulu never removes a skill in a folder you added"
    );

    deep.trust_change(true).unwrap().apply(&mut cfg);
    assert!(cfg.skills_trusted_pins().contains_key(&key));
    assert!(entry_named(&cfg, &dirs, "deep").pinned());

    // A pin as it was written for a convention folder's skill.
    let plain = entry_named(&cfg, &dirs, "plain");
    cfg.set_skill_trust_pin(
        format!("{}:plain", workspace.path().display()),
        plain.skill.content_hash,
    );
    assert!(entry_named(&cfg, &dirs, "plain").pinned());
}

/// The Folders rows carry their switch, and a folder the user added its
/// removal; lulu's own folders and a plugin's have neither.
#[test]
fn the_folder_rows_switch_and_the_ones_the_user_added_remove() {
    crate::tests::scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    write_skill(workspace.path(), "tools", "one");
    let plugin = crate::tests::scratch_home().join("plugins/row-notes");
    let root = plugin_root(&plugin, "rows", &["two"]);
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();
    cfg.set_skill_folder("tools", true);
    let found = entries(&cfg, Profile::Agents, &dirs, std::slice::from_ref(&root));
    let rows = folder_rows(&cfg, Profile::Agents, &dirs, &[root], &found);
    let row = |label: &str| rows.iter().find(|row| row.label == label).unwrap();

    let lulu = row(".lulu/skills");
    assert!(lulu.on && lulu.key.is_none());
    assert!(lulu.switch().is_none() && !lulu.removable() && lulu.remove().is_none());
    let rows_plugin = rows
        .iter()
        .find(|row| row.folder == Folder::Plugin("rows".to_string()))
        .unwrap();
    assert!(rows_plugin.switch().is_none() && rows_plugin.remove().is_none());

    let own = row(".agents/skills");
    assert!(own.on && own.folder == Folder::Convention && !own.removable());
    assert_eq!(
        own.switch(),
        Some(Change::Folder {
            path: ".agents/skills".to_string(),
            on: false
        })
    );
    let claude = row(".claude/skills");
    assert!(!claude.on);
    assert_eq!(claude.words(), "off", "off comes before missing");
    assert_eq!(
        claude.switch(),
        Some(Change::Folder {
            path: ".claude/skills".to_string(),
            on: true
        })
    );
    assert!(
        claude.remove().is_none(),
        "a convention's folder is only switched"
    );

    let added = row("tools");
    assert_eq!(added.folder, Folder::Added);
    assert_eq!((added.count, added.words()), (1, "1 skill".to_string()));
    assert!(added.removable());
    added.remove().unwrap().apply(&mut cfg);
    assert!(cfg.skills_folders().is_empty());
    let after = folder_rows(&cfg, Profile::Agents, &dirs, &[], &[]);
    assert!(after.iter().all(|row| row.label != "tools"));
}
