use rmcp::model::{CallToolResult, ContentBlock, ResourceContents};
use serde_json::{json, Value};

pub(super) fn summarize_call_result(result: &CallToolResult) -> Value {
    json!({
        "content": summarize_content_blocks(&result.content),
        "structuredContent": result.structured_content,
        "isError": result.is_error.unwrap_or(false),
    })
}

fn summarize_content_blocks(blocks: &[ContentBlock]) -> Value {
    Value::Array(
        blocks
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => json!({ "type": "text", "text": text.text }),
                ContentBlock::Image(image) => {
                    json!({ "type": "image", "mimeType": image.mime_type, "bytes": image.data.len() })
                }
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
