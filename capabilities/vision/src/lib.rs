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
mod capability;
#[cfg(test)]
mod golden_schemas;
mod tools;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::VisionCapability;
pub use tools::describe_image::{DescribeImageArgs, VisionData};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "vision";

pub fn register() -> Arc<dyn Capability> {
    Arc::new(VisionCapability)
}

#[cfg(test)]
mod tests;
