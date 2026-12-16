//! What the live browser tests (`live_chrome`, `live_browsers`) share: a
//! model that is never asked, the `npx` check, a local origin that redirects,
//! and the reading of a tool's reply. Neither test runs in a gate.
#![expect(
    clippy::unwrap_used,
    reason = "a failed step should fail the test loudly"
)]

use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext};
use capability_mcp::McpCapability;
use model::{CompletionRequest, Model};
use serde_json::Value;

pub(crate) struct NoModel;

#[async_trait::async_trait]
impl Model for NoModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "none"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// `Ok` when `npx` runs, or why the test is skipped.
pub(crate) fn npx_available() -> Result<(), String> {
    let npx = std::process::Command::new("npx")
        .arg("--version")
        .output()
        .map_err(|error| format!("npx is not available: {error}"))?;
    if npx.status.success() {
        Ok(())
    } else {
        Err("npx --version failed".to_owned())
    }
}

/// A plain-HTTP origin on the loopback interface: `/` is a page and `/hop`
/// redirects to `target`.
pub(crate) async fn origin_redirecting_to(target: &str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let target = target.to_owned();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let target = target.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0_u8; 4096];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let answer = if head.starts_with("GET /hop ") {
                    format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    {
                        let body = "<html><body>hello local</body></html>";
                        format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    }
                };
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    address
}

/// Every text block of a tool result, joined.
pub(crate) fn texts(reply: &str) -> String {
    let reply: Value = serde_json::from_str(reply).unwrap_or(Value::String(reply.to_owned()));
    reply["result"]["content"].as_array().map_or_else(
        || reply.to_string(),
        |blocks| {
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        },
    )
}

/// Call the MCP tool `name`. A failed call is a result too: the server's error
/// text is what the model would read.
pub(crate) async fn call(mcp: &Arc<McpCapability>, name: String, args: Value) -> String {
    let tool = mcp
        .tools()
        .into_iter()
        .find(|candidate| candidate.def.name == name)
        .unwrap_or_else(|| panic!("no tool {name}"));
    match (tool.handler)(CapabilityContext::detached(), args).await {
        Ok(reply) => texts(&reply),
        Err(error) => error.to_string(),
    }
}

/// The text the proxy sends for a refused address (`403` body).
pub(crate) fn refused_at_proxy(text: &str, host_and_port: &str) -> bool {
    text.contains(&format!("lulu blocked the connection to {host_and_port}"))
}

/// The argument lines of every process on the machine (`ps -axo args`).
pub(crate) fn process_arguments() -> Vec<String> {
    let output = std::process::Command::new("ps")
        .args(["-axo", "args"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}
