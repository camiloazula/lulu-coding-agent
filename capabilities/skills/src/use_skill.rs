use std::io::Read as _;
use std::path::Path;

use capabilities_core::{workspace_fs, CapabilityContext, ToolResponse};
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs, ToolResult};

use crate::capability::SkillsCapability;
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

impl SkillsCapability {
    #[tool(
        name = "use_skill",
        canonical,
        description = "Load a skill — a reusable procedural guide. Pass the skill name from the Skills list; optionally pass `file` to fetch a support file the skill references.",
        read_only,
        // Deferred: the skills index in the prompt already lists every name
        // this tool takes, so a call by name needs no schema; the tool-search
        // note still names the tool every request.
        deferred
    )]
    #[tracing::instrument(
        name = "tool.use_skill",
        skip_all,
        fields(skill.name = %args.name, skill.file = ?args.file)
    )]
    pub(crate) async fn use_skill(
        &self,
        ctx: CapabilityContext,
        args: UseSkillArgs,
    ) -> Result<ToolResponse<UseSkillData>, String> {
        let skill = self.lookup_skill(&ctx, &args.name).ok_or_else(|| {
            let names = self
                .skills(&ctx)
                .into_iter()
                .filter(|skill| self.is_on(skill))
                .map(|skill| skill.name)
                .collect::<Vec<_>>()
                .join(", ");
            if names.is_empty() {
                format!(
                    "There is no skill named `{}`, and no other skill either. Do the task without one.",
                    args.name
                )
            } else {
                format!(
                    "There is no skill named `{}`. The skills are: {names}.",
                    args.name
                )
            }
        })?;
        // `off_words` is for the person who typed `/name`; the model cannot
        // open `/skills`, so it is told what to do instead.
        if !self.is_on(&skill) {
            return Err(format!(
                "The `{}` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off.",
                skill.name
            ));
        }
        self.ensure_skill_trusted(&ctx, &skill).await?;

        match args.file {
            None => {
                let content = format!(
                    "Skill: {}\nDirectory: {}\n\n{}",
                    skill.name,
                    skill.dir.display(),
                    skill.body
                );
                let truncated = skill.body_truncated;
                let skill_md = skill.dir.join("SKILL.md");
                let summary = if truncated {
                    format!(
                        "Loaded skill '{}' (body cut at the size limit; read the rest in line ranges from {})",
                        skill.name,
                        skill_md.display()
                    )
                } else {
                    format!("Loaded skill '{}'.", skill.name)
                };
                let data = UseSkillData {
                    name: skill.name,
                    root: skill.root.as_str().to_string(),
                    path: skill.dir.display().to_string(),
                    content,
                };
                Ok(if truncated {
                    ToolResponse::truncated(
                        summary,
                        data,
                        format!(
                            "Only the first part of the skill was loaded. For the rest, call \
                             `read` with `path` {} and a `start_line` and `end_line`.",
                            skill_md.display()
                        ),
                    )
                } else {
                    ToolResponse::ok(summary, data)
                })
            }
            Some(file) => {
                let rel = Path::new(&file);
                let opened = workspace_fs::open_file_nofollow(&skill.dir, rel, "skills")
                    .map_err(|error| format!("Could not read skill file '{file}': {error}"))?;
                let (content, truncated) = read_utf8_capped(opened)?;
                let data = UseSkillData {
                    name: skill.name.clone(),
                    root: skill.root.as_str().to_string(),
                    path: skill.dir.join(&file).display().to_string(),
                    content,
                };
                if truncated {
                    let next = format!(
                        "Only the first part of the file was loaded. For the rest, call `read` \
                         with `path` {} and a `start_line` and `end_line`.",
                        data.path
                    );
                    Ok(ToolResponse::truncated(
                        format!("Loaded truncated skill support file '{file}'."),
                        data,
                        next,
                    ))
                } else {
                    Ok(ToolResponse::ok(
                        format!("Loaded skill support file '{file}'."),
                        data,
                    ))
                }
            }
        }
    }
}
