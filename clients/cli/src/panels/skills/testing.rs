//! The skills and folders the skills sheet's tests build.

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
