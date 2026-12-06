//! Internal sandbox state + OS operations.
//!
//! `Inner` holds immutable workspace roots plus the actual filesystem/shell
//! methods. Lives behind an `Arc` in `LocalIo` so the tool closures the agent
//! invokes can capture it cheaply. Mutable per-session state, such as bash cwd,
//! is stored on `CapabilityContext::session_state`.

use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

use capabilities_core::process::{
    own_process_group, process_group_id, read_capped_each, terminate_and_reap, MAX_STREAM_BYTES,
};
use capabilities_core::{CapabilityContext, ShellFlavor};

pub(crate) const CWD_MARKER: &str = "__LULU_CWD__:";
/// The line after the working directory's: the exit code of each stage of the
/// command's last pipeline, space-separated (`PIPESTATUS`).
pub(crate) const PIPE_MARKER: &str = "__LULU_PIPE__:";
pub(crate) const STATE_OWNER: &str = "io-local";

/// Largest file `read` returns whole when no line range is given. Above it
/// the tool asks for a range instead of loading the file, so the check is
/// made on the file's size before any byte is read.
pub(crate) const MAX_UNRANGED_READ_BYTES: u64 = 1_000_000;

/// Hard ceiling on the bytes any single file read buffers, ranged reads and
/// `edit`/`write` pre-reads included. A ranged read still needs the whole
/// file to count lines; this keeps "the whole file" bounded.
pub(crate) const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) struct Inner {
    /// Absolute, frozen-per-session workspace roots. First entry is the
    /// primary root that relative paths resolve against.
    pub(crate) workspace: Vec<PathBuf>,
    /// The credential variables a `bash` child must not inherit, beyond
    /// [`config::SECRET_ENV_VARS`]: the ones the providers' `api_key_env` name
    /// (`Config::secret_env_vars`), set by `Capability::configure`.
    secret_env: RwLock<Vec<String>>,
    /// The OS sandbox's settings (`crate::sandbox`), set by
    /// `Capability::configure`; on, with every feature, until then.
    sandbox: RwLock<crate::sandbox::Settings>,
    /// The host isolates commands itself (`LocalIo::without_sandbox`): no
    /// setting turns the sandbox back on.
    host_isolated: std::sync::atomic::AtomicBool,
}

impl Inner {
    pub(crate) fn new(workspace: Vec<PathBuf>) -> Self {
        Self {
            workspace,
            secret_env: RwLock::new(Vec::new()),
            sandbox: RwLock::new(crate::sandbox::Settings::default()),
            host_isolated: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// A backend whose commands run outside the sandbox: a unit test binary is
    /// no launcher (the sandbox's own tests are `tests/sandbox.rs`).
    #[cfg(test)]
    pub(crate) fn unsandboxed(workspace: Vec<PathBuf>) -> Self {
        let inner = Self::new(workspace);
        inner.set_host_isolated();
        inner
    }

    /// The sandbox settings every later `bash` runs under.
    pub(crate) fn set_sandbox(&self, settings: crate::sandbox::Settings) {
        *self.sandbox.write().unwrap_or_else(PoisonError::into_inner) = settings;
    }

    /// Leave every later command outside the sandbox, whatever the settings.
    pub(crate) fn set_host_isolated(&self) {
        self.host_isolated
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// The sandbox settings now; off when the host isolates commands itself.
    pub(crate) fn sandbox(&self) -> crate::sandbox::Settings {
        let mut settings = self
            .sandbox
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if self
            .host_isolated
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            settings.enabled = false;
        }
        settings
    }

    /// Scrub `variables` (a config's `secret_env_vars`) from every later `bash`.
    pub(crate) fn set_secret_env(&self, variables: Vec<String>) {
        *self
            .secret_env
            .write()
            .unwrap_or_else(PoisonError::into_inner) = variables;
    }

    /// Remove every credential variable from `cmd`'s environment.
    fn scrub_secrets(&self, cmd: &mut tokio::process::Command) {
        for variable in config::SECRET_ENV_VARS {
            cmd.env_remove(variable);
        }
        for variable in self
            .secret_env
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            cmd.env_remove(variable);
        }
    }
}

#[derive(Debug)]
pub(crate) enum ReadOutput {
    File(Vec<u8>),
    Dir(Vec<String>),
    /// A regular file larger than the caller's byte limit; carries its size.
    /// Nothing was read.
    TooLarge(u64),
}

#[derive(Debug)]
pub(crate) struct BashOutput {
    pub(crate) exit_code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    /// The exit code of each stage of the command's last pipeline, as the
    /// shell reported it; empty when it could not (the shell is neither bash
    /// nor zsh).
    pub(crate) pipe_status: Vec<i32>,
    /// What the sandbox the command ran in allows, in the words a refusal
    /// shows the model; `None` when it ran outside one.
    pub(crate) sandbox: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SandboxError {
    #[error("not found")]
    NotFound,
    #[error("pattern matches {0} times — disambiguate")]
    Ambiguous(usize),
    #[error("pattern not found in file")]
    PatternNotFound,
    #[error("timeout after {0:?}")]
    Timeout(Duration),
    /// The sandbox is on and could not be applied: the command did not run.
    #[error("{0}")]
    SandboxUnavailable(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("utf-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

/// The byte span of `old` in `text` when it occurs exactly once.
///
/// An exact match wins. Failing that, both sides are compared with all
/// whitespace removed: a model that re-types a method chain on one line
/// (`.min().unwrap_or(0)`) still finds the two-line original, and the span it
/// gets back is the original text, so the replacement lands where the model
/// meant it. Ambiguity and absence are reported the same way in both modes.
pub(crate) fn locate_unique(text: &str, old: &str) -> SandboxResult<(usize, usize)> {
    match text
        .match_indices(old)
        .map(|(at, _)| at)
        .collect::<Vec<_>>()[..]
    {
        [] => {}
        [at] => return Ok((at, at + old.len())),
        ref many => return Err(SandboxError::Ambiguous(many.len())),
    }
    let (dense, offsets) = strip_whitespace(text);
    let needle = strip_whitespace(old).0;
    if needle.is_empty() {
        return Err(SandboxError::PatternNotFound);
    }
    let hits: Vec<usize> = dense.match_indices(&needle).map(|(at, _)| at).collect();
    match hits[..] {
        [] => Err(SandboxError::PatternNotFound),
        [at] => {
            let start = offsets[at];
            let last = offsets[at + needle.len() - 1];
            Ok((start, last + char_len_at(text, last)))
        }
        ref many => Err(SandboxError::Ambiguous(many.len())),
    }
}

/// `bytes` (a file's content) with `old` replaced by `new`: the text an `edit`
/// writes, or why it cannot.
pub(crate) fn plan_edit(bytes: Vec<u8>, old: &str, new: &str) -> SandboxResult<String> {
    let text = String::from_utf8(bytes)?;
    let (start, end) = locate_unique(&text, old)?;
    let mut new_text = String::with_capacity(text.len() + new.len());
    new_text.push_str(&text[..start]);
    new_text.push_str(new);
    new_text.push_str(&text[end..]);
    Ok(new_text)
}

/// `text` without any whitespace, plus, for every byte of the result, the
/// byte offset in `text` of the character it came from.
fn strip_whitespace(text: &str) -> (String, Vec<usize>) {
    let mut dense = String::with_capacity(text.len());
    let mut offsets = Vec::with_capacity(text.len());
    for (at, ch) in text.char_indices() {
        if !ch.is_whitespace() {
            dense.push(ch);
            for _ in 0..ch.len_utf8() {
                offsets.push(at);
            }
        }
    }
    (dense, offsets)
}

fn char_len_at(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(1, char::len_utf8)
}

pub(crate) type SandboxResult<T> = Result<T, SandboxError>;

impl Inner {
    /// Apply the workspace-relative resolution rule: absolute paths
    /// stay absolute, relative paths join against `workspace[0]`.
    /// Lexical `..` / `.` normalization in both cases.
    /// `~` and `~/…` are the home folder, as the permission gate reads them
    /// (`workspace_fs::tool_path`).
    pub(crate) fn resolve(&self, path: &Path) -> PathBuf {
        capabilities_core::workspace_fs::tool_path(
            &self.workspace[0],
            capabilities_core::guard_paths::tool_home().as_deref(),
            path,
        )
    }

    /// Read a file (at most `max_bytes`; larger files come back as
    /// [`ReadOutput::TooLarge`] without being read) or list a directory. The
    /// path may be outside the workspace: the permission gate decided the call
    /// before it ran, as it decides a `bash` line that reads the same file.
    pub(crate) async fn read(&self, path: &Path, max_bytes: u64) -> SandboxResult<ReadOutput> {
        let p = self.resolve(path);
        let resolved =
            capabilities_core::workspace_fs::resolve_existing_anywhere(&self.workspace, Some(&p))
                .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    SandboxError::NotFound
                } else {
                    SandboxError::Io(error)
                }
            })?;
        let metadata = capabilities_core::workspace_fs::metadata_nofollow(&resolved.path, "io")?;
        let path = resolved.path;
        tokio::task::spawn_blocking(move || {
            if metadata.is_dir() {
                let options = capabilities_core::workspace_fs::WalkOptions {
                    max_depth: Some(1),
                    standard_filters: false,
                    include_hidden: true,
                    enter_worktrees: true,
                    ..capabilities_core::workspace_fs::WalkOptions::default()
                };
                let mut entries = capabilities_core::workspace_fs::walk_nofollow(&path, &options)?
                    .filter_map(Result::ok)
                    .filter(|entry| !entry.relative.as_os_str().is_empty())
                    .map(|entry| {
                        let name = entry
                            .path
                            .file_name()
                            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                        if entry.kind == capabilities_core::workspace_fs::WalkEntryKind::Directory {
                            format!("{name}/")
                        } else {
                            name
                        }
                    })
                    .collect::<Vec<_>>();
                entries.sort();
                Ok(ReadOutput::Dir(entries))
            } else if metadata.is_file() {
                use std::io::Read as _;
                // Size first, then a bounded read: the file may grow between
                // the two, so the read takes one byte past the limit and
                // treats overshoot the same as an oversized size.
                if metadata.len() > max_bytes {
                    return Ok(ReadOutput::TooLarge(metadata.len()));
                }
                let file = capabilities_core::workspace_fs::open_nofollow(
                    &path, true, false, false, false,
                )?;
                let mut bytes = Vec::new();
                file.take(max_bytes.saturating_add(1))
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > max_bytes {
                    return Ok(ReadOutput::TooLarge(bytes.len() as u64));
                }
                Ok(ReadOutput::File(bytes))
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "workspace target is neither a regular file nor a directory",
                ))
            }
        })
        .await
        .map_err(|error| SandboxError::Io(std::io::Error::other(error.to_string())))?
        .map_err(SandboxError::Io)
    }

    /// Whether an existing directory the shell reported as its cwd lies under
    /// one of the workspace roots. Both sides are compared in canonical form:
    /// the shell reports the real path (`/private/var/...` for a macOS temp
    /// dir), which a lexical check against a non-canonical root would miss.
    fn contains_dir(&self, dir: &Path) -> bool {
        let Ok(canonical) = dir.canonicalize() else {
            return false;
        };
        let roots: Vec<PathBuf> = self
            .workspace
            .iter()
            .filter_map(|root| root.canonicalize().ok())
            .collect();
        capabilities_core::workspace_fs::workspace_root_for(&roots, &canonical).is_ok()
    }

    /// Write `content` to `path`, creating the folders that are missing. The
    /// path may be outside the workspace, as for [`Self::read`].
    pub(crate) async fn write(&self, path: &Path, content: &[u8]) -> SandboxResult<()> {
        let p = self.resolve(path);
        let resolved =
            capabilities_core::workspace_fs::resolve_candidate_anywhere(&self.workspace, &p)?;
        let relative = resolved.path.strip_prefix(&resolved.root).map_err(|_| {
            SandboxError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "workspace target has no containing root",
            ))
        })?;
        let root = resolved.root;
        let relative = relative.to_path_buf();
        let content = content.to_vec();
        tokio::task::spawn_blocking(move || {
            capabilities_core::workspace_fs::write_workspace_file_atomic_nofollow(
                &root, &relative, &content, "io",
            )
        })
        .await
        .map_err(|error| SandboxError::Io(std::io::Error::other(error.to_string())))??;
        Ok(())
    }

    /// Remove the file at `path`. No tool offers this: the working set's
    /// revert of a file the session created is its one caller.
    pub(crate) async fn remove(&self, path: &Path) -> SandboxResult<()> {
        let p = self.resolve(path);
        let resolved =
            capabilities_core::workspace_fs::resolve_existing_anywhere(&self.workspace, Some(&p))
                .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    SandboxError::NotFound
                } else {
                    SandboxError::Io(error)
                }
            })?;
        let relative = resolved.path.strip_prefix(&resolved.root).map_err(|_| {
            SandboxError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "workspace target has no containing root",
            ))
        })?;
        let root = resolved.root;
        let relative = relative.to_path_buf();
        tokio::task::spawn_blocking(move || {
            capabilities_core::workspace_fs::remove_workspace_file_nofollow(&root, &relative, "io")
        })
        .await
        .map_err(|error| SandboxError::Io(std::io::Error::other(error.to_string())))??;
        Ok(())
    }

    pub(crate) async fn bash(
        &self,
        ctx: &CapabilityContext,
        command: &str,
        timeout: Duration,
    ) -> SandboxResult<BashOutput> {
        let shell = capabilities_core::shell_program();
        let bash_cwd = capabilities_core::shell_cwd(ctx, &self.workspace[0]);
        let cwd = bash_cwd
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();

        let wrapped = wrap_script(command, ShellFlavor::of(&shell));

        // With the sandbox on, the child is the launcher (`crate::sandbox`):
        // it applies the plan, then becomes `<shell> -c …`, so everything
        // below (the pipes, the timeout) is the shell's as before. Windows has
        // no sandbox and runs the shell itself, whatever the settings say.
        // A grant is for this run alone: taken before anything else, so one
        // never waits for a later call (an early refusal, the sandbox off).
        let granted = capabilities_core::sandbox::take_grants(ctx, command);
        let settings = self.sandbox();
        let sandboxed = settings.enabled && crate::sandbox::PLATFORM_HAS_SANDBOX;
        let mut nonce = None;
        let mut grant_notes: Vec<String> = Vec::new();
        let mut cmd = if sandboxed {
            if let Some(reason) = crate::sandbox::blocked() {
                return Err(SandboxError::SandboxUnavailable(reason));
            }
            let Some(launcher) = crate::sandbox::program() else {
                return Err(SandboxError::SandboxUnavailable(
                    "this program has no sandbox launcher".to_string(),
                ));
            };
            let input = crate::sandbox::PlanInput::current(&self.workspace, &settings);
            let mut plan = crate::sandbox::Plan::new(
                shell.clone(),
                vec!["-c".to_string(), wrapped.clone()],
                &input,
            );
            // What the user approved for this call, this run may write.
            let homes: Vec<PathBuf> = [input.home.clone(), input.account_home.clone()]
                .into_iter()
                .flatten()
                .collect();
            grant_notes = plan.grant(&granted, &homes, Some(&launcher));
            if let Some(reason) = plan.refusal(input.home.as_deref(), &launcher) {
                return Err(SandboxError::SandboxUnavailable(reason));
            }
            let mut cmd = tokio::process::Command::new(launcher);
            crate::sandbox::launch(&mut cmd, &plan).map_err(SandboxError::SandboxUnavailable)?;
            nonce = Some(plan.nonce);
            cmd
        } else {
            let mut cmd = tokio::process::Command::new(&shell);
            cmd.arg("-c").arg(&wrapped);
            cmd
        };
        cmd.current_dir(&cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // If this future is dropped (e.g. the whole turn is cancelled),
            // reap the shell instead of orphaning it.
            .kill_on_drop(true);
        // The child inherits lulu's environment for PATH, HOME, locale and
        // the like — but not the provider/search credentials, which a
        // model-written `env` or `printenv` would otherwise read straight
        // back into the transcript.
        self.scrub_secrets(&mut cmd);
        if sandboxed && settings.secrets {
            for (name, _) in std::env::vars_os() {
                if name
                    .to_str()
                    .is_some_and(crate::sandbox::is_secret_variable)
                {
                    cmd.env_remove(&name);
                }
            }
        }
        // Put the shell in its own process group so a timeout can signal the
        // entire tree — backgrounded children included — not just the shell.
        // The launcher makes its own (`setsid`, which a group leader may not
        // call), whose group is its pid all the same.
        if !sandboxed {
            own_process_group(&mut cmd);
        }

        let mut child = cmd.spawn().map_err(SandboxError::Io)?;
        let process_group_id = process_group_id(&child);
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

        // Drain both pipes while waiting for the child. Waiting for EOF first
        // can deadlock when a process is blocked on a full pipe. `wait` only
        // borrows the child, so dropping this future at the timeout boundary
        // releases the borrow and leaves the handle available for cleanup.
        // Boxing keeps the two 8 KiB read buffers out of `bash()`'s main
        // future, so callers do not pay that stack cost while doing other work.
        // A call run by the run loop also reports the lines as they come
        // (`ToolProgress`); the result below stays the one record of them.
        let reporting = ctx.tool_progress.clone().map(progress::Reporting::new);
        let mut out_lines = reporting.as_ref().map(progress::Reporting::lines);
        let mut err_lines = reporting.as_ref().map(progress::Reporting::lines);
        let wait = child.wait();
        let run = Box::pin(async move {
            let (status, stdout, stderr) = tokio::join!(
                wait,
                read_capped_each(stdout_pipe, MAX_STREAM_BYTES, |bytes| {
                    if let Some(lines) = &mut out_lines {
                        lines.push(bytes);
                    }
                }),
                read_capped_each(stderr_pipe, MAX_STREAM_BYTES, |bytes| {
                    if let Some(lines) = &mut err_lines {
                        lines.push(bytes);
                    }
                }),
            );
            for lines in [&mut out_lines, &mut err_lines].into_iter().flatten() {
                lines.finish();
            }
            status.map(|status| (status, stdout, stderr))
        });

        let (status, stdout_bytes, stderr_bytes) = match tokio::time::timeout(timeout, run).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                terminate_and_reap(&mut child, process_group_id).await;
                return Err(SandboxError::Io(error));
            }
            Err(_) => {
                // Kill the whole group first so background children holding a
                // pipe cannot survive their shell. Keep the direct child
                // handle outside the timed future, then explicitly kill and
                // reap it instead of relying on drop order.
                terminate_and_reap(&mut child, process_group_id).await;
                return Err(SandboxError::Timeout(timeout));
            }
        };

        let stdout_raw = String::from_utf8_lossy(&stdout_bytes).into_owned();
        let mut stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
        let exit_code = status.code().unwrap_or(-1);
        if let Some(nonce) = &nonce {
            if let Some(reason) = crate::sandbox::launcher_failure(exit_code, &stderr, nonce) {
                return Err(SandboxError::SandboxUnavailable(reason));
            }
        }
        for note in grant_notes {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str("[sandbox] ");
            stderr.push_str(&note);
            stderr.push('\n');
        }

        let mut stdout_lines: Vec<&str> = Vec::new();
        let mut pipe_status = Vec::new();
        for line in stdout_raw.lines() {
            if let Some(new_dir) = line.strip_prefix(CWD_MARKER) {
                // A `cd` that left the workspace is not remembered: the next
                // command starts where the previous one did. Files elsewhere
                // stay reachable by absolute path within that one command,
                // but the shell's home cannot drift outside the roots.
                let new_path = PathBuf::from(new_dir.trim());
                if self.contains_dir(&new_path) {
                    *bash_cwd.lock().unwrap_or_else(PoisonError::into_inner) = new_path;
                }
            } else if let Some(codes) = line.strip_prefix(PIPE_MARKER) {
                pipe_status = codes
                    .split_whitespace()
                    .filter_map(|code| code.parse().ok())
                    .collect();
            } else {
                stdout_lines.push(line);
            }
        }
        let stdout = stdout_lines.join("\n");

        Ok(BashOutput {
            exit_code,
            sandbox: sandboxed.then(|| crate::sandbox::allowed_words(&settings)),
            stdout,
            stderr,
            pipe_status,
        })
    }
}

/// The shell script that runs `command` and then reports where it ended and,
/// for a shell that has them, the exit code of each stage of its last
/// pipeline (`PIPESTATUS` in bash, `pipestatus` in zsh; a plain `sh` has
/// neither, and a reference to one there is an error). The two lines are
/// written after the command's own output, apart from it, and are never shown;
/// the script still exits with the command's own status.
pub(crate) fn wrap_script(command: &str, flavor: ShellFlavor) -> String {
    // The stage list is copied as an array and printed one word at a time:
    // `"${PIPESTATUS[*]}"` joins with the first character of `IFS`, which a
    // command may have set to a newline or to nothing, and the trailer would
    // then spill into the output or run its codes together.
    let stages = match flavor {
        ShellFlavor::Bash => Some("${PIPESTATUS[@]}"),
        ShellFlavor::Zsh => Some("${pipestatus[@]}"),
        ShellFlavor::Other => None,
    };
    // One simple command, so `$?` and the stage list are both read before
    // anything else can reset them.
    let (read, print) = match stages {
        Some(stages) => (
            format!("__rc__=$? __ps__=(\"{stages}\")"),
            format!(
                "printf \"\\n{CWD_MARKER}%s\\n{PIPE_MARKER}\" \"$(pwd)\"\nprintf '%s ' \"${{__ps__[@]}}\"\nprintf '\\n'"
            ),
        ),
        None => (
            "__rc__=$?".to_string(),
            format!("printf \"\\n{CWD_MARKER}%s\\n\" \"$(pwd)\""),
        ),
    };
    format!("{command}\n{read}\n{print}\nexit $__rc__")
}

/// Lexical `..` / `.` normalization. Does NOT require the path to
/// exist (no `canonicalize`). Symlinks are NOT followed.
#[cfg(test)]
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    capabilities_core::workspace_fs::normalize_absolute(path)
}

/// Summarize a [`SandboxError`] into a short, stable code for the tool
/// response. Shared by every filesystem/shell adapter.
pub(crate) fn err_summary(e: &SandboxError) -> &'static str {
    match e {
        SandboxError::NotFound => "file not found",
        SandboxError::Ambiguous(_) => "ambiguous match",
        SandboxError::PatternNotFound => "pattern not found",
        SandboxError::Timeout(_) => "timeout",
        SandboxError::SandboxUnavailable(_) => "sandbox unavailable",
        SandboxError::Io(_) => "io error",
        SandboxError::Utf8(_) => "utf-8 decode error",
    }
}

mod progress;

#[cfg(test)]
mod tests;
