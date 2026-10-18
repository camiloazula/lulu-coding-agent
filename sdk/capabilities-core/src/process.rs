//! Bounded child-process output capture, shared by every shell runner (the
//! `bash` tool and the `!cmd` bang shells). A wall-clock timeout alone does
//! not bound memory: a fast, verbose command (`yes`, an uncapped build log)
//! can produce gigabytes inside the timeout window.

use tokio::io::AsyncReadExt;

/// Per-stream cap on captured stdout/stderr bytes. Generous: the
/// model-facing result is truncated far below this anyway, so this is a
/// memory backstop, not the primary truncation mechanism.
pub const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Read `reader` into a `Vec<u8>` capped at `cap` bytes. Once the cap is hit,
/// further bytes are read and discarded (not buffered) rather than stopping
/// outright — the child process would otherwise block forever writing to a
/// full OS pipe buffer once nothing drains it.
pub async fn read_capped(reader: impl tokio::io::AsyncRead + Unpin, cap: usize) -> Vec<u8> {
    read_capped_each(reader, cap, |_| {}).await
}

/// [`read_capped`] that also hands `each` every chunk as it is read, the
/// capped-away ones too: a caller that shows the output while the process
/// runs bounds what it shows itself.
pub async fn read_capped_each(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    cap: usize,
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
        if buf.len() < cap {
            let take = (cap - buf.len()).min(n);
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
pub async fn output_capped(
    command: &mut tokio::process::Command,
) -> std::io::Result<std::process::Output> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    // `take()` cannot be `None`: stdout/stderr were both just set to
    // `piped()`, and tokio populates the matching `Child` field for every
    // successful spawn with that Stdio kind.
    #[allow(
        clippy::expect_used,
        reason = "stdout/stderr are unconditionally piped() above, so Child always has both for a successful spawn"
    )]
    let stdout_pipe = child.stdout.take().expect("stdout is piped");
    #[allow(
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
    Ok(std::process::Output {
        status: status?,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_capped_keeps_the_head_and_drains_the_rest() {
        let data = vec![b'a'; 20_000];
        let out = read_capped(std::io::Cursor::new(data), 1_000).await;
        assert_eq!(out.len(), 1_000);
        assert!(out.iter().all(|&b| b == b'a'));
        let out = read_capped(std::io::Cursor::new(b"short".to_vec()), 1_000).await;
        assert_eq!(out, b"short");
    }

    #[tokio::test]
    async fn read_capped_each_shows_every_chunk_even_past_the_cap() {
        let mut seen = 0;
        let out = read_capped_each(std::io::Cursor::new(vec![b'a'; 20_000]), 1_000, |chunk| {
            seen += chunk.len();
        })
        .await;
        assert_eq!(out.len(), 1_000);
        assert_eq!(seen, 20_000);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_capped_bounds_a_verbose_child_and_keeps_its_status() {
        // Twice the cap on stdout, a line on stderr, and a non-zero exit: the
        // head of each stream survives, the status is real, and the run ends
        // (the child was not left blocked on a full pipe).
        let mut command = tokio::process::Command::new("sh");
        command.arg("-c").arg(format!(
            "head -c {} /dev/zero; echo err >&2; exit 3",
            MAX_STREAM_BYTES * 2
        ));
        command.kill_on_drop(true);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            output_capped(&mut command),
        )
        .await
        .expect("a capped read cannot stall on the child")
        .expect("spawns");
        assert_eq!(output.stdout.len(), MAX_STREAM_BYTES);
        assert_eq!(output.stderr, b"err\n");
        assert_eq!(output.status.code(), Some(3));
    }
}
