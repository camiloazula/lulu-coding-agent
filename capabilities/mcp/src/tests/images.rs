//! An MCP `image` block is a file in the session's folder and a path in the
//! result (`crate::images`), through the real stdio transport.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::Engine as _;
use capabilities_core::{
    Capability, CapabilityContext, MemoryError, SessionLayout, SessionMemory, SessionMeta,
};
use model::{
    CompletionRequest, CompletionResponse, Message, Model, ModelError, Part, StopReason, Usage,
};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{json, Value};

use super::{fixture_capability_in, scratch_folder, FIXTURE_TOOL};
use crate::McpCapability;

/// A scratch folder made empty for one test and removed after it, so a
/// leftover from an earlier run (the same process id) cannot shift the
/// count of `echo-<n>`.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let folder = scratch_folder(name);
        std::fs::remove_dir_all(folder).unwrap();
        Self(scratch_folder(name))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A real 1x1 PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// What the fixture server answers for the messages that ask for a picture.
pub(super) fn fixture_reply(message: &str) -> Option<CallToolResult> {
    let image = |data: String, mime: &str| {
        Some(CallToolResult::success(vec![
            ContentBlock::text("pictured"),
            ContentBlock::image(data, mime),
        ]))
    };
    match message {
        "png" => image(PNG.to_string(), "image/png"),
        "two" => Some(CallToolResult::success(vec![
            ContentBlock::image(PNG, "image/png"),
            ContentBlock::image(PNG, "image/jpeg"),
        ])),
        "huge" => image(
            base64::engine::general_purpose::STANDARD.encode(vec![7u8; 9 * 1024 * 1024]),
            "image/png",
        ),
        "garbage" => image("not base64 !!".to_string(), "image/png"),
        "svg" => image(PNG.to_string(), "image/svg+xml"),
        _ => None,
    }
}

/// Session memory that only knows where a session's files live.
struct Layouts;

#[async_trait]
impl SessionMemory for Layouts {
    async fn reserve_session_id(&self, _cwd: &Path) -> Result<String, MemoryError> {
        Ok("s1".into())
    }
    async fn save_transcript(
        &self,
        _session_id: &str,
        _messages: &[Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn list_sessions(&self, _limit: usize) -> Vec<SessionMeta> {
        Vec::new()
    }
    async fn set_title(&self, _session_id: &str, _title: &str) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn set_archived(&self, _session_id: &str, _archived: bool) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn set_pinned(&self, _session_id: &str, _pinned: bool) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        Err(MemoryError::NotFound(session_id.into()))
    }
    async fn delete_session(&self, _session_id: &str) -> Result<bool, MemoryError> {
        Ok(false)
    }
    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        SessionLayout::under(Path::new(".lulu/sessions"), session_id)
    }
}

fn session_ctx(folder: &Path) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("s1");
    ctx.session.memory = Some(Arc::new(Layouts));
    ctx.session.workspace_dirs = Arc::from([folder.to_path_buf()]);
    ctx
}

/// Call the fixture's `echo` through `mcp_call_tool` and parse the envelope.
async fn call(capability: &McpCapability, ctx: CapabilityContext, message: &str) -> Value {
    let tools = capability.tools();
    let call_tool = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    let reply = (call_tool.handler)(
        ctx,
        json!({"server": "fixture", "tool": FIXTURE_TOOL, "arguments": {"message": message}}),
    )
    .await
    .unwrap();
    serde_json::from_str(&reply).unwrap()
}

fn image_blocks(envelope: &Value) -> Vec<&Value> {
    envelope["data"]["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["type"] == "image")
        .collect()
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    let images = folder.join(".lulu/sessions/s1/images");
    std::fs::read_dir(images)
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_png_block_is_a_file_in_the_session_folder_and_its_path() {
    let folder = Scratch::new("image-png");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;

    let envelope = call(&capability, session_ctx(folder), "png").await;
    let blocks = image_blocks(&envelope);
    assert_eq!(blocks.len(), 1, "{envelope}");
    let block = blocks[0];
    let expected = folder.join(".lulu/sessions/s1/images/echo-1.png");
    assert_eq!(block["path"], expected.display().to_string());
    assert_eq!(block["mimeType"], "image/png");
    assert!(
        block["note"].as_str().unwrap().contains("describe_image"),
        "the model is told what to do with the path: {block}"
    );
    assert!(
        block.get("data").is_none(),
        "the picture itself is not in the result"
    );
    let expected_bytes = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    assert_eq!(std::fs::read(&expected).unwrap(), expected_bytes);
    assert_eq!(block["bytes"], expected_bytes.len());
    // The text beside it is untouched.
    assert_eq!(envelope["data"]["result"]["content"][0]["text"], "pictured");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&expected).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "a picture is private to its owner");
    }

    // A second call gets its own file; the first is not overwritten.
    let again = call(&capability, session_ctx(folder), "png").await;
    assert_eq!(
        image_blocks(&again)[0]["path"],
        folder
            .join(".lulu/sessions/s1/images/echo-2.png")
            .display()
            .to_string()
    );
    assert_eq!(files_in(folder).len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_image_block_is_named_by_its_media_type() {
    let folder = Scratch::new("image-two");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;

    let envelope = call(&capability, session_ctx(folder), "two").await;
    let paths: Vec<String> = image_blocks(&envelope)
        .iter()
        .map(|block| block["path"].as_str().unwrap().to_string())
        .collect();
    let images = folder.join(".lulu/sessions/s1/images");
    assert_eq!(
        paths,
        [
            images.join("echo-1.png").display().to_string(),
            images.join("echo-2.jpg").display().to_string(),
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_over_the_cap_is_refused_with_a_line_and_no_file() {
    let folder = Scratch::new("image-huge");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;

    let envelope = call(&capability, session_ctx(folder), "huge").await;
    let blocks = image_blocks(&envelope);
    let refused = blocks[0]["refused"].as_str().unwrap();
    assert!(refused.contains("8388608-byte limit"), "{refused}");
    assert!(blocks[0].get("path").is_none());
    assert!(files_in(folder).is_empty(), "no file for a refused block");
    assert!(
        !folder.join(".lulu/sessions/s1/images").exists(),
        "not even the folder"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cap_is_a_setting_under_capabilities_mcp() {
    let folder = Scratch::new("image-cap");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;
    let cfg: config::Config = serde_json::from_value(json!({
        "capabilities": {"mcp": {"configurations": {"max_image_bytes": 16}}}
    }))
    .unwrap();
    capability.max_image_bytes.store(
        crate::images::max_image_bytes(&cfg),
        std::sync::atomic::Ordering::Relaxed,
    );

    let envelope = call(&capability, session_ctx(folder), "png").await;
    let refused = image_blocks(&envelope)[0]["refused"].as_str().unwrap();
    assert!(refused.contains("16-byte limit"), "{refused}");
    assert!(files_in(folder).is_empty());

    assert_eq!(
        crate::images::max_image_bytes(&config::Config::default()),
        8 * 1024 * 1024
    );
    let raised: config::Config = serde_json::from_value(json!({
        "capabilities": {"mcp": {"configurations": {"max_image_bytes": u64::MAX}}}
    }))
    .unwrap();
    assert_eq!(
        crate::images::max_image_bytes(&raised),
        crate::images::CEILING_MAX_IMAGE_BYTES
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_base64_and_unknown_types_are_a_line_and_no_file() {
    let folder = Scratch::new("image-bad");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;

    let envelope = call(&capability, session_ctx(folder), "garbage").await;
    let refused = image_blocks(&envelope)[0]["refused"].as_str().unwrap();
    assert!(refused.contains("not valid base64"), "{refused}");

    let envelope = call(&capability, session_ctx(folder), "svg").await;
    let refused = image_blocks(&envelope)[0]["refused"].as_str().unwrap();
    assert!(refused.contains("image/svg+xml"), "{refused}");

    assert!(files_in(folder).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_no_session_folder_the_image_is_refused_not_dropped_into_the_workspace() {
    let folder = Scratch::new("image-detached");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;

    let envelope = call(&capability, CapabilityContext::detached(), "png").await;
    let refused = image_blocks(&envelope)[0]["refused"].as_str().unwrap();
    assert!(refused.contains("no session folder"), "{refused}");
    assert!(!folder.join(".lulu").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_symlinked_images_folder_is_not_written_through() {
    #[cfg(unix)]
    {
        let folder = Scratch::new("image-link");
        let folder = folder.path();
        let elsewhere = Scratch::new("image-link-target");
        let elsewhere = elsewhere.path();
        let session = folder.join(".lulu/sessions/s1");
        std::fs::create_dir_all(&session).unwrap();
        std::os::unix::fs::symlink(elsewhere, session.join("images")).unwrap();
        let capability = fixture_capability_in(folder).await;

        let envelope = call(&capability, session_ctx(folder), "png").await;
        assert!(image_blocks(&envelope)[0].get("refused").is_some());
        assert_eq!(std::fs::read_dir(elsewhere).unwrap().count(), 0);
    }
}

/// A vision model that records what it was shown.
struct Seeing {
    seen: Mutex<Vec<CompletionRequest>>,
}

#[async_trait]
impl Model for Seeing {
    fn name(&self) -> &'static str {
        "scripted-vision"
    }
    async fn complete(&self, request: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        self.seen.lock().unwrap().push(request);
        Ok(CompletionResponse {
            message: Message::assistant_text("a single transparent pixel"),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
        })
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        unreachable!("the vision call never streams")
    }
}

/// The path in the result is the one `describe_image` reads: the picture the
/// server sent reaches the vision model, and its answer comes back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn describe_image_reads_the_path_the_result_names() {
    let folder = Scratch::new("image-describe");
    let folder = folder.path();
    let capability = fixture_capability_in(folder).await;
    let envelope = call(&capability, session_ctx(folder), "png").await;
    let path = image_blocks(&envelope)[0]["path"]
        .as_str()
        .unwrap()
        .to_string();

    let vision = Arc::new(Seeing {
        seen: Mutex::new(Vec::new()),
    });
    let mut ctx = session_ctx(folder);
    ctx.model.handle = Some(vision.clone());
    let tools = capability_vision::VisionCapability.tools();
    let describe = tools
        .iter()
        .find(|tool| tool.def.name == "describe_image")
        .unwrap();
    let reply = (describe.handler)(ctx, json!({"path": path}))
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["code"], "ok", "{reply}");
    assert_eq!(reply["data"]["description"], "a single transparent pixel");

    let seen = vision.seen.lock().unwrap();
    let sent = seen[0].messages[0]
        .parts
        .iter()
        .any(|part| matches!(part, Part::Image { media_type, .. } if media_type == "image/png"));
    assert!(sent, "the vision model was shown the PNG");
}
