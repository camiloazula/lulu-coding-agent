//! Bounded child-process output capture, shared by every shell runner (the
//! `bash` tool and the `!cmd` bang shells). A wall-clock timeout alone does
//! not bound memory: a fast, verbose command (`yes`, an uncapped build log)
//! can produce gigabytes inside the timeout window.
//!
//! The shell runners also share what a stopped run must leave behind: nothing.
//! The child goes in a group of its own ([`spawn_grouped`]) and the whole
//! group is killed ([`terminate_and_reap`], or by dropping the run in
//! [`output_capped`]).

use tokio::io::AsyncReadExt;

mod group;

pub use group::{
    no_window, spawn_group_leader, spawn_grouped, terminate_and_reap, GroupWatch, KillGroupOnDrop,
    ProcessGroup,
};

/// Per-stream cap on captured stdout/stderr bytes. Generous: the
/// model-facing result is truncated far below this anyway, so this is a
/// memory backstop, not the primary truncation mechanism.
pub const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Read `reader` into a `Vec<u8>` capped at `limit` bytes. Once the cap is hit,
/// further bytes are read and discarded (not buffered) rather than stopping
/// outright — the child process would otherwise block forever writing to a
/// full OS pipe buffer once nothing drains it.
pub async fn read_capped(reader: impl tokio::io::AsyncRead + Unpin, limit: usize) -> Vec<u8> {
    read_capped_each(reader, limit, |_| {}).await
}

/// [`read_capped`] that also hands `each` every chunk as it is read, the
/// capped-away ones too: a caller that shows the output while the process
/// runs bounds what it shows itself.
pub async fn read_capped_each(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    limit: usize,
    mut each: impl FnMut(&[u8]),
) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        each(&chunk[..n]);
        if buf.len() < limit {
            let take = (limit - buf.len()).min(n);
            buf.extend_from_slice(&chunk[..take]);
        }
    }
    buf
}

/// Run `command` to completion with stdin closed and stdout/stderr captured
/// through [`read_capped`] at [`MAX_STREAM_BYTES`] each — the bounded
/// counterpart of `Command::output`, which buffers both streams without
/// limit. Both pipes are drained while waiting so a child blocked on a full
/// pipe cannot deadlock the wait.
///
/// The child is in a group of its own ([`spawn_grouped`]), and
/// dropping this future before the run ends, as a cancel or a timeout does,
/// kills the whole group, not just the child: a `sleep 30; echo done` leaves
/// no `sleep` behind.
pub async fn output_capped(
    command: &mut tokio::process::Command,
) -> std::io::Result<std::process::Output> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let (mut child, group) = spawn_grouped(command)?;
    let mut group = KillGroupOnDrop::new(group);
    // `take()` cannot be `None`: stdout/stderr were both just set to
    // `piped()`, and tokio populates the matching `Child` field for every
    // successful spawn with that Stdio kind.
    #[expect(
        clippy::expect_used,
        reason = "stdout/stderr are unconditionally piped() above, so Child always has both for a successful spawn"
    )]
    let stdout_pipe = child.stdout.take().expect("stdout is piped");
    #[expect(
        clippy::expect_used,
        reason = "stdout/stderr are unconditionally piped() above, so Child always has both for a successful spawn"
    )]
    let stderr_pipe = child.stderr.take().expect("stderr is piped");
    // Boxed so the two 8 KiB read buffers live on the heap rather than in
    // every caller's future.
    let (status, stdout, stderr) = Box::pin(async move {
        tokio::join!(
            child.wait(),
            read_capped(stdout_pipe, MAX_STREAM_BYTES),
            read_capped(stderr_pipe, MAX_STREAM_BYTES),
        )
    })
    .await;
    // The run ended on its own: what the shell left running in the
    // background after it exited is not this run's to kill.
    group.disarm();
    Ok(std::process::Output {
        status: status?,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests;
