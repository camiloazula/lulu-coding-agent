use std::io::Read as _;

use serde::{Deserialize, Serialize};
use tool_macro::{ToolArgs, ToolResult};

use crate::skill::MAX_SKILL_BODY_BYTES;

const FILE_TRUNCATED_MARKER: &str = "\n[truncated: skill file exceeds 64KiB]";

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn first_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}...", s.chars().take(max).collect::<String>().trim_end())
}

pub(super) fn read_utf8_capped(mut file: std::fs::File) -> Result<(String, bool), String> {
    let mut bytes = Vec::new();
    file.by_ref()
        .take((MAX_SKILL_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read skill file: {error}"))?;
    let truncated = bytes.len() > MAX_SKILL_BODY_BYTES;
    if truncated {
        bytes.truncate(MAX_SKILL_BODY_BYTES.saturating_sub(FILE_TRUNCATED_MARKER.len()));
        // Trim back ONLY a multi-byte code point the hard byte-cut split — at
        // most 3 trailing continuation bytes. A file that is non-UTF-8 for any
        // other reason falls through to the rejection below, exactly like the
        // under-cap path; we never silently reduce a binary to a valid prefix.
        for _ in 0..3 {
            if std::str::from_utf8(&bytes).is_ok() {
                break;
            }
            bytes.pop();
        }
    }
    let mut content = String::from_utf8(bytes).map_err(|_| {
        "Skill support file is not valid UTF-8; use workspace tools for binary files inside the workspace.".to_string()
    })?;
    if truncated {
        content.push_str(FILE_TRUNCATED_MARKER);
    }
    Ok((content, truncated))
}

/// Arguments for `use_skill`.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(crate) struct UseSkillArgs {
    #[field(description = "Skill name to load, exactly as shown in the Skills list.")]
    pub(crate) name: String,
    #[field(
        description = "Optional support file inside the skill's directory, as a path relative to that directory."
    )]
    #[serde(default)]
    pub(crate) file: Option<String>,
}

/// Loaded skill content.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "Loaded skill content.")]
pub(crate) struct UseSkillData {
    #[field(description = "Skill name.")]
    pub(crate) name: String,
    #[field(description = "Skill root kind: global or project.")]
    pub(crate) root: String,
    #[field(description = "Directory or file path that was loaded.")]
    pub(crate) path: String,
    #[field(
        description = "The SKILL.md body or support file contents. When `code` is `truncated` it was cut at 64 KiB."
    )]
    pub(crate) content: String,
}
