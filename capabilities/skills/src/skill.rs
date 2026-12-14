use std::fmt::Write as _;
use std::path::PathBuf;

use capabilities_core::skill_md;
use sha2::{Digest as _, Sha256};

pub const MAX_SKILL_BODY_BYTES: usize = skill_md::MAX_SKILL_BODY_BYTES;
const TRUNCATED_BODY_MARKER: &str = "\n[truncated: skill body exceeds 64KiB]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkillRoot {
    Global,
    Project,
}

impl SkillRoot {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

/// Whose folder a skill was found in: lulu's own (`<lulu home>/skills`, a
/// workspace's `.lulu/skills`), which lulu reads under every profile and is the
/// one lulu writes, or a convention's (`.claude/skills`, `.agents/skills`,
/// `.codex/skills`), another agent's folder lulu only reads, a folder the user
/// added, or a plugin's.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Folder {
    Lulu,
    Convention,
    /// A folder the user added in the Skills sheet: lulu reads it and never
    /// writes it, nor removes a skill in it.
    Added,
    /// A plugin's `skills/` folder: the plugin's name. Its skills are as
    /// trusted as the plugin, and lulu never writes the folder.
    Plugin(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// Whether `body` was cut at the load-time size cap (the cut is marked in it).
    pub body_truncated: bool,
    pub dir: PathBuf,
    pub root: SkillRoot,
    /// Whose folder it was found in; discovery sets it, a parse alone says
    /// [`Folder::Convention`].
    pub folder: Folder,
    /// The workspace a project skill was found in, which keys its trust pin;
    /// discovery sets it, and a global skill has none.
    pub workspace: Option<PathBuf>,
    pub content_hash: String,
}

pub(crate) use capabilities_core::skill_md::SkillMdError as SkillParseError;

impl Skill {
    pub fn parse(
        bytes: &[u8],
        dir: impl Into<PathBuf>,
        root: SkillRoot,
    ) -> Result<Self, SkillParseError> {
        let dir = dir.into();
        let parsed = skill_md::parse(bytes, dir.file_name().and_then(|name| name.to_str()))?;
        let skill_md::SkillMd {
            name,
            description,
            body,
        } = parsed;
        let body = body.as_str();

        let body_truncated = body.len() > MAX_SKILL_BODY_BYTES;
        let body = truncate_body(body);
        let content_hash = sha256_hex(bytes);
        Ok(Self {
            name,
            description,
            body,
            body_truncated,
            dir,
            root,
            folder: Folder::Convention,
            workspace: None,
            content_hash,
        })
    }
}

fn truncate_body(body: &str) -> String {
    if body.len() <= MAX_SKILL_BODY_BYTES {
        return body.to_string();
    }
    let mut cut = MAX_SKILL_BODY_BYTES.saturating_sub(TRUNCATED_BODY_MARKER.len());
    while cut > 0 && !body.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{}", &body[..cut], TRUNCATED_BODY_MARKER)
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[cfg(test)]
mod tests;
