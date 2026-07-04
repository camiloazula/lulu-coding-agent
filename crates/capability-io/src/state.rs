//! Internal sandbox state + OS operations.
//!
//! `Inner` holds immutable workspace roots plus the actual filesystem/shell
//! methods. Lives behind an `Arc` in `LocalIo` so the tool closures the agent
//! invokes can capture it cheaply. Mutable per-session state, such as bash cwd,
//! is stored on `CapabilityContext::session_state`.

use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use capabilities_core::CapabilityContext;
use tokio::io::AsyncReadExt;

pub(crate) const CWD_MARKER: &str = "__LULU_CWD__:";
const STATE_OWNER: &str = "io-local";
const BASH_CWD_KEY: &str = "bash-cwd";

/// Per-stream cap on captured `bash()` stdout/stderr bytes. Wall-clock
/// `timeout` alone doesn't bound memory — a fast but extremely verbose
/// command (`yes`, an uncapped build log) can produce gigabytes within the
/// timeout window. Generous: the model-facing result is truncated far below
/// this by `tool_offload` anyway, so this is a memory backstop, not the
/// primary truncation mechanism.
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Read `reader` into a `Vec<u8>` capped at `cap` bytes. Once the cap is hit,
/// further bytes are read and discarded (not buffered) rather than stopping
/// outright — the child process would otherwise block forever writing to a
/// full OS pipe buffer once nothing drains it.
async fn read_capped(mut reader: impl tokio::io::AsyncRead + Unpin, cap: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if buf.len() < cap {
            let take = (cap - buf.len()).min(n);
            buf.extend_from_slice(&chunk[..take]);
        }
    }
    buf
}

pub(crate) struct Inner {
    /// Absolute, frozen-per-session workspace roots. First entry is the
    /// primary root that relative paths resolve against.
    pub(crate) workspace: Vec<PathBuf>,
}

#[derive(Debug)]
pub(crate) enum ReadOutput {
    File(Vec<u8>),
    Dir(Vec<String>),
}

#[derive(Debug)]
pub(crate) struct BashOutput {
    pub(crate) exit_code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SandboxError {
    #[error("not found")]
    NotFound,
    #[error("path is a directory")]
    IsDir,
    #[error("pattern matches {0} times — disambiguate")]
    Ambiguous(usize),
    #[error("pattern not found in file")]
    PatternNotFound,
    #[error("timeout after {0:?}")]
    Timeout(Duration),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("utf-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

pub(crate) type SandboxResult<T> = Result<T, SandboxError>;

impl Inner {
    /// Apply the workspace-relative resolution rule: absolute paths
    /// stay absolute, relative paths join against `workspace[0]`.
    /// Lexical `..` / `.` normalization in both cases.
    pub(crate) fn resolve(&self, path: &Path) -> PathBuf {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace[0].join(path)
        };
        normalize_path(&abs)
    }

    /// Confine a read or write target to the canonical workspace. `resolve`
    /// only does *lexical* `..`/`.` normalization, so a symlinked path
    /// component (e.g. `workspace/link` → `/etc`) or a symlinked target file
    /// would otherwise redirect the access — and, for writes, the atomic
    /// rename — outside the sandbox. Canonicalize the deepest existing
    /// ancestor (which resolves every symlink in the path) and require it to
    /// live under a canonical workspace root. This is the single confinement
    /// gate shared by `read`/`write`/`edit`, enforced in every permission
    /// mode (M12).
    pub(crate) fn ensure_within_workspace(&self, target: &Path) -> SandboxResult<()> {
        let mut probe = target;
        let anchor = loop {
            if probe.exists() {
                break probe;
            }
            match probe.parent() {
                Some(parent) => probe = parent,
                None => {
                    return Err(SandboxError::Io(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "path has no existing ancestor to anchor against",
                    )))
                }
            }
        };
        let canon = anchor.canonicalize().map_err(SandboxError::Io)?;
        let contained = self.workspace.iter().any(|root| {
            root.canonicalize()
                .is_ok_and(|root| canon.starts_with(&root))
        });
        if contained {
            Ok(())
        } else {
            Err(SandboxError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "path resolves outside the workspace",
            )))
        }
    }

    pub(crate) async fn read(&self, path: &Path) -> SandboxResult<ReadOutput> {
        let p = self.resolve(path);
        // Confine reads to the workspace, exactly like the search tools: an
        // out-of-workspace read errors rather than escalating to a prompt.
        self.ensure_within_workspace(&p)?;
        if !p.exists() {
            return Err(SandboxError::NotFound);
        }
        if p.is_dir() {
            // tokio::fs::read_dir walks on the blocking pool (off the reactor),
            // and DirEntry::file_type() reuses the type readdir already returned
            // (d_type on Linux/macOS) instead of a fresh is_dir() stat syscall
            // per entry — the old `e.path().is_dir()` stat'd every entry of the
            // directory, so a node_modules-sized dir was O(entries) blocking
            // syscalls on an async worker.
            let mut rd = tokio::fs::read_dir(&p).await?;
            let mut entries: Vec<String> = Vec::new();
            while let Some(entry) = rd.next_entry().await? {
                let name = entry.file_name().to_string_lossy().to_string();
                let is_dir = entry.file_type().await.is_ok_and(|ft| ft.is_dir());
                entries.push(if is_dir { format!("{name}/") } else { name });
            }
            entries.sort();
            return Ok(ReadOutput::Dir(entries));
        }
        let bytes = tokio::fs::read(&p).await?;
        Ok(ReadOutput::File(bytes))
    }

    pub(crate) async fn write(&self, path: &Path, content: &[u8]) -> SandboxResult<()> {
        let p = self.resolve(path);
        // Resolve symlinks on the target's existing ancestry and require the
        // canonical location to live under a workspace root. Lexical `resolve`
        // alone can be steered out of the workspace by a symlinked path
        // component or a symlinked target file, so the atomic rename below
        // could otherwise clobber through a link. This is defense-in-depth
        // beneath the permission layer.
        self.ensure_within_workspace(&p)?;
        if let Some(parent) = p.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        // Atomic publish: write a temp sibling then rename over the target,
        // so a crash mid-write can't truncate/corrupt the existing file and
        // a concurrent reader never observes a half-written file.
        let tmp = temp_sibling(&p);
        tokio::fs::write(&tmp, content).await?;
        if let Err(e) = tokio::fs::rename(&tmp, &p).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(SandboxError::Io(e));
        }
        Ok(())
    }

    pub(crate) async fn edit(&self, path: &Path, old: &str, new: &str) -> SandboxResult<()> {
        let bytes = match self.read(path).await? {
            ReadOutput::File(b) => b,
            ReadOutput::Dir(_) => return Err(SandboxError::IsDir),
        };
        let text = String::from_utf8(bytes)?;
        match text.matches(old).count() {
            0 => return Err(SandboxError::PatternNotFound),
            1 => {}
            n => return Err(SandboxError::Ambiguous(n)),
        }
        let new_text = text.replacen(old, new, 1);
        self.write(path, new_text.as_bytes()).await
    }

    pub(crate) async fn bash(
        &self,
        ctx: &CapabilityContext,
        command: &str,
        timeout: Duration,
    ) -> SandboxResult<BashOutput> {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let bash_cwd = ctx
            .session_state
            .get_or_insert_with(STATE_OWNER, BASH_CWD_KEY, || {
                Mutex::new(self.workspace[0].clone())
            });
        let cwd = bash_cwd
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();

        let wrapped = format!(
            "{command}\n__rc__=$?\nprintf \"\\n{CWD_MARKER}%s\\n\" \"$(pwd)\"\nexit $__rc__"
        );

        let mut cmd = tokio::process::Command::new(&shell);
        cmd.arg("-c")
            .arg(&wrapped)
            .current_dir(&cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // If this future is dropped (e.g. the whole turn is cancelled),
            // reap the shell instead of orphaning it.
            .kill_on_drop(true);
        // Put the shell in its own process group so a timeout can signal the
        // entire tree — backgrounded children included — not just the shell.
        // unix-only: on non-unix targets there is no process-group kill, so a
        // timeout only `kill_on_drop`s the shell itself — any of its
        // background children (`cmd &`) survive the timeout. No Windows Job
        // Object equivalent is implemented; this is a known gap there.
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd.spawn().map_err(SandboxError::Io)?;
        #[cfg(unix)]
        let pgid = child.id().and_then(|id| i32::try_from(id).ok());
        // Read stdout/stderr ourselves (capped — see `read_capped`) instead
        // of `wait_with_output`, which buffers both streams with no size
        // bound; only `timeout` below would otherwise guard memory. `take()`
        // cannot be `None`: stdout/stderr were both just set to `piped()`
        // above, and tokio always populates the matching `Child` field for a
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

        // Boxed so the two 8 KiB read buffers `read_capped` holds across
        // `.await` points live on the heap, not inline in `bash()`'s own
        // generated future — otherwise every caller awaiting `bash()` pays
        // for that stack space whether or not it's mid-read.
        let run = Box::pin(async {
            let (stdout, stderr) = tokio::join!(
                read_capped(stdout_pipe, MAX_STREAM_BYTES),
                read_capped(stderr_pipe, MAX_STREAM_BYTES),
            );
            let status = child.wait().await?;
            Ok::<_, std::io::Error>((status, stdout, stderr))
        });

        let (status, stdout_bytes, stderr_bytes) = match tokio::time::timeout(timeout, run).await {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return Err(SandboxError::Io(e)),
            Err(_) => {
                // The read+wait future was dropped on timeout; `kill_on_drop`
                // SIGKILLs the shell itself, but its children survive unless
                // we signal the whole group. The group id equals the shell's
                // pid (because of `process_group(0)`), and a negative pid
                // passed to `kill` targets the entire group. Bounded by its
                // own short timeout: a hung `kill` must not silently defeat
                // the caller's bash timeout by blocking here indefinitely.
                #[cfg(unix)]
                if let Some(pgid) = pgid {
                    const CLEANUP_KILL_TIMEOUT: Duration = Duration::from_secs(2);
                    let _ = tokio::time::timeout(
                        CLEANUP_KILL_TIMEOUT,
                        tokio::process::Command::new("kill")
                            .arg("-KILL")
                            .arg(format!("-{pgid}"))
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status(),
                    )
                    .await;
                }
                return Err(SandboxError::Timeout(timeout));
            }
        };

        let stdout_raw = String::from_utf8_lossy(&stdout_bytes).into_owned();
        let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();

        let mut stdout_lines: Vec<&str> = Vec::new();
        for line in stdout_raw.lines() {
            if let Some(new_dir) = line.strip_prefix(CWD_MARKER) {
                let new_path = PathBuf::from(new_dir.trim());
                if new_path.exists() {
                    *bash_cwd.lock().unwrap_or_else(PoisonError::into_inner) = new_path;
                }
            } else {
                stdout_lines.push(line);
            }
        }
        let stdout = stdout_lines.join("\n");

        Ok(BashOutput {
            exit_code: status.code().unwrap_or(-1),
            stdout,
            stderr,
        })
    }
}

/// Build a unique temp path in the same directory as `target`, used to
/// stage atomic writes before renaming over the target. Same-directory so
/// the rename stays on one filesystem (cross-device rename fails).
pub(crate) fn temp_sibling(target: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let stem = target
        .file_name()
        .map_or_else(|| "tmp".to_string(), |n| n.to_string_lossy().into_owned());
    target.with_file_name(format!(".{stem}.lulu-{pid}-{nanos}-{seq}.tmp"))
}

/// Lexical `..` / `.` normalization. Does NOT require the path to
/// exist (no `canonicalize`). Symlinks are NOT followed.
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                components.pop();
            }
            Component::CurDir => {}
            other => components.push(other),
        }
    }
    components.iter().collect()
}

/// Summarize a [`SandboxError`] into a short, stable code for the tool
/// response. Shared by every filesystem/shell adapter.
pub(crate) fn err_summary(e: &SandboxError) -> &'static str {
    match e {
        SandboxError::NotFound => "file not found",
        SandboxError::IsDir => "path is a directory",
        SandboxError::Ambiguous(_) => "ambiguous match",
        SandboxError::PatternNotFound => "pattern not found",
        SandboxError::Timeout(_) => "timeout",
        SandboxError::Io(_) => "io error",
        SandboxError::Utf8(_) => "utf-8 decode error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let mut p = std::env::temp_dir();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            p.push(format!("lulu-sandbox-test-{pid}-{nanos}-{seq}"));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_workspace() -> (PathBuf, TempDir) {
        let dir = TempDir::new();
        (dir.path().to_path_buf(), dir)
    }

    fn inner_at(root: PathBuf) -> Arc<Inner> {
        Arc::new(Inner {
            workspace: vec![root],
        })
    }

    #[tokio::test]
    async fn write_then_read_round_trip() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        inner
            .write(Path::new("hello.txt"), b"hello world")
            .await
            .unwrap();
        match inner.read(Path::new("hello.txt")).await.unwrap() {
            ReadOutput::File(b) => assert_eq!(b, b"hello world"),
            ReadOutput::Dir(_) => panic!("expected file"),
        }
    }

    // Reads are confined to the workspace, exactly like the search tools: an
    // existing file outside the workspace is refused, not returned. This is
    // what lets `read` auto-allow (never prompt) without becoming an
    // exfiltration hole.
    #[tokio::test]
    async fn read_is_confined_to_workspace() {
        let (root, _g) = temp_workspace();
        let (outside, _g2) = temp_workspace();
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, b"top secret").unwrap();
        let inner = inner_at(root);
        inner
            .read(&secret)
            .await
            .expect_err("read outside the workspace must be denied");
    }

    // M12: a symlinked path component pointing outside the workspace must not
    // let the atomic rename publish bytes outside the sandbox.
    #[cfg(unix)]
    #[tokio::test]
    async fn write_rejects_symlinked_dir_escape() {
        let (root, _g) = temp_workspace();
        let (outside, _g2) = temp_workspace();
        // `<root>/escape` -> `<outside>` (a real directory outside the sandbox).
        std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
        let inner = inner_at(root);
        let err = inner
            .write(Path::new("escape/pwned.txt"), b"x")
            .await
            .expect_err("write through a symlinked dir escape must be denied");
        assert!(matches!(err, SandboxError::Io(_)));
        // Nothing was written into the out-of-workspace directory.
        assert!(!outside.join("pwned.txt").exists());
    }

    // M12: a target file that is itself a symlink out of the workspace is
    // rejected rather than silently following the link.
    #[cfg(unix)]
    #[tokio::test]
    async fn write_rejects_symlinked_target_escape() {
        let (root, _g) = temp_workspace();
        let (outside, _g2) = temp_workspace();
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, b"original").unwrap();
        std::os::unix::fs::symlink(&secret, root.join("link.txt")).unwrap();
        let inner = inner_at(root);
        inner
            .write(Path::new("link.txt"), b"tampered")
            .await
            .expect_err("write to a symlink escaping the workspace must be denied");
        assert_eq!(std::fs::read(&secret).unwrap(), b"original");
    }

    #[tokio::test]
    async fn read_directory_lists_entries() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        inner.write(Path::new("a.txt"), b"").await.unwrap();
        inner.write(Path::new("b.txt"), b"").await.unwrap();
        match inner.read(Path::new(".")).await.unwrap() {
            ReadOutput::Dir(es) => {
                assert!(es.iter().any(|e| e == "a.txt"));
                assert!(es.iter().any(|e| e == "b.txt"));
            }
            ReadOutput::File(_) => panic!("expected dir"),
        }
    }

    #[tokio::test]
    async fn edit_replaces_unique_occurrence() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        inner
            .write(Path::new("f.txt"), b"alpha beta gamma")
            .await
            .unwrap();
        inner
            .edit(Path::new("f.txt"), "beta", "BETA")
            .await
            .unwrap();
        match inner.read(Path::new("f.txt")).await.unwrap() {
            ReadOutput::File(b) => assert_eq!(b, b"alpha BETA gamma"),
            ReadOutput::Dir(_) => panic!("expected file"),
        }
    }

    #[tokio::test]
    async fn edit_rejects_ambiguous() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        inner.write(Path::new("f.txt"), b"x x x").await.unwrap();
        let err = inner.edit(Path::new("f.txt"), "x", "y").await.unwrap_err();
        assert!(matches!(err, SandboxError::Ambiguous(3)));
    }

    #[tokio::test]
    async fn edit_rejects_missing_pattern() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        inner.write(Path::new("f.txt"), b"abc").await.unwrap();
        let err = inner.edit(Path::new("f.txt"), "z", "y").await.unwrap_err();
        assert!(matches!(err, SandboxError::PatternNotFound));
    }

    #[tokio::test]
    async fn bash_runs_and_returns_output() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        let ctx = CapabilityContext::detached();
        let out = inner
            .bash(&ctx, "echo hi", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(out.exit_code, 0);
        assert!(out.stdout.contains("hi"));
    }

    #[tokio::test]
    async fn bash_times_out_on_long_command() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root);
        let ctx = CapabilityContext::detached();
        let err = inner
            .bash(&ctx, "sleep 30", Duration::from_millis(150))
            .await
            .unwrap_err();
        assert!(matches!(err, SandboxError::Timeout(_)));
    }

    #[tokio::test]
    async fn bash_cd_persists_across_calls_internally() {
        let (root, _g) = temp_workspace();
        let subdir = root.join("nested");
        std::fs::create_dir_all(&subdir).unwrap();
        let inner = inner_at(root);
        let ctx = CapabilityContext::detached();
        inner
            .bash(&ctx, "cd nested", Duration::from_secs(5))
            .await
            .unwrap();
        let out = inner
            .bash(&ctx, "pwd", Duration::from_secs(5))
            .await
            .unwrap();
        let normalized_subdir = normalize_path(&subdir);
        assert!(out.stdout.contains(normalized_subdir.to_str().unwrap()));
    }

    #[tokio::test]
    async fn bash_cd_survives_inner_reinstantiation_for_same_session() {
        let (root, _g) = temp_workspace();
        let subdir = root.join("nested");
        std::fs::create_dir_all(&subdir).unwrap();
        let ctx = CapabilityContext::detached();

        let first = inner_at(root.clone());
        first
            .bash(&ctx, "cd nested", Duration::from_secs(5))
            .await
            .unwrap();

        let rebuilt = inner_at(root);
        let out = rebuilt
            .bash(&ctx, "pwd", Duration::from_secs(5))
            .await
            .unwrap();
        let normalized_subdir = normalize_path(&subdir);
        assert!(out.stdout.contains(normalized_subdir.to_str().unwrap()));
    }

    #[tokio::test]
    async fn bash_cd_does_not_affect_file_resolution() {
        let (root, _g) = temp_workspace();
        let subdir = root.join("nested");
        std::fs::create_dir_all(&subdir).unwrap();
        let inner = inner_at(root.clone());
        let ctx = CapabilityContext::detached();
        inner
            .bash(&ctx, "cd nested", Duration::from_secs(5))
            .await
            .unwrap();
        inner.write(Path::new("at_root.txt"), b"top").await.unwrap();
        assert!(root.join("at_root.txt").exists());
        assert!(!root.join("nested/at_root.txt").exists());
    }

    #[tokio::test]
    async fn absolute_paths_are_used_as_given() {
        let (root, _g) = temp_workspace();
        let inner = inner_at(root.clone());
        let absolute = root.join("explicit.txt");
        inner.write(&absolute, b"yes").await.unwrap();
        assert!(absolute.exists());
    }

    #[test]
    fn normalize_collapses_parent_dirs() {
        assert_eq!(
            normalize_path(Path::new("/a/b/../c")),
            PathBuf::from("/a/c")
        );
        assert_eq!(normalize_path(Path::new("/a/./b")), PathBuf::from("/a/b"));
    }
}
