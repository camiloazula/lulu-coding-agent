use capabilities_core::workspace_fs::slash_spelled;
use rmcp::model::{CallToolResult, ContentBlock, ResourceContents};
use serde_json::{json, Value};

use super::images::ImageOutcome;

/// What the model is told beside every saved image.
const IMAGE_NOTE: &str =
    "The image is saved at `path`. Pass that path to describe_image to look at it.";

/// `images` holds one outcome for each image block of `result`, in order
/// (`images::save_images`).
pub(super) fn summarize_call_result(result: &CallToolResult, images: &[ImageOutcome]) -> Value {
    json!({
        "content": summarize_content_blocks(&result.content, images),
        "structuredContent": result.structured_content,
        "isError": result.is_error.unwrap_or(false),
    })
}

fn summarize_content_blocks(blocks: &[ContentBlock], images: &[ImageOutcome]) -> Value {
    let mut images = images.iter();
    Value::Array(
        blocks
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => json!({ "type": "text", "text": text.text }),
                ContentBlock::Image(image) => match images.next() {
                    Some(ImageOutcome::Saved { path, bytes }) => json!({
                        "type": "image",
                        "mimeType": image.mime_type,
                        "path": slash_spelled(path),
                        "bytes": bytes,
                        "note": IMAGE_NOTE,
                    }),
                    Some(ImageOutcome::Refused(reason)) => json!({
                        "type": "image",
                        "mimeType": image.mime_type,
                        "refused": reason,
                    }),
                    None => json!({
                        "type": "image",
                        "mimeType": image.mime_type,
                        "bytes": image.data.len(),
                    }),
                },
                ContentBlock::Audio(audio) => {
                    json!({ "type": "audio", "mimeType": audio.mime_type, "bytes": audio.data.len() })
                }
                ContentBlock::Resource(resource) => {
                    json!({ "type": "resource", "resource": summarize_resource(&resource.resource) })
                }
                ContentBlock::ResourceLink(resource) => json!({ "type": "resourceLink", "uri": resource.uri, "name": resource.name }),
                _ => json!({ "type": "unknown" }),
            })
            .collect(),
    )
}

pub(super) fn summarize_resource(resource: &ResourceContents) -> Value {
    match resource {
        ResourceContents::TextResourceContents {
            uri,
            mime_type,
            text,
            ..
        } => json!({ "uri": uri, "mimeType": mime_type, "text": text }),
        ResourceContents::BlobResourceContents {
            uri,
            mime_type,
            blob,
            ..
        } => json!({ "uri": uri, "mimeType": mime_type, "bytes": blob.len() }),
        _ => json!({ "type": "unknown" }),
    }
}
