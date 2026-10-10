use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, ToolResponse};
use model::Tool;
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs, ToolResult};

use super::fetch::{fetch, DEFAULT_MAX_CHARS};

/// Typed payload for the `web_fetch` tool. The `content` is the inherent
/// payload (markdown/JSON/text) and stays free text; the truncation signal —
/// previously a prose suffix appended to the body — is now the typed
/// `truncated` flag plus the cap that fired, so the model reads the cut-off
/// state structurally rather than scanning for an English marker.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `web_fetch` tool. The `content` is the inherent\n\
                   payload (markdown/JSON/text) and stays free text; the truncation signal —\n\
                   previously a prose suffix appended to the body — is now the typed\n\
                   `truncated` flag plus the cap that fired, so the model reads the cut-off\n\
                   state structurally rather than scanning for an English marker."
)]
pub struct WebFetchData {
    #[field(
        description = "The fetched, cleaned content (markdown for HTML, fenced JSON, or text)."
    )]
    pub content: String,
    #[field(description = "True when the body hit the size cap and `content` is only the head.")]
    pub truncated: bool,
    #[field(
        description = "The char cap that fired — present only when `truncated`, so the model\n\
                       knows the source is longer than what it received (zero-trust M1)."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated_at_chars: Option<usize>,
    #[field(
        description = "The final URL after redirects, and the content-type we dispatched on —\n\
                       echoed so the model knows what it actually got."
    )]
    pub final_url: String,
    #[field(description = "The content-type the content was dispatched on.")]
    pub content_type: String,
}

#[derive(Clone)]
pub struct WebFetchCapability;

#[async_trait]
impl Capability for WebFetchCapability {
    fn name(&self) -> &'static str {
        "web-fetch-direct"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("web-fetch")
    }

    fn description(&self) -> &'static str {
        "Reads pages the model links to"
    }

    fn display_name(&self) -> &'static str {
        "web fetch"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Web
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.web_fetch_tool()]
    }
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(WebFetchCapability)
}

/// Arguments for the `web_fetch` tool.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(crate) struct WebFetchArgs {
    #[field(description = "Absolute URL to fetch. http or https only.")]
    url: String,
}

impl WebFetchCapability {
    #[tool(
        name = "web_fetch",
        canonical,
        description = "Fetch a URL and return its content as markdown (HTML), a fenced code block (JSON), or text (plain/markdown source). Use this to read articles, documentation, or any web page the user references. Output is capped at 50000 characters.",
        read_only,
        external_content,
        deferred
    )]
    #[tracing::instrument(name = "tool.web_fetch", skip_all, fields(tool.url = %args.url))]
    async fn web_fetch(&self, args: WebFetchArgs) -> Result<ToolResponse<WebFetchData>, String> {
        // Both arms return the shared envelope: a successful fetch as a typed
        // `WebFetchData`, a failure as `ToolResponse::error`.
        let envelope = match fetch(&args.url).await {
            Ok(ok) => {
                let summary = format!(
                    "{} chars from {}{}",
                    ok.content.chars().count(),
                    ok.final_url,
                    if ok.truncated { " (truncated)" } else { "" }
                );
                let data = WebFetchData {
                    truncated_at_chars: ok.truncated.then_some(DEFAULT_MAX_CHARS),
                    content: ok.content,
                    truncated: ok.truncated,
                    final_url: ok.final_url,
                    content_type: ok.content_type,
                };
                // A truncated body is a successful-but-capped result — use the
                // `Truncated` code so the floor renderer and the model both see
                // the cut-off state.
                if data.truncated {
                    ToolResponse::truncated(summary, data)
                } else {
                    ToolResponse::ok(summary, data)
                }
            }
            Err(e) => ToolResponse::<WebFetchData>::error("web_fetch failed", e.to_string()),
        };
        Ok(envelope)
    }
}
