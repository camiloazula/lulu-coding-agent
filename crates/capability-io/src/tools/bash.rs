//! The `bash` tool implementation. Runs a shell command and summarizes exit
//! code, stdout tail, and key error lines for the model. The schema and wiring
//! live with the `#[tool] bash` method in `lib.rs`.

use std::sync::Arc;
use std::time::Duration;

use capabilities_core::CapabilityContext;

use crate::format::extract_key_lines;
use crate::response::{BashData, ToolResponse};
use crate::state::{Inner, SandboxError};

/// Timeout applied when the model passes none.
pub(crate) const DEFAULT_BASH_TIMEOUT_SECS: u32 = 30;

/// Ceiling on the model-chosen `timeout`: the shell is the model's own
/// process, so an unclamped value lets one call hold the turn (and the
/// process group it owns) for as long as it likes.
pub(crate) const MAX_BASH_TIMEOUT_SECS: u32 = 600;

/// The wall-clock budget for a `bash` call: the requested seconds, defaulted
/// and clamped to [`MAX_BASH_TIMEOUT_SECS`].
pub(crate) fn effective_timeout(requested: Option<u32>) -> Duration {
    let secs = requested
        .unwrap_or(DEFAULT_BASH_TIMEOUT_SECS)
        .min(MAX_BASH_TIMEOUT_SECS);
    Duration::from_secs(u64::from(secs))
}

pub(crate) async fn run_bash(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: String,
    timeout_secs: Option<u32>,
) -> ToolResponse<BashData> {
    let timeout = effective_timeout(timeout_secs);
    let output = match inner.bash(ctx, &command, timeout).await {
        Ok(o) => o,
        Err(SandboxError::Timeout(d)) => {
            return ToolResponse::error(
                format!("timeout after {}s", d.as_secs()),
                format!(
                    "command timed out: {}",
                    command.chars().take(200).collect::<String>()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timeout_is_defaulted_and_clamped() {
        assert_eq!(
            effective_timeout(None),
            Duration::from_secs(u64::from(DEFAULT_BASH_TIMEOUT_SECS))
        );
        assert_eq!(effective_timeout(Some(5)), Duration::from_secs(5));
        assert_eq!(
            effective_timeout(Some(MAX_BASH_TIMEOUT_SECS)),
            Duration::from_secs(600)
        );
        // A model asking for an hour, or for u32::MAX, gets the ceiling.
        assert_eq!(effective_timeout(Some(3_600)), Duration::from_secs(600));
        assert_eq!(effective_timeout(Some(u32::MAX)), Duration::from_secs(600));
    }
}
