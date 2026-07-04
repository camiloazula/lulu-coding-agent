use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use model::Tool;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tool_macro::tool;

/// Typed payload for the `describe_image` tool. `description` is the inherent
/// text payload (the model-facing description). `path` echoes which file was
/// analyzed; `implemented` flags that multimodal support is not yet wired, so
/// the model treats the placeholder description as such rather than as a real
/// analysis (the value carried in prose before).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VisionData {
    pub path: String,
    pub description: String,
    pub implemented: bool,
}

/// Arguments for the `describe_image` tool.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DescribeImageArgs {
    /// Path to the image file.
    pub path: String,
}

#[derive(Clone)]
pub struct VisionCapability;

#[async_trait]
impl Capability for VisionCapability {
    fn name(&self) -> &'static str {
        "vision"
    }
    fn description(&self) -> &'static str {
        "Image analysis."
    }

    fn locked(&self) -> bool {
        true
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.describe_image_tool()]
    }
}

impl VisionCapability {
    // Deliberately NOT `#[tool(read_only)]`: this accepts an arbitrary host
    // path and is not workspace-confined, so the approval gateway must treat it
    // as writable — confirmed in Default mode rather than run un-prompted —
    // otherwise it's an out-of-workspace filesystem oracle. (The agent is
    // handed this tool; the gateway, not the agent, decides whether it runs.)
    #[tool(
        name = "describe_image",
        description = "Describe or analyze an image file.",
        deferred
    )]
    #[tracing::instrument(name = "vision.describe_image", skip_all, fields(image.path = %args.path))]
    async fn describe_image(
        &self,
        args: DescribeImageArgs,
    ) -> Result<ToolResponse<VisionData>, String> {
        Ok(run_describe_image(Some(&args.path)))
    }
}

/// Core `describe_image` logic, factored out of the tool method so it's
/// testable without building a tool/context. Returns the shared typed envelope
/// directly (the framework serializes it); a missing or absent file is an
/// `error` envelope, an existing one an `ok` envelope flagging that multimodal
/// support is not yet wired.
fn run_describe_image(path_arg: Option<&str>) -> ToolResponse<VisionData> {
    let Some(path) = path_arg.map(str::to_string) else {
        return ToolResponse::error("missing path", "missing 'path'");
    };

    if !std::path::Path::new(&path).exists() {
        return ToolResponse::error("file not found", format!("File not found: {path}"));
    }

    let data = VisionData {
        description: format!(
            "Image at {path}: vision capability loaded but multimodal message support not yet \
             implemented"
        ),
        path,
        // Multimodal support isn't wired yet — flag it typed so the model knows
        // this is a placeholder, not analysis.
        implemented: false,
    };
    ToolResponse::ok("image not yet analyzable", data)
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(VisionCapability)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_metadata_is_complete() {
        use capabilities_core::Capability;
        capabilities_core::check_tool_metadata(&VisionCapability.tools()).unwrap();
    }

    #[test]
    fn missing_path_returns_error_envelope() {
        let env = run_describe_image(None);
        assert!(matches!(env.code, capabilities_core::ToolCode::Error));
        assert!(env.data.is_none());
        assert!(env.error.unwrap().contains("path"));
    }

    #[test]
    fn nonexistent_file_returns_error_envelope() {
        let env = run_describe_image(Some("/definitely/not/here-xyz.png"));
        assert!(matches!(env.code, capabilities_core::ToolCode::Error));
        assert!(env.error.unwrap().contains("File not found"));
    }

    #[test]
    fn existing_file_returns_typed_data_with_implemented_flag() {
        // An existing file yields an `ok` envelope whose typed data flags that
        // multimodal support isn't wired yet (the fact that used to be buried in
        // the prose string).
        let tmp = std::env::temp_dir().join("lulu-vision-test.png");
        std::fs::write(&tmp, b"not really an image").unwrap();
        let env = run_describe_image(Some(tmp.to_str().unwrap()));
        let _ = std::fs::remove_file(&tmp);
        assert!(matches!(env.code, capabilities_core::ToolCode::Ok));
        let data = env.data.expect("ok envelope carries data");
        assert!(!data.implemented, "multimodal support is not yet wired");
        assert!(data.path.contains("lulu-vision-test.png"));
        assert!(!data.description.is_empty());
    }
}
