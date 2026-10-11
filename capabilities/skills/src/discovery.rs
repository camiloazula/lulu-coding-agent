use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs;
use config::Profile;

use crate::skill::{Skill, SkillRoot, MAX_SKILL_BODY_BYTES};

pub const MAX_SKILLS: usize = 50;

/// Discover `profile`'s skills in `workspace_dirs` (and the home directory).
/// Frontends use this to list the skills of the session they show.
#[must_use]
pub fn discover_for_profile(profile: Profile, workspace_dirs: &[PathBuf]) -> Vec<Skill> {
    discover(&roots_for_profile_in(profile, workspace_dirs))
}

/// Every profile's skills, so each session can read its own profile's.
pub(crate) fn discover_every_profile(workspace_dirs: &[PathBuf]) -> HashMap<Profile, Vec<Skill>> {
    Profile::ALL
        .into_iter()
        .map(|profile| (profile, discover_for_profile(profile, workspace_dirs)))
        .collect()
}

/// Skill roots are relative paths — not pre-joined into the base — so the
/// nofollow helpers symlink-check every component at every level. Passing the
/// already-joined directory as the base would let `canonicalize` silently
/// resolve a hostile skill-root symlink and escape the intended root.
#[cfg(test)]
const DEFAULT_TEST_SKILLS_RELATIVE: &str = ".agents/skills";

#[derive(Debug, Clone)]
pub(crate) struct SkillRoots {
    pub roots: Vec<SkillRootSpec>,
}

#[derive(Debug, Clone)]
pub(crate) struct SkillRootSpec {
    /// Base for global skills is the user's home dir (trusted root); base for
    /// project skills is the first workspace root (untrusted content).
    pub base: PathBuf,
    pub relative: &'static str,
    pub kind: SkillRoot,
}

pub(crate) fn roots_for_profile_in(profile: Profile, workspace_dirs: &[PathBuf]) -> SkillRoots {
    let mut roots = Vec::new();
    let relatives = profile.skill_roots();
    if let Some(home) = std::env::home_dir() {
        for relative in relatives {
            roots.push(SkillRootSpec {
                base: home.clone(),
                relative,
                kind: SkillRoot::Global,
            });
        }
    }
    if let Some(project) = workspace_dirs.first().cloned() {
        for relative in relatives {
            roots.push(SkillRootSpec {
                base: project.clone(),
                relative,
                kind: SkillRoot::Project,
            });
        }
    }
    SkillRoots { roots }
}

pub(crate) fn discover(roots: &SkillRoots) -> Vec<Skill> {
    let mut skills: BTreeMap<String, Skill> = BTreeMap::new();
    for root in &roots.roots {
        for skill in discover_root(&root.base, root.relative, root.kind) {
            insert_skill(&mut skills, skill);
        }
    }
    skills.into_values().collect()
}

fn insert_skill(skills: &mut BTreeMap<String, Skill>, skill: Skill) {
    if let Some(existing) = skills.get(&skill.name) {
        if existing.root == SkillRoot::Global {
            tracing::warn!(
                skill = %skill.name,
                "skill shadows a global skill of the same name; keeping the global one"
            );
            return;
        }
        if skill.root == SkillRoot::Project {
            tracing::warn!(
                skill = %skill.name,
                "project skill shadows another project skill of the same name; keeping the first profile root"
            );
            return;
        }
        if skill.root == SkillRoot::Global {
            skills.insert(skill.name.clone(), skill);
            return;
        }
    }
    skills.insert(skill.name.clone(), skill);
}

fn discover_root(base: &Path, relative: &'static str, root_kind: SkillRoot) -> Vec<Skill> {
    let relative_path = Path::new(relative);
    if workspace_fs::existing_dir_nofollow(base, relative_path, "skills")
        .ok()
        .flatten()
        .is_none()
    {
        return Vec::new();
    }

    let mut dirs = match workspace_fs::list_dir_nofollow(base, relative_path, "skills") {
        Ok(dirs) => dirs,
        Err(error) => {
            tracing::warn!(
                base = %base.display(),
                relative = relative,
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
        .filter_map(|dir| read_skill(base, relative, &dir, root_kind))
        .collect()
}

fn read_skill(
    base: &Path,
    relative: &'static str,
    dir: &Path,
    root_kind: SkillRoot,
) -> Option<Skill> {
    let name = dir.file_name()?;
    let skill_md = Path::new(relative).join(name).join("SKILL.md");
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

    #[test]
    fn off_has_no_skill_roots_so_it_finds_no_skills() {
        let workspace = tempfile::TempDir::new().unwrap();
        let skills = workspace.path().join(".claude/skills/a");
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(
            skills.join("SKILL.md"),
            "---\nname: a\ndescription: a\n---\nbody\n",
        )
        .unwrap();
        assert!(
            roots_for_profile_in(Profile::Off, &[workspace.path().to_path_buf()])
                .roots
                .is_empty()
        );
        assert!(discover_for_profile(Profile::Off, &[workspace.path().to_path_buf()]).is_empty());
    }

    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    fn roots(global: Option<&Path>, project: Option<&Path>) -> SkillRoots {
        let mut specs = Vec::new();
        if let Some(base) = global {
            specs.push(SkillRootSpec {
                base: base.to_path_buf(),
                relative: DEFAULT_TEST_SKILLS_RELATIVE,
                kind: SkillRoot::Global,
            });
        }
        if let Some(base) = project {
            specs.push(SkillRootSpec {
                base: base.to_path_buf(),
                relative: DEFAULT_TEST_SKILLS_RELATIVE,
                kind: SkillRoot::Project,
            });
        }
        SkillRoots { roots: specs }
    }

    /// Write a skill under `<base>/.agents/skills/<name>/SKILL.md` — the real
    /// on-disk layout the nofollow traversal expects (base + relative root).
    fn write_skill(base: &Path, name: &str, description: &str) {
        let dir = base.join(DEFAULT_TEST_SKILLS_RELATIVE).join(name);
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

        let skills = discover(&roots(Some(global.path()), Some(project.path())));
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

        let skills = discover(&roots(Some(global.path()), Some(project.path())));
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
        let skills_dir = base.path().join(DEFAULT_TEST_SKILLS_RELATIVE);
        std::fs::create_dir_all(&skills_dir).unwrap();
        symlink(
            outside
                .path()
                .join(DEFAULT_TEST_SKILLS_RELATIVE)
                .join("linked"),
            skills_dir.join("linked"),
        )
        .unwrap();
        write_skill(base.path(), "real", "Real");

        let skills = discover(&roots(Some(base.path()), None));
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
        // A hostile repo ships a skill root as a symlink to escape the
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
        std::fs::create_dir_all(base.path().join(".agents")).unwrap();
        symlink(
            &target_skills,
            base.path().join(DEFAULT_TEST_SKILLS_RELATIVE),
        )
        .unwrap();

        let skills = discover(&roots(None, Some(base.path())));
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

        let skills = discover(&roots(Some(base.path()), None));
        assert_eq!(skills.len(), MAX_SKILLS);
    }

    #[test]
    fn absent_roots_are_empty() {
        let base = tempfile::tempdir().unwrap();
        // Base exists but has no profile skill root at all.
        let skills = discover(&roots(Some(base.path()), None));
        assert!(skills.is_empty());
    }
}
