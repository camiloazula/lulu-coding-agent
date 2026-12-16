//! The vision capability: its type, `impl Capability`, and the `describe_image` tool's
//! `#[tool]` wrapper.

use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use model::{Tool, ToolFault};
use tool_macro::tool;

use crate::tools::describe_image::{run_describe_image, DescribeImageArgs, VisionData};
use crate::ID;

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
    ) -> Result<ToolResponse<VisionData>, ToolFault> {
        Ok(run_describe_image(&ctx, &args).await)
    }
}
