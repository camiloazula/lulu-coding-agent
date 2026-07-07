use std::io::Read as _;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::MAX_SKILL_BODY_BYTES;

const FILE_TRUNCATED_MARKER: &str = "\n[truncated: skill file exceeds 64KiB]";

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
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct UseSkillArgs {
    /// Skill name to load, exactly as shown in the Skills list.
    pub(super) name: String,
    /// Optional workspace-relative support file path inside the skill directory.
    #[serde(default)]
    pub(super) file: Option<String>,
}

/// Loaded skill content.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct UseSkillData {
    /// Skill name.
    pub(super) name: String,
    /// Skill root kind: global or project.
    pub(super) root: String,
    /// Directory or file path that was loaded.
    pub(super) path: String,
    /// The SKILL.md body or support file contents.
    pub(super) content: String,
}
