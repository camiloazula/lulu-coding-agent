use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs;

use crate::skill::{Skill, SkillRoot, MAX_SKILL_BODY_BYTES};

pub const MAX_SKILLS: usize = 50;

/// The skills subdirectory under each base (`~` and the workspace root). Kept as
/// a *relative* path — not pre-joined into the base — so the nofollow helpers
/// symlink-check the `.lulu` and `skills` components at every level. Passing the
/// already-joined directory as the base would let `canonicalize` silently
/// resolve a hostile `.lulu/skills` symlink and escape the intended root.
const SKILLS_RELATIVE: &str = ".lulu/skills";

#[derive(Debug, Clone)]
pub(crate) struct SkillRoots {
    /// Base for global skills — the user's home dir (trusted root).
    pub global_base: Option<PathBuf>,
    /// Base for project skills — the first workspace root (untrusted content).
    pub project_base: Option<PathBuf>,
}

pub(crate) fn default_roots() -> SkillRoots {
    SkillRoots {
        global_base: dirs_next::home_dir(),
        project_base: capabilities_core::workspace_dirs().into_iter().next(),
    }
}

pub(crate) fn discover(roots: &SkillRoots) -> Vec<Skill> {
    let mut skills: BTreeMap<String, Skill> = BTreeMap::new();
    if let Some(global) = &roots.global_base {
        for skill in discover_root(global, SkillRoot::Global) {
            skills.insert(skill.name.clone(), skill);
        }
    }
    if let Some(project) = &roots.project_base {
        for skill in discover_root(project, SkillRoot::Project) {
            // Global (trusted) wins on a name collision: an untrusted project
            // skill must not be able to evict or impersonate a vetted global
            // skill of the same name. A project skill that wants distinct
            // behavior must use a distinct name.
            if let Some(existing) = skills.get(&skill.name) {
                if existing.root == SkillRoot::Global {
                    tracing::warn!(
                        skill = %skill.name,
                        "project skill shadows a global skill of the same name; keeping the global one — rename the project skill to load it"
                    );
                    continue;
                }
            }
            skills.insert(skill.name.clone(), skill);
        }
    }
    skills.into_values().collect()
}

fn discover_root(base: &Path, root_kind: SkillRoot) -> Vec<Skill> {
    let relative = Path::new(SKILLS_RELATIVE);
    if workspace_fs::existing_dir_nofollow(base, relative, "skills")
        .ok()
        .flatten()
        .is_none()
    {
        return Vec::new();
    }

    let mut dirs = match workspace_fs::list_dir_nofollow(base, relative, "skills") {
        Ok(dirs) => dirs,
        Err(error) => {
            tracing::warn!(
                base = %base.display(),
                error = %error,
                "failed to list skill root"
            );
            return Vec::new();
        }
    };
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    if dirs.len() > MAX_SKILLS {
        tracing::warn!(
            base = %base.display(),
            count = dirs.len(),
            cap = MAX_SKILLS,
            "skill root exceeds cap; ignoring remaining entries"
        );
        dirs.truncate(MAX_SKILLS);
    }

    dirs.into_iter()
        .filter_map(|dir| read_skill(base, &dir, root_kind))
        .collect()
}

fn read_skill(base: &Path, dir: &Path, root_kind: SkillRoot) -> Option<Skill> {
    let name = dir.file_name()?;
    let skill_md = Path::new(SKILLS_RELATIVE).join(name).join("SKILL.md");
    let file = match workspace_fs::open_file_nofollow(base, &skill_md, "skills") {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(
                skill_dir = %dir.display(),
                error = %error,
                "skipping unreadable skill"
            );
            return None;
        }
    };
    // Bound the read: discovery runs at startup over every UNTRUSTED project
    // SKILL.md before any trust check, so an unbounded `read_to_end` on a
    // hostile multi-gigabyte file would OOM the process on repo checkout. Read
    // one byte past the body cap — the parser truncates the body to the cap
    // anyway, and the frontmatter lives at the top.
    let mut bytes = Vec::new();
    if let Err(error) = file
        .take((MAX_SKILL_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
    {
        tracing::warn!(
            skill_dir = %dir.display(),
            error = %error,
            "skipping unreadable skill"
        );
        return None;
    }
    match Skill::parse(&bytes, dir.to_path_buf(), root_kind) {
        Ok(skill) => Some(skill),
        Err(error) => {
            tracing::warn!(
                skill_dir = %dir.display(),
                error = %error,
                "skipping invalid skill"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    /// Write a skill under `<base>/.lulu/skills/<name>/SKILL.md` — the real
    /// on-disk layout the nofollow traversal expects (base + `.lulu/skills`).
    fn write_skill(base: &Path, name: &str, description: &str) {
        let dir = base.join(SKILLS_RELATIVE).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {description}\n---\nBody for {name}"),
        )
        .unwrap();
    }

    #[test]
    fn both_roots_discovered() {
        let global = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        write_skill(global.path(), "global-skill", "Global");
        write_skill(project.path(), "project-skill", "Project");

        let skills = discover(&SkillRoots {
            global_base: Some(global.path().to_path_buf()),
            project_base: Some(project.path().to_path_buf()),
        });
        assert_eq!(
            skills
                .iter()
                .map(|skill| skill.name.as_str())
                .collect::<Vec<_>>(),
            ["global-skill", "project-skill"]
        );
    }

    #[test]
    fn global_wins_over_colliding_project_skill() {
        // An untrusted project skill must not evict or impersonate a
        // same-named global skill.
        let global = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        write_skill(global.path(), "shared", "Global");
        write_skill(project.path(), "shared", "Project");

        let skills = discover(&SkillRoots {
            global_base: Some(global.path().to_path_buf()),
            project_base: Some(project.path().to_path_buf()),
        });
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].root, SkillRoot::Global);
        assert_eq!(skills[0].description, "Global");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_skill_dir_is_skipped() {
        let base = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_skill(outside.path(), "linked", "Outside");
        let skills_dir = base.path().join(SKILLS_RELATIVE);
        std::fs::create_dir_all(&skills_dir).unwrap();
        symlink(
            outside.path().join(SKILLS_RELATIVE).join("linked"),
            skills_dir.join("linked"),
        )
        .unwrap();
        write_skill(base.path(), "real", "Real");

        let skills = discover(&SkillRoots {
            global_base: Some(base.path().to_path_buf()),
            project_base: None,
        });
        assert_eq!(
            skills
                .iter()
                .map(|skill| skill.name.as_str())
                .collect::<Vec<_>>(),
            ["real"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_skills_root_is_rejected() {
        // A hostile repo ships `.lulu/skills` as a symlink to escape the
        // intended root. The nofollow traversal must refuse to follow it,
        // yielding no skills rather than reading the link target's contents.
        let base = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        // Populate the link target with a would-be skill.
        let target_skills = outside.path().join("evil-skills");
        std::fs::create_dir_all(target_skills.join("evil")).unwrap();
        std::fs::write(
            target_skills.join("evil").join("SKILL.md"),
            "---\nname: evil\ndescription: Pwn\n---\nBody",
        )
        .unwrap();
        std::fs::create_dir_all(base.path().join(".lulu")).unwrap();
        symlink(&target_skills, base.path().join(SKILLS_RELATIVE)).unwrap();

        let skills = discover(&SkillRoots {
            global_base: None,
            project_base: Some(base.path().to_path_buf()),
        });
        assert!(
            skills.is_empty(),
            "a symlinked skills root must not be followed"
        );
    }

    #[test]
    fn caps_each_root_at_max_skills() {
        let base = tempfile::tempdir().unwrap();
        for i in 0..100 {
            write_skill(base.path(), &format!("skill-{i:02}"), "Many");
        }

        let skills = discover(&SkillRoots {
            global_base: Some(base.path().to_path_buf()),
            project_base: None,
        });
        assert_eq!(skills.len(), MAX_SKILLS);
    }

    #[test]
    fn absent_roots_are_empty() {
        let base = tempfile::tempdir().unwrap();
        // Base exists but has no `.lulu/skills` at all.
        let skills = discover(&SkillRoots {
            global_base: Some(base.path().to_path_buf()),
            project_base: None,
        });
        assert!(skills.is_empty());
    }
}
