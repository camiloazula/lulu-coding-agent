//! The rules of a `SKILL.md`, in one place.
//!
//! `capability-skills` reads skills and `capability-plugins` checks a plugin's
//! skills before it hands the folder over. Neither depends on the other, so the
//! file's rules (the frontmatter fence, the name, the description) live here
//! and both call them. A rule is changed once.

use std::collections::BTreeMap;

use serde::Deserialize;
use thiserror::Error;

/// The most a root reads: its first skills by name, the rest are ignored.
pub const MAX_SKILLS_PER_ROOT: usize = 50;
/// The most of a skill body kept; the rest is cut when a skill is loaded.
pub const MAX_SKILL_BODY_BYTES: usize = 64 * 1024;
/// The longest a skill's description may be; a longer one is cut.
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_NAME_CHARS: usize = 64;

/// Why a `SKILL.md` is not a skill.
#[derive(Debug, Error)]
pub enum SkillMdError {
    #[error("SKILL.md must start with YAML frontmatter fence")]
    MissingFrontmatter,
    #[error("SKILL.md frontmatter is missing closing fence")]
    MissingClosingFence,
    #[error("invalid YAML frontmatter: {0}")]
    InvalidYaml(#[from] serde_yaml::Error),
    #[error("skill name is required")]
    MissingName,
    #[error("skill description is required")]
    MissingDescription,
    #[error("skill name must be 1-64 chars of [a-z0-9-]")]
    InvalidName,
    #[error("skill name '{name}' must match directory name '{dir}'")]
    NameMismatch { name: String, dir: String },
    #[error("skill directory must have a UTF-8 final component")]
    MissingDirName,
}

/// What a valid `SKILL.md` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillMd {
    pub name: String,
    /// One line, cut at [`MAX_DESCRIPTION_CHARS`].
    pub description: String,
    /// The text after the frontmatter, whole.
    pub body: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Frontmatter {
    name: Option<String>,
    description: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_yaml::Value>,
}

/// Read a `SKILL.md` that sits in a folder named `dir_name`.
///
/// # Errors
///
/// The file has no frontmatter, its YAML is invalid, the name or the
/// description is missing, the name is not a valid one or is not the folder's.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn parse(bytes: &[u8], dir_name: Option<&str>) -> Result<SkillMd, SkillMdError> {
    // Normalize CRLF before fence detection so a skill authored on Windows
    // (or checked out with `core.autocrlf`) still parses; the fence match is
    // exact. A content hash is taken over the raw bytes, never these.
    let raw = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let Some(rest) = raw.strip_prefix("---\n") else {
        return Err(SkillMdError::MissingFrontmatter);
    };
    let Some((yaml, body)) = rest.split_once("\n---\n") else {
        return Err(SkillMdError::MissingClosingFence);
    };

    let frontmatter: Frontmatter = serde_yaml::from_str(yaml)?;
    if !frontmatter.extra.is_empty() {
        tracing::debug!(
            keys = ?frontmatter.extra.keys().collect::<Vec<_>>(),
            "ignoring unknown skill frontmatter keys"
        );
    }

    let name = frontmatter
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(SkillMdError::MissingName)?;
    validate_name(&name)?;

    let dir_name = dir_name.ok_or(SkillMdError::MissingDirName)?;
    if name != dir_name {
        return Err(SkillMdError::NameMismatch {
            name,
            dir: dir_name.to_string(),
        });
    }

    let mut description = frontmatter
        .description
        .map(|s| sanitize_description(&s))
        .filter(|s| !s.is_empty())
        .ok_or(SkillMdError::MissingDescription)?;
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        tracing::warn!(
            skill = %name,
            "skill description exceeds {MAX_DESCRIPTION_CHARS} chars; truncating"
        );
        description = description.chars().take(MAX_DESCRIPTION_CHARS).collect();
    }
    Ok(SkillMd {
        name,
        description,
        body: body.to_string(),
    })
}

/// Flatten a description to a single trimmed line. The description is rendered
/// verbatim into a markdown list item in the system-prompt Skills index, so any
/// control character (newline, carriage return, tab) is replaced with a space:
/// otherwise a crafted multi-line description could break out of its list item
/// and inject headings or instructions into the prompt. Interior whitespace
/// runs are collapsed so the flattening leaves no ragged gaps.
fn sanitize_description(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if ch == ' ' {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

/// A skill's name: 1-64 chars of `a-z 0-9 -`.
///
/// # Errors
///
/// The name is not one a skill may have.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn validate_name(name: &str) -> Result<(), SkillMdError> {
    let char_count = name.chars().count();
    if char_count == 0
        || char_count > MAX_NAME_CHARS
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(SkillMdError::InvalidName);
    }
    Ok(())
}
