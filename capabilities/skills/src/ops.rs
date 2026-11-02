//! Managing a skill from inside lulu, for every frontend: `/skills new`,
//! `remove`, `trust`, `untrust`, `on` and `off`, and what they say.
//!
//! Lulu writes its own folders (`<lulu home>/skills`, a workspace's
//! `.lulu/skills`) and never another agent's: a skill in a convention folder
//! (`.claude/skills`, `.agents/skills`, `.codex/skills`) is switched and
//! trusted like any other, and never created or removed here. What changes
//! the config comes back as [`Change`]s for the client to write through its
//! own config path, then the client reloads the agent, as a sheet's flip does.

use std::path::PathBuf;

use config::StorageDirs;

use crate::discovery::LULU_PROJECT_RELATIVE;
use crate::sheet::{find, Change, Entry};
use crate::skill::{sha256_hex, validate_name, SkillRoot};
use crate::trust::{switch_key, trust_key};

/// What `/skills` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// The sheet, its filter holding the text (`reload` lands on Reload).
    Open(String),
    /// A new skill in lulu's global folder, or the workspace's (`--project`).
    New { name: String, project: bool },
    /// Remove a skill from lulu's folders; a client asks first.
    Remove(String),
    /// Trust a project skill for good, or take the pin away.
    Trust { name: String, trust: bool },
    /// Turn a skill on or off.
    Switch { name: String, on: bool },
    /// The words did not make a command: say how to write one.
    Usage,
}

/// How the forms of `/skills` are written.
pub const USAGE: &str = "Usage: /skills [text], or /skills new <name> [--project], \
     remove <name>, trust <name>, untrust <name>, on <name>, off <name>";

/// Read what follows `/skills`. A first word that is not a verb is the
/// sheet's filter text, as it always was.
#[must_use]
pub fn parse(arg: &str) -> Command {
    let words: Vec<&str> = arg.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Command::Open(String::new());
    };
    let named = |make: fn(String) -> Command| match words.as_slice() {
        [_, name] => make((*name).to_string()),
        _ => Command::Usage,
    };
    match first.to_ascii_lowercase().as_str() {
        "new" => {
            let project = words[1..].contains(&"--project");
            let names: Vec<&&str> = words[1..]
                .iter()
                .filter(|word| **word != "--project")
                .collect();
            match names.as_slice() {
                [name] => Command::New {
                    name: (**name).to_string(),
                    project,
                },
                _ => Command::Usage,
            }
        }
        "remove" => named(Command::Remove),
        "trust" => named(|name| Command::Trust { name, trust: true }),
        "untrust" => named(|name| Command::Trust { name, trust: false }),
        "on" => named(|name| Command::Switch { name, on: true }),
        "off" => named(|name| Command::Switch { name, on: false }),
        _ => Command::Open(arg.trim().to_string()),
    }
}

/// A skill lulu wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub name: String,
    /// Its `SKILL.md`, for the client to open or print.
    pub skill_md: PathBuf,
    /// The pin a project skill gets: lulu wrote it, and the pin is to this
    /// content, so an edit by anyone asks again.
    pub pin: Option<Change>,
}

impl Created {
    /// What a client says.
    #[must_use]
    pub fn words(&self) -> String {
        format!(
            "Created skill {} at {}; edit its SKILL.md.",
            self.name,
            self.skill_md.display()
        )
    }
}

/// The `SKILL.md` lulu writes for a new skill.
fn template(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: Say in one line when this skill should be used.\n---\n\
         Write the steps the agent follows when it uses this skill.\n"
    )
}

/// Write a new skill named `name` in lulu's global folder, or with
/// `project` in the first of `workspace_dirs`' `.lulu/skills`.
///
/// # Errors
///
/// The name is not one a skill may have, a skill of that name is listed
/// already (in `found`) or its folder is there, there is no workspace for a
/// project skill, or the file could not be written; each in words to show.
pub fn create(
    name: &str,
    project: bool,
    workspace_dirs: &[PathBuf],
    found: &[Entry],
) -> Result<Created, String> {
    validate_name(name).map_err(|error| format!("Not created: {error}."))?;
    if let Some(entry) = find(found, name) {
        return Err(format!(
            "A skill named {name} is already in {}; pick another name.",
            entry.folder_label()
        ));
    }
    let (root, workspace) = if project {
        let workspace = workspace_dirs
            .first()
            .ok_or("No workspace to put a project skill in.")?;
        (workspace.join(LULU_PROJECT_RELATIVE), Some(workspace))
    } else {
        (StorageDirs::lulu_home().skills_dir(), None)
    };
    let dir = root.join(name);
    if std::fs::symlink_metadata(&dir).is_ok() {
        return Err(format!(
            "{} is there already; pick another name.",
            dir.display()
        ));
    }
    let text = template(name);
    let skill_md = dir.join("SKILL.md");
    secure_storage::ensure_private_dir(&dir)
        .and_then(|()| secure_storage::write_private_atomic(&skill_md, text.as_bytes()))
        .map_err(|error| format!("Not created: {error}."))?;
    let pin = workspace.map(|workspace| Change::Pin {
        key: trust_key(workspace, name),
        hash: sha256_hex(text.as_bytes()),
    });
    Ok(Created {
        name: name.to_string(),
        skill_md,
        pin,
    })
}

/// A skill lulu removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    /// What the config no longer needs: its trust pin and its off entry.
    pub changes: Vec<Change>,
}

impl Removed {
    /// What a client says.
    #[must_use]
    pub fn words(&self) -> String {
        format!("Removed skill {}.", self.name)
    }
}

/// What a client asks before it removes a skill.
#[must_use]
pub fn remove_question(name: &str) -> String {
    format!("Remove skill {name}? Its folder is deleted.")
}

/// The words for a name no listed skill has.
#[must_use]
pub fn unknown(name: &str) -> String {
    format!("No skill named {name}; /skills lists them.")
}

/// Delete the folder of the skill named `name`, which must be in one of
/// lulu's own folders.
///
/// # Errors
///
/// No listed skill has the name, it is in another agent's folder, or the
/// folder could not be deleted; each in words to show.
pub fn remove(name: &str, found: &[Entry]) -> Result<Removed, String> {
    let entry = find(found, name).ok_or_else(|| unknown(name))?;
    if !entry.removable() {
        return Err(format!(
            "{name} is in {}, {}; lulu removes only the skills in its own folders.",
            entry.folder_label(),
            entry.managed_by().unwrap_or("not lulu's")
        ));
    }
    let dir = &entry.skill.dir;
    let real_dir = std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir());
    if !real_dir {
        return Err(format!(
            "{} is not a folder lulu can remove.",
            dir.display()
        ));
    }
    std::fs::remove_dir_all(dir).map_err(|error| format!("Not removed: {error}."))?;
    let mut changes = vec![Change::On {
        key: switch_key(&entry.skill),
    }];
    if let Some(unpin) = entry.trust_change(false) {
        changes.push(unpin);
    }
    Ok(Removed {
        name: name.to_string(),
        changes,
    })
}

/// Trust the project skill `name` for good, or take its pin away.
///
/// # Errors
///
/// No listed skill has the name, or its trust is no choice (a global skill,
/// or a project skill with no workspace to key a pin by).
pub fn trust(name: &str, trust: bool, found: &[Entry]) -> Result<(Change, String), String> {
    let entry = find(found, name).ok_or_else(|| unknown(name))?;
    if entry.skill.root == SkillRoot::Global {
        return Err(format!("{name} is a global skill: it is always trusted."));
    }
    let change = entry
        .trust_change(trust)
        .ok_or_else(|| format!("{name} has no workspace to keep its trust in."))?;
    let words = if trust {
        format!("Trusted skill {name}: it loads without asking.")
    } else {
        format!("Skill {name} asks before it loads again.")
    };
    Ok((change, words))
}

/// Turn the skill `name` on or off.
///
/// # Errors
///
/// No listed skill has the name.
pub fn switch(name: &str, on: bool, found: &[Entry]) -> Result<(Change, String), String> {
    let entry = find(found, name).ok_or_else(|| unknown(name))?;
    let key = switch_key(&entry.skill);
    Ok(if on {
        (Change::On { key }, format!("Skill {name} is on."))
    } else {
        (
            Change::Off { key },
            format!("Skill {name} is off: /skills lists it, and nothing else offers it."),
        )
    })
}

#[cfg(test)]
mod tests {
    use config::{Config, Profile};

    use super::*;
    use crate::sheet::entries;
    use crate::SkillsConfigExt as _;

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

    #[test]
    fn a_project_skill_is_created_pinned_listed_and_removed_with_its_config() {
        let workspace = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();

        let created = create("review", true, &dirs, &[]).unwrap();
        assert!(created.skill_md.ends_with(".lulu/skills/review/SKILL.md"));
        assert!(created.words().starts_with("Created skill review at "));
        created.pin.clone().unwrap().apply(&mut cfg);

        let found = entries(&cfg, Profile::Off, &dirs);
        let entry = find(&found, "review").unwrap();
        assert!(
            entry.pinned(),
            "lulu wrote it, so it is trusted to that content"
        );
        assert!(entry.removable());

        let refused = create("review", true, &dirs, &found).unwrap_err();
        assert!(refused.contains("already in .lulu/skills"), "{refused}");
        assert!(create("Bad Name", true, &dirs, &found)
            .unwrap_err()
            .starts_with("Not created"));

        let (off, words) = switch("review", false, &found).unwrap();
        off.apply(&mut cfg);
        assert!(words.starts_with("Skill review is off"));
        assert_eq!(cfg.skills_off().len(), 1);

        let removed = remove("review", &found).unwrap();
        assert_eq!(removed.words(), "Removed skill review.");
        for change in &removed.changes {
            change.apply(&mut cfg);
        }
        assert!(!created.skill_md.exists(), "its folder is gone");
        assert!(cfg.skills_off().is_empty() && cfg.skills_trusted_pins().is_empty());
        assert_eq!(remove("review", &[]).unwrap_err(), unknown("review"));
    }

    #[test]
    fn lulu_never_removes_a_convention_skill() {
        let workspace = tempfile::tempdir().unwrap();
        let dir = workspace.path().join(".claude/skills/theirs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: theirs\ndescription: d\n---\nbody\n",
        )
        .unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let found = entries(&Config::default(), Profile::Claude, &dirs);
        let refused = remove("theirs", &found).unwrap_err();
        assert!(refused.contains("managed by Claude Code"), "{refused}");
        assert!(dir.join("SKILL.md").exists());
        let (pin, _) = trust("theirs", true, &found).unwrap();
        assert!(
            matches!(pin, Change::Pin { .. }),
            "it is trusted like any other"
        );
    }
}
