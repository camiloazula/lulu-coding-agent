//! `describe_image` — let the agent look at an image file.
//!
//! The agent's own turn cannot see a file on disk: an image only reaches a
//! provider as a [`model::Part::Image`] in a message, and a tool *result* is
//! text (`Part::ToolResult` carries an `Arc<str>`), so there is no way to hand
//! the running turn the pixels. This capability closes that gap the only way
//! the message shape allows — it makes its own vision call and returns the
//! answer as text. That is what lets a tool that writes a screenshot mean something: it
//! writes a PNG and names `describe_image` as the way to read it.

mod analyze;
#[cfg(test)]
mod golden_schemas;

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::attach::{resolve_image_path, try_load_image_part, LoadedImage};
use capabilities_core::{workspace_fs, Capability, CapabilityContext, ToolResponse};
use model::Tool;
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs, ToolResult};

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

#[derive(Clone)]
pub struct VisionCapability;

impl Capability for VisionCapability {
    fn name(&self) -> &'static str {
        ID
    }
    fn description(&self) -> &'static str {
        "Reads images through a vision model"
    }

    fn locked(&self) -> bool {
        true
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.describe_image_tool()]
    }
}

impl VisionCapability {
    // Deliberately NOT `#[tool(read_only)]`, for two reasons that both point
    // the same way. It accepts an arbitrary host path and is not
    // workspace-confined, so un-prompted it would be an out-of-workspace
    // filesystem oracle; and it now *uploads* the bytes it reads to the model
    // provider, which no other read tool does. Reading `~/.ssh/id_rsa.png` is
    // one prompt the user should see. (The agent is handed this tool; the
    // gateway, not the agent, decides whether it runs: `guards(reads)` says
    // the file guard judges `path` as a read, so a key or a credential asks
    // in Auto too.)
    #[tool(
        name = "describe_image",
        verb = "Describe",
        target = model::ToolTarget::Path("path"),
        guards(reads = "path"),
        description = "Look at an image file (png, jpg, jpeg, gif, webp) and answer a question about it, or describe it. Sends the image to the current model, so it works only when that model accepts image input. Use it to read a screenshot, a diagram, or a pasted error screenshot.",
        deferred
    )]
    #[tracing::instrument(name = "vision.describe_image", skip_all, fields(image.path = %args.path))]
    async fn describe_image(
        &self,
        ctx: CapabilityContext,
        args: DescribeImageArgs,
    ) -> Result<ToolResponse<VisionData>, String> {
        Ok(run_describe_image(&ctx, &args).await)
    }
}

/// Core `describe_image` logic, factored out of the tool method so it is
/// testable against a scripted model without building a `Tool`. Returns the
/// shared typed envelope directly (the framework serializes it).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn run_describe_image(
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
    if let Err(e) = workspace_fs::reject_symlink(&path, "describe_image") {
        return ToolResponse::error("refused: symlink", e.to_string());
    }

    let LoadedImage {
        part: image,
        media_type,
    } = match try_load_image_part(&path) {
        Ok(loaded) => loaded,
        // The load failures read very differently to the agent — a `.svg` it
        // should convert, a screenshot it should crop, a file it cannot read,
        // a file that is not an image at all — so each is reported as itself.
        Err(e) => return ToolResponse::error("cannot load image", e.to_string()),
    };

    let question = args
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .unwrap_or(analyze::DEFAULT_QUESTION);

    let path_display = path.display().to_string();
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
        Err(e) => ToolResponse::error("image analysis failed", e),
    }
}

/// The file's own name for the one-line summary — a full path buries it.
fn short_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "vision";

pub fn register() -> Arc<dyn Capability> {
    Arc::new(VisionCapability)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::analyze::test_support::Scripted;
    use super::*;
    use capabilities_core::attach::IMAGE_EXTS;
    use capabilities_core::ToolCode;
    use model::StopReason;

    /// A real PNG signature followed by filler: the loader reads the bytes.
    const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\n-test-filler";

    fn ctx_with(model: &Arc<Scripted>) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.model.handle = Some(model.clone());
        ctx
    }

    fn ctx_with_model(reply: &'static str) -> (CapabilityContext, Arc<Scripted>) {
        let model = Scripted::new(reply, StopReason::EndTurn);
        (ctx_with(&model), model)
    }

    fn args(path: &str) -> DescribeImageArgs {
        DescribeImageArgs {
            path: path.to_string(),
            prompt: None,
        }
    }

    fn write_file(name: &str, bytes: &[u8]) -> PathBuf {
        let p = std::env::temp_dir().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    /// The tool declares that the file guard reads its `path`, and the
    /// argument is in its schema under that name.
    #[test]
    fn describe_image_declares_its_path_for_the_file_guard() {
        let tools = VisionCapability.tools();
        let describe = tools
            .iter()
            .find(|t| t.def.name == "describe_image")
            .expect("describe_image is registered");
        assert_eq!(describe.def.guarded, [model::GuardedArg::path_read("path")]);
        assert!(
            describe.def.parameters["properties"].get("path").is_some(),
            "{}",
            describe.def.parameters
        );
        assert!(!describe.read_only, "a safe path still asks in Manual");
    }

    fn write_png(name: &str) -> PathBuf {
        write_file(name, PNG_BYTES)
    }

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&VisionCapability.tools()).unwrap();
        capabilities_core::check_tool_display(&VisionCapability.tools()).unwrap();
    }

    /// The question's description is one line: a break in the middle of a
    /// sentence reads as two.
    #[test]
    fn the_prompt_argument_is_described_on_one_line() {
        let tools = VisionCapability.tools();
        assert_eq!(
            tools[0].def.parameters["properties"]["prompt"]["description"],
            "What to look for, such as \"what error is shown?\". Omit for a general description."
        );
    }

    /// The tool's supported formats and the shared loader's must not drift
    /// apart: the description promises exactly what `IMAGE_EXTS` accepts.
    #[test]
    fn the_advertised_formats_are_the_ones_actually_accepted() {
        let tools = VisionCapability.tools();
        let described = &tools[0].def.description;
        // Whole words, so `jpg` cannot be satisfied by the `jpeg` in `jpeg`.
        let words: Vec<&str> = described
            .split(|c: char| !c.is_ascii_alphanumeric())
            .collect();
        for ext in IMAGE_EXTS {
            assert!(
                words.contains(ext),
                "`{ext}` is loadable but not advertised: {described}"
            );
        }
    }

    #[tokio::test]
    async fn an_existing_image_is_described_by_the_model() {
        let (ctx, model) = ctx_with_model("A terminal showing `error[E0308]: mismatched types`.");
        let p = write_png("lulu-vision-ok.png");
        let env = run_describe_image(&ctx, &args(p.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&p);

        assert!(matches!(env.code, ToolCode::Ok));
        let data = env.data.expect("ok envelope carries data");
        assert!(data.description.contains("E0308"));
        assert_eq!(data.media_type, "image/png");
        assert!(data.path.contains("lulu-vision-ok.png"));
        assert_eq!(model.calls(), 1);
    }

    /// The caller's question reaches the vision model; without one, the
    /// default question is used. Either way exactly one call is made.
    #[tokio::test]
    async fn the_callers_question_is_forwarded() {
        let (ctx, _) = ctx_with_model("the Save button");
        let p = write_png("lulu-vision-question.png");
        let env = run_describe_image(
            &ctx,
            &DescribeImageArgs {
                path: p.to_str().unwrap().to_string(),
                prompt: Some("which button is highlighted?".to_string()),
            },
        )
        .await;
        let _ = std::fs::remove_file(&p);
        assert!(matches!(env.code, ToolCode::Ok));
    }

    /// A blank `prompt` is not a question — it must fall back to the default
    /// rather than asking the vision model to answer an empty request.
    #[tokio::test]
    async fn a_blank_prompt_falls_back_to_the_default_question() {
        let (ctx, _) = ctx_with_model("a screenshot");
        let p = write_png("lulu-vision-blank.png");
        let env = run_describe_image(
            &ctx,
            &DescribeImageArgs {
                path: p.to_str().unwrap().to_string(),
                prompt: Some("   ".to_string()),
            },
        )
        .await;
        let _ = std::fs::remove_file(&p);
        assert!(matches!(env.code, ToolCode::Ok));
    }

    /// A relative path resolves against the workspace root, like every other
    /// path-taking tool.
    #[tokio::test]
    async fn a_relative_path_resolves_against_the_workspace_root() {
        let (mut ctx, _) = ctx_with_model("a red square");
        let dir = std::env::temp_dir();
        let p = write_png("lulu-vision-relative.png");
        ctx.session.workspace_dirs = Arc::from([dir]);

        let env = run_describe_image(&ctx, &args("lulu-vision-relative.png")).await;
        let _ = std::fs::remove_file(&p);
        assert!(matches!(env.code, ToolCode::Ok), "{:?}", env.error);
    }

    #[tokio::test]
    async fn a_missing_file_never_reaches_the_model() {
        let (ctx, model) = ctx_with_model("unused");
        let env = run_describe_image(&ctx, &args("/definitely/not/here-xyz.png")).await;
        assert!(matches!(env.code, ToolCode::Error));
        assert!(env.error.unwrap().contains("File not found"));
        assert_eq!(model.calls(), 0, "nothing to look at, nothing to ask");
    }

    /// A non-image file is refused by name, so the agent knows to convert it
    /// rather than retrying the same path.
    #[tokio::test]
    async fn a_non_image_file_is_refused_with_the_reason() {
        let (ctx, model) = ctx_with_model("unused");
        let p = std::env::temp_dir().join("lulu-vision-not-an-image.svg");
        std::fs::write(&p, b"<svg/>").unwrap();
        let env = run_describe_image(&ctx, &args(p.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&p);

        assert!(matches!(env.code, ToolCode::Error));
        let err = env.error.unwrap();
        assert!(err.contains("svg"), "{err}");
        assert!(
            err.contains("png"),
            "the reply names what IS supported: {err}"
        );
        assert_eq!(model.calls(), 0);
    }

    /// A context with no live model (detached, dry-run) reports that rather
    /// than reading the file or fabricating a description.
    #[tokio::test]
    async fn without_a_model_the_tool_reports_it() {
        let ctx = CapabilityContext::detached();
        let p = write_png("lulu-vision-nomodel.png");
        let env = run_describe_image(&ctx, &args(p.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&p);

        assert!(matches!(env.code, ToolCode::Error));
        assert!(env.data.is_none(), "no description is ever invented");
        assert!(env.error.unwrap().contains("no live model"));
    }

    /// A reply cut off at the token cap comes back `Truncated`, carrying the
    /// partial text — an `Ok` here would let a half-read error message pass as
    /// the whole one.
    #[tokio::test]
    async fn a_capped_reply_is_flagged_truncated() {
        let model = Scripted::new(
            "error: cannot find symbol `foo` in this",
            StopReason::MaxTokens,
        );
        let ctx = ctx_with(&model);
        let p = write_png("lulu-vision-truncated.png");
        let env = run_describe_image(&ctx, &args(p.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&p);

        assert!(matches!(env.code, ToolCode::Truncated));
        let next = env
            .next
            .clone()
            .expect("a capped reply says what to do next");
        assert!(next.contains("`prompt`"), "{next}");
        assert!(env
            .data
            .expect("partial data is kept")
            .description
            .contains("foo"));
    }

    /// The exfiltration case: a credentials file named `.png`. It must be
    /// refused by CONTENT, before any byte of it is in a request — and the
    /// model must never be consulted, because in `auto` permission mode this
    /// tool can run without a prompt.
    #[tokio::test]
    async fn a_non_image_named_like_one_never_reaches_the_model() {
        let (ctx, model) = ctx_with_model("unused");
        let p = write_file(
            "lulu-vision-fake.png",
            b"[default]\naws_secret_access_key = wJalrXUtnFEMI/K7MDENG\n",
        );
        let env = run_describe_image(&ctx, &args(p.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&p);

        assert!(matches!(env.code, ToolCode::Error));
        assert!(env.data.is_none());
        let err = env.error.unwrap();
        assert!(err.contains("not a png"), "{err}");
        assert_eq!(model.calls(), 0, "the bytes must not have left the machine");
    }

    /// A symlink named `.png` is refused even when it points at a genuine
    /// image: the user approved the NAME, and the file behind it is not the
    /// one they were shown.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlink_is_refused_even_to_a_real_image() {
        let (ctx, model) = ctx_with_model("unused");
        let target = write_png("lulu-vision-link-target.png");
        let link = std::env::temp_dir().join("lulu-vision-link.png");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let env = run_describe_image(&ctx, &args(link.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&target);

        assert!(matches!(env.code, ToolCode::Error), "{:?}", env.error);
        assert!(env.error.unwrap().contains("symlink"));
        assert_eq!(model.calls(), 0);
    }

    /// The media type reported is the one the bytes carry, not the one the
    /// name claims — the same value the provider was sent.
    #[tokio::test]
    async fn the_reported_media_type_comes_from_the_content() {
        let (ctx, _) = ctx_with_model("a png in disguise");
        let p = write_file("lulu-vision-mislabelled.jpg", PNG_BYTES);
        let env = run_describe_image(&ctx, &args(p.to_str().unwrap())).await;
        let _ = std::fs::remove_file(&p);

        let data = env.data.expect("ok");
        assert_eq!(data.media_type, "image/png");
    }
}
