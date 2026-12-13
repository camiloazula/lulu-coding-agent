//! The sanitizer capability: its type, `impl Capability`, and its `after_tool` and
//! `after_finish` hooks.

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, FinishHooks, Hooks, ToolResultHooks,
};
use serde_json::Value;

use crate::file_text::carries_file_text;
use crate::{answer, clean, ID};

pub struct SanitizerCapability {}

impl Capability for SanitizerCapability {
    fn name(&self) -> &'static str {
        ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Cleans tool output and answers"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            results: Some(self),
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl ToolResultHooks for SanitizerCapability {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        if carries_file_text(name, args) {
            return;
        }
        let cleaned = clean::clean_result(result);
        if !cleaned.is_empty() {
            tracing::info!(
                tool = name,
                colour_codes = cleaned.colour_codes,
                progress_lines = cleaned.progress_lines,
                repeated_lines = cleaned.repeated_lines,
                "cleaned tool output"
            );
        }
    }
}

#[async_trait]
impl FinishHooks for SanitizerCapability {
    async fn after_finish(&self, _ctx: &CapabilityContext, answer: &mut String) {
        let Some((clean, cleaned)) = answer::clean_answer(answer) else {
            return;
        };
        tracing::info!(
            blank_lines = cleaned.blank_lines,
            trailing_spaces = cleaned.trailing_spaces,
            control_chars = cleaned.control_chars,
            zero_width = cleaned.zero_width,
            markup = cleaned.markup,
            "cleaned the final answer"
        );
        *answer = clean;
    }
}
