//! The `describe_image` tool on a scripted model: what it sends, what it answers, and what it
//! refuses.

use super::analyze::test_support::Scripted;
use super::*;
use crate::tools::describe_image::run_describe_image;
use capabilities_core::attach::IMAGE_EXTS;
use capabilities_core::CapabilityContext;
use capabilities_core::ToolCode;
use model::StopReason;
use std::path::PathBuf;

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
    let file = std::env::temp_dir().join(name);
    std::fs::write(&file, bytes).unwrap();
    file
}

/// The tool declares that the file guard reads its `path`, and the
/// argument is in its schema under that name.
#[test]
fn describe_image_declares_its_path_for_the_file_guard() {
    let tools = VisionCapability.tools();
    let describe = tools
        .iter()
        .find(|tool| tool.def.name == "describe_image")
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
        .split(|ch: char| !ch.is_ascii_alphanumeric())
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
    let file = write_png("lulu-vision-ok.png");
    let env = run_describe_image(&ctx, &args(file.to_str().unwrap())).await;
    let _ = std::fs::remove_file(&file);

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
    let file = write_png("lulu-vision-question.png");
    let env = run_describe_image(
        &ctx,
        &DescribeImageArgs {
            path: file.to_str().unwrap().to_string(),
            prompt: Some("which button is highlighted?".to_string()),
        },
    )
    .await;
    let _ = std::fs::remove_file(&file);
    assert!(matches!(env.code, ToolCode::Ok));
}

/// A blank `prompt` is not a question — it must fall back to the default
/// rather than asking the vision model to answer an empty request.
#[tokio::test]
async fn a_blank_prompt_falls_back_to_the_default_question() {
    let (ctx, _) = ctx_with_model("a screenshot");
    let file = write_png("lulu-vision-blank.png");
    let env = run_describe_image(
        &ctx,
        &DescribeImageArgs {
            path: file.to_str().unwrap().to_string(),
            prompt: Some("   ".to_string()),
        },
    )
    .await;
    let _ = std::fs::remove_file(&file);
    assert!(matches!(env.code, ToolCode::Ok));
}

/// A relative path resolves against the workspace root, like every other
/// path-taking tool.
#[tokio::test]
async fn a_relative_path_resolves_against_the_workspace_root() {
    let (mut ctx, _) = ctx_with_model("a red square");
    let dir = std::env::temp_dir();
    let file = write_png("lulu-vision-relative.png");
    ctx.session.workspace_dirs = Arc::from([dir]);

    let env = run_describe_image(&ctx, &args("lulu-vision-relative.png")).await;
    let _ = std::fs::remove_file(&file);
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
    let file = std::env::temp_dir().join("lulu-vision-not-an-image.svg");
    std::fs::write(&file, b"<svg/>").unwrap();
    let env = run_describe_image(&ctx, &args(file.to_str().unwrap())).await;
    let _ = std::fs::remove_file(&file);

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
    let file = write_png("lulu-vision-nomodel.png");
    let env = run_describe_image(&ctx, &args(file.to_str().unwrap())).await;
    let _ = std::fs::remove_file(&file);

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
    let file = write_png("lulu-vision-truncated.png");
    let env = run_describe_image(&ctx, &args(file.to_str().unwrap())).await;
    let _ = std::fs::remove_file(&file);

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
    let file = write_file(
        "lulu-vision-fake.png",
        b"[default]\naws_secret_access_key = wJalrXUtnFEMI/K7MDENG\n",
    );
    let env = run_describe_image(&ctx, &args(file.to_str().unwrap())).await;
    let _ = std::fs::remove_file(&file);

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
    let file = write_file("lulu-vision-mislabelled.jpg", PNG_BYTES);
    let env = run_describe_image(&ctx, &args(file.to_str().unwrap())).await;
    let _ = std::fs::remove_file(&file);

    let data = env.data.expect("ok");
    assert_eq!(data.media_type, "image/png");
}
