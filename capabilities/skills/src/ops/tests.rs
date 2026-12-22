//! The skill operations' tests: the forms, new and removed skills, and the folder forms.

use capabilities_core::workspace_fs::slash_spelled;

use super::*;
use crate::{SkillHomes, SkillsConfigExt as _};
use capabilities_core::PluginSkillRoot;
use config::{Config, Profile};
use tempfile::TempDir;

mod picked;

#[test]
fn the_forms_of_skills_are_read_and_anything_else_is_the_filter() {
    assert_eq!(parse(""), Command::Open(String::new()));
    assert_eq!(parse("reload"), Command::Open("reload".to_string()));
    assert_eq!(parse("rev"), Command::Open("rev".to_string()));
    assert_eq!(
        parse("new review"),
        Command::New {
            name: "review".to_string(),
            project: false
        }
    );
    assert_eq!(
        parse("new --project review"),
        Command::New {
            name: "review".to_string(),
            project: true
        }
    );
    assert_eq!(
        parse("remove review"),
        Command::Remove("review".to_string())
    );
    assert_eq!(
        parse("untrust review"),
        Command::Trust {
            name: "review".to_string(),
            trust: false
        }
    );
    assert_eq!(
        parse("off review"),
        Command::Switch {
            name: "review".to_string(),
            on: false
        }
    );
    assert_eq!(parse("new"), Command::Usage);
    assert_eq!(parse("remove a b"), Command::Usage);
}

fn place<'a>(cfg: &'a Config, profile: Profile, dirs: &'a [PathBuf]) -> Place<'a> {
    crate::tests::scratch_home();
    Place {
        config: cfg,
        homes: SkillHomes::machine(),
        profile,
        workspace_dirs: dirs,
        plugin_roots: &[],
    }
}

/// `place` with the plugins whose skills are read.
fn place_with<'a>(
    cfg: &'a Config,
    dirs: &'a [PathBuf],
    plugin_roots: &'a [PluginSkillRoot],
) -> Place<'a> {
    Place {
        plugin_roots,
        ..place(cfg, Profile::Agents, dirs)
    }
}

fn saved(step: SkillFormNext, cfg: &mut Config) -> Saved {
    let SkillFormNext::Save(saved) = step else {
        panic!("expected a save, got {step:?}");
    };
    for change in &saved.changes {
        change.apply(cfg);
    }
    saved
}

fn refused(step: SkillFormNext) -> String {
    let SkillFormNext::Refuse(words) = step else {
        panic!("expected a refusal, got {step:?}");
    };
    words
}

fn write_skill(dir: &Path, name: &str) {
    let dir = dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: d\n---\nbody\n"),
    )
    .unwrap();
}

fn new(name: &str) -> Command {
    Command::New {
        name: name.to_string(),
        project: true,
    }
}

/// `place` under `homes`, reading the agents' folders.
fn place_in<'a>(homes: &SkillHomes, cfg: &'a Config, dirs: &'a [PathBuf]) -> Place<'a> {
    Place {
        homes: homes.clone(),
        ..place(cfg, Profile::Agents, dirs)
    }
}

/// A place with homes of its own lists the skills under them, writes a new
/// global skill in the lulu home it was given, and writes a folder under the
/// user's home as `~/…`: nothing of the machine's homes is read or written.
#[test]
fn a_place_reads_and_writes_the_homes_it_is_given() {
    let (lulu, user) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let workspace = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    write_skill(&user.path().join(".agents/skills"), "from-user-home");
    write_skill(&lulu.path().join("skills"), "from-lulu-home");
    let mut cfg = Config::default();
    let given = SkillHomes {
        lulu: config::StorageDirs::at(lulu.path()),
        user: Some(user.path().to_path_buf()),
    };

    let names: Vec<String> = place_in(&given, &cfg, &dirs)
        .entries()
        .into_iter()
        .map(|entry| entry.skill.name)
        .collect();
    assert_eq!(names, ["from-lulu-home", "from-user-home"]);
    let listed = find(&place_in(&given, &cfg, &dirs).entries(), "from-user-home")
        .unwrap()
        .folder_label();
    assert_eq!(listed, "~/.agents/skills");

    let created = saved(
        run(
            Command::New {
                name: "fresh".to_string(),
                project: false,
            },
            &place_in(&given, &cfg, &dirs),
        ),
        &mut cfg,
    );
    assert_eq!(
        created.created.unwrap(),
        lulu.path().join("skills/fresh/SKILL.md")
    );

    let added = saved(
        run(
            Command::FolderAdd("~/more/skills".to_string()),
            &place_in(&given, &cfg, &dirs),
        ),
        &mut cfg,
    );
    assert!(added.words.contains("~/more/skills"), "{}", added.words);
    let rows = place_in(&given, &cfg, &dirs).folder_rows();
    assert!(
        rows.iter().any(|row| row.label == "~/more/skills"),
        "{rows:?}"
    );
}

#[test]
fn a_project_skill_is_created_pinned_listed_and_removed_with_its_config() {
    let workspace = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();

    let created = saved(
        run(new("review"), &place(&cfg, Profile::Off, &dirs)),
        &mut cfg,
    );
    let skill_md = created.created.unwrap();
    assert!(skill_md.ends_with(".lulu/skills/review/SKILL.md"));
    assert!(created.words.starts_with("Created skill review at "));

    let found = place(&cfg, Profile::Off, &dirs).entries();
    let entry = find(&found, "review").unwrap();
    assert!(
        entry.pinned(),
        "lulu wrote it, so it is trusted to that content"
    );
    assert!(entry.on && entry.removable());

    let again = refused(run(new("review"), &place(&cfg, Profile::Off, &dirs)));
    assert!(again.contains("already in .lulu/skills"), "{again}");
    let bad = refused(run(new("Bad Name"), &place(&cfg, Profile::Off, &dirs)));
    assert!(bad.starts_with("Not created"), "{bad}");

    let off = Command::Switch {
        name: "review".to_string(),
        on: false,
    };
    let words = saved(run(off, &place(&cfg, Profile::Off, &dirs)), &mut cfg).words;
    assert!(words.starts_with("Skill review is off"));
    assert_eq!(cfg.skills_off(), [switch_key(&entry.skill)].into());

    let remove = Command::Remove("review".to_string());
    let SkillFormNext::Ask(removal) = run(remove.clone(), &place(&cfg, Profile::Off, &dirs)) else {
        panic!("a removal asks first");
    };
    assert_eq!(removal.question, remove_question("review"));
    assert_eq!(removal.detail, ".lulu/skills");
    assert!(skill_md.exists(), "nothing is removed before the yes");
    let gone = saved(removal.confirm(&place(&cfg, Profile::Off, &dirs)), &mut cfg);
    assert_eq!(gone.words, "Removed skill review.");
    assert!(!skill_md.exists(), "its folder is gone");
    assert!(cfg.skills_off().is_empty() && cfg.skills_trusted_pins().is_empty());
    assert_eq!(
        refused(run(remove, &place(&cfg, Profile::Off, &dirs))),
        unknown("review")
    );
}

#[test]
fn lulu_never_removes_a_convention_skill() {
    let workspace = tempfile::tempdir().unwrap();
    write_skill(&workspace.path().join(".claude/skills"), "theirs");
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();
    let at = place(&cfg, Profile::Claude, &dirs);
    let words = refused(run(Command::Remove("theirs".to_string()), &at));
    assert!(words.contains("managed by Claude Code"), "{words}");
    assert!(workspace
        .path()
        .join(".claude/skills/theirs/SKILL.md")
        .exists());
    let trust = Command::Trust {
        name: "theirs".to_string(),
        trust: true,
    };
    let pinned = saved(run(trust, &at), &mut cfg);
    assert!(
        matches!(pinned.changes.as_slice(), [Change::Pin { .. }]),
        "it is trusted like any other"
    );
}

/// A new skill would win a name clash, so a name another profile's
/// folder of that kind holds is refused: the Claude profile's
/// `.claude/skills/review` is not hidden by a skill made under Off.
#[test]
fn a_new_skill_never_hides_another_profiles_skill() {
    let workspace = tempfile::tempdir().unwrap();
    write_skill(&workspace.path().join(".claude/skills"), "review");
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();
    let words = refused(run(new("review"), &place(&cfg, Profile::Off, &dirs)));
    assert!(words.contains("already in .claude/skills"), "{words}");
    assert!(!workspace.path().join(".lulu").exists());
}

/// Discovery reads no folder that is a link, so lulu writes none there:
/// a skill written through it would never be listed.
#[cfg(unix)]
#[test]
fn a_new_skill_is_never_written_through_a_link() {
    let workspace = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), workspace.path().join(".lulu")).unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();
    let words = refused(run(new("review"), &place(&cfg, Profile::Off, &dirs)));
    assert!(words.contains("is a link"), "{words}");
    assert!(std::fs::read_dir(elsewhere.path())
        .unwrap()
        .next()
        .is_none());
}

/// A folder that holds as many skills as discovery reads takes no more:
/// the new one would never be listed.
#[test]
fn a_full_folder_takes_no_new_skill() {
    let workspace = tempfile::tempdir().unwrap();
    let folder = workspace.path().join(".lulu/skills");
    for at in 0..MAX_SKILLS {
        write_skill(&folder, &format!("s{at:02}"));
    }
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();
    let words = refused(run(new("zzz"), &place(&cfg, Profile::Off, &dirs)));
    assert!(words.contains("the most lulu reads"), "{words}");
}

/// A yes removes the skill the question named, by its folder: when
/// another skill of the name took its place in the list meanwhile,
/// nothing is removed.
#[test]
fn a_removal_removes_only_the_skill_it_asked_about() {
    let workspace = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();
    saved(
        run(new("shadowed"), &place(&cfg, Profile::Off, &dirs)),
        &mut cfg,
    );
    let SkillFormNext::Ask(removal) = run(
        Command::Remove("shadowed".to_string()),
        &place(&cfg, Profile::Off, &dirs),
    ) else {
        panic!("a removal asks first");
    };
    // A global skill of the name wins the clash before the answer.
    let global = crate::tests::scratch_home().join(LULU_GLOBAL_RELATIVE);
    write_skill(&global, "shadowed");
    let words = refused(removal.confirm(&place(&cfg, Profile::Off, &dirs)));
    std::fs::remove_dir_all(global.join("shadowed")).unwrap();
    assert!(words.contains("nothing was removed"), "{words}");
    assert!(removal.dir.join("SKILL.md").exists());
}

fn folder_command(text: &str) -> Command {
    parse(&format!("folder {text}"))
}

#[test]
fn the_folder_forms_are_read_with_the_rest_of_the_line_as_the_path() {
    assert_eq!(
        folder_command("add ~/My Skills/x"),
        Command::FolderAdd("~/My Skills/x".to_string())
    );
    assert_eq!(
        folder_command("Remove   .claude/skills "),
        Command::FolderRemove(".claude/skills".to_string())
    );
    assert_eq!(
        folder_command("on tools"),
        Command::FolderSwitch {
            path: "tools".to_string(),
            on: true
        }
    );
    assert_eq!(
        folder_command("OFF  a b"),
        Command::FolderSwitch {
            path: "a b".to_string(),
            on: false
        }
    );
    for usage in [
        "folder",
        "folder add",
        "folder  on ",
        "folder frob x",
        "folder x",
    ] {
        assert_eq!(parse(usage), Command::Usage, "{usage}");
    }
    assert!(USAGE.contains("folder add <path>") && USAGE.contains("folder off <path>"));
    assert_eq!(parse("folders"), Command::Open("folders".to_string()));
}

/// Every folder form against a workspace and one plugin: what each saves
/// and says, and what it refuses and why.
#[test]
fn the_folder_forms_save_or_refuse_in_words() {
    let workspace = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let plugin = PluginSkillRoot {
        plugin: "notes".to_string(),
        plugin_dir: crate::tests::scratch_home().join("plugins/ops-notes"),
    };
    let mut cfg = Config::default();
    let roots = std::slice::from_ref(&plugin);
    let plugin_label = {
        let rows = place_with(&cfg, &dirs, roots).folder_rows();
        rows.iter()
            .find(|row| row.folder == Folder::Plugin("notes".to_string()))
            .unwrap()
            .label
            .clone()
    };

    let absolute = adding_saves_in_words(&mut cfg, &dirs, roots, &elsewhere);
    adding_refuses_in_words(&cfg, &dirs, roots, &workspace, &plugin_label, &absolute);
    removing_saves_or_refuses_in_words(&mut cfg, &dirs, roots, &plugin_label, &absolute);
    switching_saves_or_refuses_in_words(&mut cfg, &dirs, roots, &plugin_label);
}

/// The form that adds `path` as a skills folder.
fn add_folder(path: &str) -> Command {
    Command::FolderAdd(path.to_string())
}

/// The form that removes the skills folder `path`.
fn remove_folder(path: &str) -> Command {
    Command::FolderRemove(path.to_string())
}

/// The form that turns the skills folder `path` on or off.
fn switch_folder(path: &str, on: bool) -> Command {
    Command::FolderSwitch {
        path: path.to_string(),
        on,
    }
}

/// Adding saves a global folder and a project one, each with its words:
/// the global one, under `elsewhere`, as it was typed.
fn adding_saves_in_words(
    cfg: &mut Config,
    dirs: &[PathBuf],
    roots: &[PluginSkillRoot],
    elsewhere: &TempDir,
) -> String {
    // Add: global and project, each with its words and its change.
    let absolute = slash_spelled(&elsewhere.path().join("skills"));
    let words = saved(
        run(
            add_folder(&format!("{absolute}/")),
            &place_with(cfg, dirs, roots),
        ),
        cfg,
    )
    .words;
    assert_eq!(
        words,
        format!("Reading skills from {absolute}: always trusted, in every project.")
    );
    let words = saved(
        run(
            add_folder("./.github/skills/"),
            &place_with(cfg, dirs, roots),
        ),
        cfg,
    )
    .words;
    assert_eq!(
        words,
        "Reading skills from .github/skills in each project: its skills ask before they load."
    );
    saved(
        run(add_folder("~/my-skills"), &place_with(cfg, dirs, roots)),
        cfg,
    );
    assert_eq!(
        cfg.skills_folders()
            .iter()
            .map(|folder| (folder.path.as_str(), folder.on))
            .collect::<Vec<_>>(),
        [
            (absolute.as_str(), true),
            (".github/skills", true),
            ("~/my-skills", true)
        ]
    );
    let rows = place_with(cfg, dirs, roots).folder_rows();
    let added: Vec<&str> = rows
        .iter()
        .filter(|row| row.folder == Folder::Added)
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(added, [absolute.as_str(), "~/my-skills", ".github/skills"]);
    absolute
}

/// Adding refuses what it cannot add or already lists, `absolute` among them.
fn adding_refuses_in_words(
    cfg: &Config,
    dirs: &[PathBuf],
    roots: &[PluginSkillRoot],
    workspace: &TempDir,
    plugin_label: &str,
    absolute: &str,
) {
    // Add refuses what it cannot or already lists, by any spelling: an
    // absolute path to a folder the workspace's rows list is that row.
    let doubled = format!("{absolute}//");
    let inside = |relative: &str| workspace.path().join(relative).display().to_string();
    let (own, claude, agents) = (
        inside(".lulu/skills"),
        inside(".claude/skills"),
        inside(".agents/skills/"),
    );
    for (typed, expected) in [
        (own.as_str(), "lulu's own folder"),
        (
            claude.as_str(),
            "turn it on with /skills folder on .claude/skills",
        ),
        (agents.as_str(), "listed already, as .agents/skills"),
        ("../x", "`..` is not allowed"),
        ("", "Usage"),
        ("~", "home directory"),
        (".github/skills", "listed already"),
        (doubled.as_str(), "listed already"),
        (
            ".claude/skills",
            "turn it on with /skills folder on .claude/skills",
        ),
        (
            "~/.claude/skills/",
            "turn it on with /skills folder on ~/.claude/skills",
        ),
        (".agents/skills", "listed already"),
        (".lulu/skills", "lulu's own folder"),
        (plugin_label, "/plugins manages it"),
    ] {
        let words = refused(run(
            parse(&format!("folder add {typed}")),
            &place_with(cfg, dirs, roots),
        ));
        assert!(words.contains(expected), "{typed}: {words}");
    }
}

/// Removing saves only a folder the user added, `absolute` here.
fn removing_saves_or_refuses_in_words(
    cfg: &mut Config,
    dirs: &[PathBuf],
    roots: &[PluginSkillRoot],
    plugin_label: &str,
    absolute: &str,
) {
    // Remove: only a folder the user added.
    let words = saved(
        run(
            remove_folder(&format!("{absolute}/")),
            &place_with(cfg, dirs, roots),
        ),
        cfg,
    )
    .words;
    assert_eq!(
        words,
        format!("No longer reading skills from {absolute}; the folder itself is untouched.")
    );
    assert_eq!(
        folder_remove_question("~/my-skills"),
        "Stop reading skills from ~/my-skills? The folder stays on disk."
    );
    assert!(cfg
        .skills_folders()
        .iter()
        .all(|folder| folder.path != absolute));
    for (typed, expected) in [
        (
            ".claude/skills",
            "turn it off with /skills folder off .claude/skills",
        ),
        (".lulu/skills", "cannot remove it"),
        (plugin_label, "/plugins manages it"),
        ("nowhere/else", "not a listed skills folder"),
        ("../x", "`..` is not allowed"),
    ] {
        let words = refused(run(remove_folder(typed), &place_with(cfg, dirs, roots)));
        assert!(words.contains(expected), "{typed}: {words}");
    }
}

/// Switching saves a convention's folder or an added one, never lulu's or
/// a plugin's.
fn switching_saves_or_refuses_in_words(
    cfg: &mut Config,
    dirs: &[PathBuf],
    roots: &[PluginSkillRoot],
    plugin_label: &str,
) {
    // On and off: a convention's folder, one added, never lulu's or a plugin's.
    let words = saved(
        run(
            switch_folder(".claude/skills", true),
            &place_with(cfg, dirs, roots),
        ),
        cfg,
    )
    .words;
    assert_eq!(words, "Skills folder .claude/skills is on.");
    let words = saved(
        run(
            switch_folder(".github/skills/", false),
            &place_with(cfg, dirs, roots),
        ),
        cfg,
    )
    .words;
    assert_eq!(
        words,
        "Skills folder .github/skills is off: its skills are not read."
    );
    let kept: Vec<(String, bool)> = cfg
        .skills_folders()
        .into_iter()
        .map(|folder| (folder.path, folder.on))
        .collect();
    assert_eq!(
        kept,
        [
            (".github/skills".to_string(), false),
            ("~/my-skills".to_string(), true),
            (".claude/skills".to_string(), true),
        ]
    );
    let words = refused(run(
        switch_folder(".lulu/skills", false),
        &place_with(cfg, dirs, roots),
    ));
    assert!(
        words.contains("lulu always reads its own folders"),
        "{words}"
    );
    let words = refused(run(
        switch_folder(plugin_label, true),
        &place_with(cfg, dirs, roots),
    ));
    assert!(words.contains("/plugins"), "{words}");
    let words = refused(run(
        switch_folder("nowhere/else", true),
        &place_with(cfg, dirs, roots),
    ));
    assert!(
        words.contains("not a listed skills folder")
            && words.contains("/skills folder add nowhere/else"),
        "{words}"
    );
}

/// A plugin's folder is not the person's to add or remove: both forms say
/// the one sentence.
#[test]
fn a_plugins_folder_is_neither_added_nor_removed() {
    let workspace = tempfile::tempdir().unwrap();
    let dirs = [workspace.path().to_path_buf()];
    let plugin = PluginSkillRoot {
        plugin: "notes".to_string(),
        plugin_dir: crate::tests::scratch_home().join("plugins/ops-plugin-folder"),
    };
    let roots = std::slice::from_ref(&plugin);
    let cfg = Config::default();
    let folder = slash_spelled(
        &plugin
            .plugin_dir
            .join(crate::discovery::PLUGIN_SKILLS_RELATIVE),
    );
    for command in [
        Command::FolderAdd(folder.clone()),
        Command::FolderRemove(folder.clone()),
    ] {
        let words = refused(run(command, &place_with(&cfg, &dirs, roots)));
        assert_eq!(
            words,
            format!("{folder} is a plugin's folder; /plugins manages it.")
        );
    }
}
