//! The `bash` tool implementation. Runs a shell command and summarizes exit
//! code, stdout tail, and key error lines for the model. The schema and wiring
//! live with the `#[tool] bash` method in `lib.rs`.

use std::sync::Arc;
use std::time::Duration;

use capabilities_core::CapabilityContext;

use crate::format::extract_key_lines;
use crate::response::{BashData, ToolResponse};
use crate::state::{Inner, SandboxError};

pub(crate) async fn run_bash(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: String,
    timeout_secs: Option<u32>,
) -> ToolResponse<BashData> {
    let timeout = Duration::from_secs(u64::from(timeout_secs.unwrap_or(30)));
    let output = match inner.bash(ctx, &command, timeout).await {
        Ok(o) => o,
        Err(SandboxError::Timeout(d)) => {
            return ToolResponse::error(
                format!("timeout after {}s", d.as_secs()),
                format!(
                    "command timed out: {}",
                    &command.chars().take(200).collect::<String>()
                ),
            );
        }
        Err(e) => return ToolResponse::error("shell error", e.to_string()),
    };
    let combined = if output.stderr.is_empty() {
        output.stdout.clone()
    } else {
        format!("{}\n[stderr]\n{}", output.stdout, output.stderr)
    };
    let key_lines = extract_key_lines(&combined, 10);
    let stdout_tail = if combined.len() > 800 {
        // Walk forward from the byte cut to the next char boundary —
        // raw indexing panics when the cut lands inside a multi-byte
        // codepoint (e.g. `cargo tree`'s `│` box-drawing chars).
        let mut cut = combined.len() - 800;
        while cut < combined.len() && !combined.is_char_boundary(cut) {
            cut += 1;
        }
        combined[cut..].to_string()
    } else {
        combined.clone()
    };
    let first_line = combined.trim().lines().next().unwrap_or("").to_string();
    let exit_code = output.exit_code;
    let summary = if first_line.is_empty() {
        format!("exit={exit_code}")
    } else {
        format!(
            "exit={exit_code}: {}",
            first_line.chars().take(160).collect::<String>()
        )
    };
    if exit_code == 0 {
        ToolResponse::ok(
            summary,
            BashData {
                exit: exit_code,
                stdout_tail,
                key_lines,
            },
        )
    } else {
        ToolResponse::error_with_data(
            summary,
            format!("command exited with code {exit_code}"),
            BashData {
                exit: exit_code,
                stdout_tail,
                key_lines,
            },
        )
    }
}
