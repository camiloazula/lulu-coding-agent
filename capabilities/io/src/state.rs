//! Internal sandbox state + OS operations.
//!
//! `Inner` holds immutable workspace roots plus the actual filesystem/shell
//! methods. Lives behind an `Arc` in `LocalIo` so the tool closures the agent
//! invokes can capture it cheaply. Mutable per-session state, such as bash cwd,
//! is stored on `CapabilityContext::session_state`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use capabilities_core::jobs::{JobBoard, JobInfo, JobOrigin, Output, Phase, Run, Sink};
use capabilities_core::process::{own_process_group, process_group_id};
use capabilities_core::sandbox::Refusal;
use capabilities_core::{CapabilityContext, ShellFlavor, ShellLine};

pub(crate) use capabilities_core::jobs::{CWD_MARKER, PIPE_MARKER};
pub(crate) const STATE_OWNER: &str = "io-local";

/// Largest file `read` returns whole when no line range is given, one number
/// with the run loop's rerouting of a plain `cat` to `read`.
pub(crate) use capabilities_core::shell_read::MAX_UNRANGED_READ_BYTES;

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
    /// How long a call stays on a command, and the hard limit
    /// ([`Timing`]); the setting beside the sandbox's.
    timing: RwLock<Timing>,
}

/// The times a `bash` call keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timing {
    /// The foreground budget: a command still running after it carries on as
    /// the session's job. A `wait` blocks for as long.
    pub(crate) soft: Duration,
    /// The foreground budget of a command the model asked to run in the
    /// background: long enough for a fast command or a failure to start to
    /// come back in the call.
    pub(crate) grace: Duration,
    /// The longest a command that cannot become a job runs.
    pub(crate) hard: Duration,
}

/// The longest a foreground command that cannot become a job runs, in
/// seconds: the user's `!` shell asks for less, and a model's command is
/// killed here when a job already runs.
pub(crate) const HARD_LIMIT_SECS: u64 = 600;

impl Default for Timing {
    fn default() -> Self {
        Self {
            soft: Duration::from_secs(capabilities_core::sandbox::DEFAULT_FOREGROUND_SECS),
            grace: Duration::from_secs(2),
            hard: Duration::from_secs(HARD_LIMIT_SECS),
        }
    }
}

impl Inner {
    pub(crate) fn new(workspace: Vec<PathBuf>) -> Self {
        Self {
            workspace,
            secret_env: RwLock::new(Vec::new()),
            sandbox: RwLock::new(crate::sandbox::Settings::default()),
            host_isolated: std::sync::atomic::AtomicBool::new(false),
            timing: RwLock::new(Timing::default()),
        }
    }

    /// The times a `bash` call keeps to now.
    pub(crate) fn timing(&self) -> Timing {
        *self.timing.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every later `bash` runs to these times.
    #[cfg(test)]
    pub(crate) fn set_timing(&self, timing: Timing) {
        *self.timing.write().unwrap_or_else(PoisonError::into_inner) = timing;
    }

    /// Every later `bash` stays `secs` seconds in the foreground (the
    /// `bash_foreground_secs` setting), the rest of its times as they were.
    pub(crate) fn set_foreground(&self, secs: u64) {
        let mut timing = self.timing.write().unwrap_or_else(PoisonError::into_inner);
        timing.soft = Duration::from_secs(secs);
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
    /// The sandbox is on and could not be applied: the command did not run.
    /// Shown as the reason alone: an error's words can reach the model, and
    /// the fix is the person's.
    #[error("{}", .0.why)]
    SandboxUnavailable(Refusal),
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// Start `command` in the session's shell, in the sandbox where there is
    /// one, and hold it as a [`Run`]: the pipes are read as it goes, and a
    /// call that lets go of the run kills what it started.
    fn spawn_command(&self, ctx: &CapabilityContext, command: &str) -> SandboxResult<Spawned> {
        let shell = capabilities_core::shell_program();
        let bash_cwd = capabilities_core::shell_cwd(ctx, &self.workspace[0]);
        let cwd = bash_cwd
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();

        let wrapped = wrap_script(command, ShellFlavor::of(&shell));

        // With the sandbox on, the child is the launcher (`crate::sandbox`):
        // it applies the plan, then becomes `<shell> -c …`, so everything
        // below (the pipes, the kill) is the shell's as before. Windows has
        // no sandbox and runs the shell itself, whatever the settings say.
        // A grant is for this run alone: taken before anything else, so one
        // never waits for a later call (an early refusal, the sandbox off).
        // The sandbox and the permission are taken here, once: a job that
        // outlives its call runs under what the call was given.
        let granted = capabilities_core::sandbox::take_grants(ctx, command);
        let settings = self.sandbox();
        let sandboxed = settings.enabled && crate::sandbox::PLATFORM_HAS_SANDBOX;
        let mut nonce = None;
        let mut grant_notes: Vec<String> = Vec::new();
        let mut cmd = if sandboxed {
            if let Some(refusal) = crate::sandbox::blocked() {
                return Err(SandboxError::SandboxUnavailable(refusal));
            }
            let Some(launcher) = crate::sandbox::program() else {
                return Err(SandboxError::SandboxUnavailable(Refusal::said(
                    "this program has no sandbox launcher",
                )));
            };
            let input = crate::sandbox::PlanInput::current(&self.workspace, &settings);
            let mut plan =
                crate::sandbox::Plan::new(shell, vec!["-c".to_string(), wrapped], &input);
            // What the user approved for this call, this run may write.
            let homes: Vec<PathBuf> = [input.home.clone(), input.account_home.clone()]
                .into_iter()
                .flatten()
                .collect();
            grant_notes = plan.grant(&granted, &homes, Some(&launcher));
            if let Some(refusal) = plan.refusal(input.home.as_deref(), &launcher) {
                return Err(SandboxError::SandboxUnavailable(refusal));
            }
            let mut cmd = tokio::process::Command::new(launcher);
            crate::sandbox::launch(&mut cmd, &plan)
                .map_err(|reason| SandboxError::SandboxUnavailable(Refusal::said(reason)))?;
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
            // If the run is dropped (the whole turn is cancelled), reap the
            // shell instead of orphaning it; the run kills the rest.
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
        // Put the shell in its own process group so a kill can signal the
        // entire tree — backgrounded children included — not just the shell.
        // The launcher makes its own (`setsid`, which a group leader may not
        // call), whose group is its pid all the same.
        if !sandboxed {
            own_process_group(&mut cmd);
        }

        let child = cmd.spawn().map_err(SandboxError::Io)?;
        let group = process_group_id(&child);
        // A call run by the run loop also reports the lines as they come
        // (`ToolProgress`); the result stays the one record of them.
        let sink = ctx
            .tool_progress
            .clone()
            .map(|progress| Box::new(progress::ProgressSink::new(progress)) as Box<dyn Sink>);
        Ok(Spawned {
            run: Run::spawn(child, group, sink),
            nonce,
            grant_notes,
            sandbox: sandboxed.then(|| crate::sandbox::allowed_words(&settings)),
            bash_cwd,
        })
    }

    /// Run `command`, and say how it ended: to the end, still running as the
    /// session's job, or killed at the hard limit with what it had written.
    ///
    /// A command that is still running when [`Limits::job_after`] passes
    /// carries on as the session's job, if it has none yet; a shell that
    /// exits and leaves something running in its process group hands that over
    /// as the job too. Otherwise the call waits for it, up to
    /// [`Limits::hard`], and then kills the whole process group. Dropping this
    /// future before it returns kills the group of a command that has not
    /// become a job.
    pub(crate) async fn bash_with(
        &self,
        ctx: &CapabilityContext,
        command: &str,
        limits: Limits,
    ) -> SandboxResult<BashEnd> {
        let spawned = self.spawn_command(ctx, command)?;
        let run = spawned.run.clone();
        let board = JobBoard::of(&ctx.session_state);
        // A job already running keeps the command in the foreground.
        let mut beside = None;

        let mut phase = run
            .settled(limits.job_after.map_or(limits.hard, |(after, _)| after))
            .await;
        if phase == Phase::Running {
            if let Some((after, origin)) =
                limits.job_after.filter(|(after, _)| *after < limits.hard)
            {
                match board.register(&run, command, origin, &ctx.run_id) {
                    Ok(job) => {
                        run.detach();
                        self.keep_sandbox_words(ctx, job.id, spawned.sandbox.as_deref());
                        let seen = board.take_unseen_output();
                        let partial = spawned.partial(&seen);
                        return Ok(BashEnd::Running { job, partial });
                    }
                    Err(busy) => {
                        tracing::info!(
                            job = busy.id,
                            after_ms = after.as_millis(),
                            "a command ran past its foreground budget while a job runs"
                        );
                        beside = Some(busy);
                    }
                }
            }
            phase = run.settled(limits.hard.saturating_sub(run.elapsed())).await;
        }
        if let Phase::Left { pipes_open, .. } = phase {
            // The shell has exited and left something running in its group.
            // It is the job only when the line sent it to the background
            // (`cmd &`): what a build tool leaves behind on its own (a Gradle
            // or a dotnet build server, `sccache`) is no job of the model's.
            let backgrounded = ShellLine::parse(command).backgrounds;
            // A job already runs: the one this line started cannot be it.
            let mut refused = false;
            if limits.job_after.is_some() && backgrounded {
                match board.register(&run, command, JobOrigin::Adopted, &ctx.run_id) {
                    Ok(job) => {
                        run.detach();
                        self.keep_sandbox_words(ctx, job.id, spawned.sandbox.as_deref());
                        let seen = board.take_unseen_output();
                        let out =
                            self.finish_output(&spawned, &seen, shell_code(run.phase()), true)?;
                        return Ok(BashEnd::Done {
                            out,
                            left: Left::Job(job),
                            beside,
                        });
                    }
                    Err(busy) => {
                        refused = true;
                        beside = beside.or(Some(busy));
                    }
                }
            }
            if !pipes_open || !backgrounded || refused {
                // The result is what was written so far: what the shell left
                // running is let go, and nothing tracks it (a job already
                // runs, or the line did not send it to the background). A
                // process that holds the pipes and that no job can be would
                // keep the call to the hard limit for nothing.
                run.detach();
                run.release();
                let seen = run.output();
                let out = self.finish_output(&spawned, &seen, shell_code(run.phase()), true)?;
                let left = if backgrounded {
                    Left::Untracked
                } else {
                    Left::Helper
                };
                return Ok(BashEnd::Done { out, left, beside });
            }
            phase = run
                .finished(limits.hard.saturating_sub(run.elapsed()))
                .await;
        }
        if let Phase::Done {
            code,
            killed: false,
        } = phase
        {
            let seen = run.output();
            let out = self.finish_output(&spawned, &seen, code, true)?;
            return Ok(BashEnd::Done {
                out,
                left: Left::Nothing,
                beside,
            });
        }
        // Out of time: kill the whole group, and keep what it wrote.
        let _ = run.kill().await;
        let seen = run.output();
        Ok(BashEnd::TimedOut {
            limit: limits.hard,
            partial: spawned.partial(&seen),
            beside,
        })
    }

    /// What the shell's streams hold, with the wrapper's lines taken out and
    /// the working directory moved to where the shell ended, when the shell
    /// is the call's own (a job that ends later moves nothing).
    fn finish_output(
        &self,
        spawned: &Spawned,
        seen: &Output,
        code: Option<i32>,
        moves_cwd: bool,
    ) -> SandboxResult<BashOutput> {
        let stdout_raw = String::from_utf8_lossy(&seen.stdout).into_owned();
        let mut stderr = String::from_utf8_lossy(&seen.stderr).into_owned();
        let exit_code = code.unwrap_or(-1);
        if let Some(nonce) = &spawned.nonce {
            if let Some(reason) = crate::sandbox::launcher_failure(exit_code, &stderr, nonce) {
                return Err(SandboxError::SandboxUnavailable(Refusal::said(reason)));
            }
        }
        for note in &spawned.grant_notes {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str("[sandbox] ");
            stderr.push_str(note);
            stderr.push('\n');
        }
        let parsed = parse_trailer(&stdout_raw);
        if let (true, Some(new_dir)) = (moves_cwd, parsed.cwd) {
            // A `cd` that left the workspace is not remembered: the next
            // command starts where the previous one did. Files elsewhere
            // stay reachable by absolute path within that one command,
            // but the shell's home cannot drift outside the roots.
            if self.contains_dir(&new_dir) {
                *spawned
                    .bash_cwd
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = new_dir;
            }
        }
        Ok(BashOutput {
            exit_code,
            sandbox: spawned.sandbox.clone(),
            stdout: parsed.stdout,
            stderr,
            pipe_status: parsed.pipe_status,
        })
    }

    /// Remember what the sandbox of job `id` allows, for the result of the
    /// `wait` that sees it end.
    fn keep_sandbox_words(&self, ctx: &CapabilityContext, id: u32, words: Option<&str>) {
        ctx.session_state
            .get_or_insert_with(STATE_OWNER, JOB_SANDBOX_SLOT, JobSandbox::default)
            .set(id, words.map(str::to_string));
    }

    /// A foreground run that is killed at `timeout`: the synchronous form,
    /// for a test of the kill.
    #[cfg(test)]
    pub(crate) async fn bash(
        &self,
        ctx: &CapabilityContext,
        command: &str,
        timeout: Duration,
    ) -> SandboxResult<BashOutput> {
        match self
            .bash_with(
                ctx,
                command,
                Limits {
                    job_after: None,
                    hard: timeout,
                },
            )
            .await?
        {
            BashEnd::Done { out, .. } => Ok(out),
            BashEnd::TimedOut { limit, .. } => Err(SandboxError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("timeout after {limit:?}"),
            ))),
            BashEnd::Running { .. } => unreachable!("no job is made without a budget"),
        }
    }
}

/// The exit code of the shell of a run that is over or has left its group.
fn shell_code(phase: Phase) -> Option<i32> {
    match phase {
        Phase::Left { code, .. } | Phase::Done { code, .. } => code,
        Phase::Running => None,
    }
}

/// A started command and what its end needs.
struct Spawned {
    run: Run,
    nonce: Option<String>,
    grant_notes: Vec<String>,
    /// What the sandbox the command runs in allows; `None` outside one.
    sandbox: Option<String>,
    bash_cwd: Arc<Mutex<PathBuf>>,
}

impl Spawned {
    /// What a command that has not ended has written.
    fn partial(&self, seen: &Output) -> Partial {
        let stdout = String::from_utf8_lossy(&seen.stdout).into_owned();
        let mut stderr = String::from_utf8_lossy(&seen.stderr).into_owned();
        for note in &self.grant_notes {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str("[sandbox] ");
            stderr.push_str(note);
            stderr.push('\n');
        }
        Partial {
            stdout: parse_trailer(&stdout).stdout,
            stderr,
        }
    }
}

/// How long a call stays on a command.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// After this long a command that is still running carries on as the
    /// session's job (and so does one that leaves a process behind), as the
    /// origin says; `None` for a command that is never a job (the user's
    /// own `!` shell).
    pub(crate) job_after: Option<(Duration, JobOrigin)>,
    /// The longest the call waits for a command that is not a job: past it
    /// the whole process group is killed.
    pub(crate) hard: Duration,
}

/// How a started command ended, as far as the call is concerned.
#[derive(Debug)]
pub(crate) enum BashEnd {
    /// The shell exited. `left` says what it left running, and `beside` the
    /// job that kept it in the foreground when it ran past the budget.
    Done {
        out: BashOutput,
        left: Left,
        beside: Option<JobInfo>,
    },
    /// Still running when its foreground budget ended: it carries on as
    /// `job`, and `partial` is what it wrote so far.
    Running { job: JobInfo, partial: Partial },
    /// Killed at the hard limit: `partial` is what it wrote.
    TimedOut {
        limit: Duration,
        partial: Partial,
        beside: Option<JobInfo>,
    },
}

/// What a shell that exited left running in its process group.
#[derive(Debug)]
pub(crate) enum Left {
    Nothing,
    /// It is now the session's job.
    Job(JobInfo),
    /// It runs, and nothing tracks it: the line sent it to the background, and
    /// either a job already runs (`beside` of the end is that job) or the
    /// shell is the user's own, which has no jobs.
    Untracked,
    /// It runs, and nothing tracks it: the line did not send it to the
    /// background, so it is something the command started for itself (a
    /// build server, a cache daemon).
    Helper,
}

/// What a command that has not ended has written, wrapper lines out.
#[derive(Debug)]
pub(crate) struct Partial {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// What the sandbox of each job allowed, by job id: the result of a job that
/// ends after its call says it when the job failed on a permission.
#[derive(Default)]
pub(crate) struct JobSandbox(Mutex<Option<(u32, Option<String>)>>);

pub(crate) const JOB_SANDBOX_SLOT: &str = "bash-job-sandbox";

impl JobSandbox {
    fn set(&self, id: u32, words: Option<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, words));
    }

    pub(crate) fn of(&self, id: u32) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(kept, _)| *kept == id)
            .and_then(|(_, words)| words.clone())
    }
}

/// A command's stdout with the wrapper's two lines taken out, and what they
/// said.
pub(crate) struct Trailer {
    pub(crate) stdout: String,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) pipe_status: Vec<i32>,
}

/// Take the wrapper's working-directory and pipe-status lines out of
/// `stdout`.
pub(crate) fn parse_trailer(stdout: &str) -> Trailer {
    let mut lines: Vec<&str> = Vec::new();
    let mut cwd = None;
    let mut pipe_status = Vec::new();
    for line in stdout.lines() {
        if let Some(dir) = line.strip_prefix(CWD_MARKER) {
            cwd = Some(PathBuf::from(dir.trim()));
        } else if let Some(codes) = line.strip_prefix(PIPE_MARKER) {
            pipe_status = codes
                .split_whitespace()
                .filter_map(|code| code.parse().ok())
                .collect();
        } else {
            lines.push(line);
        }
    }
    Trailer {
        stdout: lines.join("\n"),
        cwd,
        pipe_status,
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn err_summary(e: &SandboxError) -> &'static str {
    match e {
        SandboxError::NotFound => "file not found",
        SandboxError::Ambiguous(_) => "ambiguous match",
        SandboxError::PatternNotFound => "pattern not found",
        SandboxError::SandboxUnavailable(_) => "sandbox unavailable",
        SandboxError::Io(_) => "io error",
        SandboxError::Utf8(_) => "utf-8 decode error",
    }
}

pub(crate) mod progress;

#[cfg(test)]
mod tests;
