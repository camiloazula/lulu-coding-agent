//! The `describe_image` tool: its argument and result types, and what a call does.

use std::path::PathBuf;

use capabilities_core::attach::{resolve_image_path, try_load_image_part, LoadedImage};
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::{workspace_fs, CapabilityContext, ToolResponse};
use serde::{Deserialize, Serialize};
use tool_macro::{ToolArgs, ToolResult};

use crate::analyze;

/// Typed payload for the `describe_image` tool. `description` is the inherent
/// text payload — the vision model's answer. `path` is the file that was
/// actually read (resolved, not the raw argument) and `media_type` what it was
/// sent as, so a wrong-file or wrong-format answer is diagnosable from the
/// result alone.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `describe_image` tool. `description` is the inherent\n\
                   text payload — the vision model's answer. `path` is the file that was\n\
                   actually read (resolved, not the raw argument) and `media_type` what it was\n\
                   sent as, so a wrong-file or wrong-format answer is diagnosable from the\n\
                   result alone."
)]
pub struct VisionData {
    #[field(description = "The image file that was read, after path resolution.")]
    pub path: String,
    #[field(description = "The media type the image was sent as.")]
    pub media_type: String,
    #[field(
        description = "The vision model's answer about the image. When `code` is `truncated` it stopped at the reply's token limit: ask a narrower `prompt` for the rest."
    )]
    pub description: String,
}

/// Arguments for the `describe_image` tool.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub struct DescribeImageArgs {
    #[field(description = "Path to the image file. Absolute, or relative to the workspace root.")]
    pub path: String,
    #[field(
        description = "What to look for, such as \"what error is shown?\". Omit for a general description."
    )]
    #[serde(default)]
    pub prompt: Option<String>,
}

/// Core `describe_image` logic, factored out of the tool method so it is
/// testable against a scripted model without building a `Tool`. Returns the
/// shared typed envelope directly (the framework serializes it).
pub(crate) async fn run_describe_image(
    ctx: &CapabilityContext,
    args: &DescribeImageArgs,
) -> ToolResponse<VisionData> {
    // Checked first because it is the tool's precondition and costs nothing:
    // with no live client there is no one to ask, and reading megabytes off
    // disk to then discard them helps nobody. `None` here means a detached or
    // dry-run context, not a misconfigured model.
    let Some(model) = ctx.model.handle.as_ref() else {
        return ToolResponse::error(
            "no model available",
            "no live model on this context, so the image cannot be analyzed",
        );
    };

    // Relative paths resolve against the workspace root, matching every other
    // path-taking tool. Absolute paths are still accepted — the approval gate,
    // not this resolution, is what confines the tool.
    let cwd: PathBuf = ctx
        .session
        .workspace_dirs
        .first()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("."));
    let Some(path) = resolve_image_path(&args.path, &cwd) else {
        return ToolResponse::error("file not found", format!("File not found: {}", args.path));
    };
    // The approval prompt showed the user `args.path`. A symlink there would
    // upload some OTHER file under that name — the content check below stops
    // a non-image, but a real image elsewhere on disk would still go out as
    // "shot.png". Refuse the indirection rather than resolve it.
    if let Err(error) = workspace_fs::reject_symlink(&path, "describe_image") {
        return ToolResponse::error("refused: symlink", error.to_string());
    }

    let LoadedImage {
        part: image,
        media_type,
    } = match try_load_image_part(&path) {
        Ok(loaded) => loaded,
        // The load failures read very differently to the agent — a `.svg` it
        // should convert, a screenshot it should crop, a file it cannot read,
        // a file that is not an image at all — so each is reported as itself.
        Err(error) => return ToolResponse::error("cannot load image", error.to_string()),
    };

    let question = args
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|question| !question.is_empty())
        .unwrap_or(analyze::DEFAULT_QUESTION);

    let path_display = slash_spelled(&path);
    match analyze::describe(model, image, question).await {
        Ok(description) => {
            let data = VisionData {
                path: path_display,
                media_type: media_type.to_string(),
                description: description.text,
            };
            let summary = format!("described {}", short_name(&path));
            if description.truncated {
                ToolResponse::truncated(
                    format!("{summary} (cut off at the token limit)"),
                    data,
                    "The description stopped at the reply's length limit. Call `describe_image` \
                     again with a `prompt` that asks for one thing, such as one region of the \
                     image or one question about it.",
                )
            } else {
                ToolResponse::ok(summary, data)
            }
        }
        Err(error) => ToolResponse::error("image analysis failed", error.to_string()),
    }
}

/// The file's own name for the one-line summary — a full path buries it.
fn short_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}
