//! Running a hook: one command per event, fail-safe on everything.
//!
//! [`run_hook`] spawns the hook's `command` (argv exactly as the manifest lists
//! it, never through a shell) in the plugin's folder, writes one JSON-RPC 2.0
//! request line on stdin, closes it, and reads one response line from stdout,
//! validated by the order of `docs/design/plugins.md` ("The wire"). Every way
//! it can go wrong is a [`Reason`]; a failure is logged once at warn and is
//! never returned as anything the model could read.
//!
//! [`AsyncProcesses`] is the other path, for `async` hooks: started, tracked,
//! never awaited, at most [`MAX_ASYNC`] at once, each killed after
//! [`ASYNC_LIFETIME`].
//!
//! Hooks run in the OS sandbox (`docs/design/sandbox.md`, "Plugins") when
//! [`RunContext::sandbox`] says so: through the io capability's launcher,
//! reading the plugin's folder, writing its data folder, with no network. A
//! sandbox that cannot be applied runs nothing, and the hook fails safe.
//!
//! Each hook process leads a process group of its own, and the whole group is
//! killed when the run ends, however it ends: a program that started another
//! and exited leaves nothing behind, and a child that keeps the output pipe
//! open cannot outlive the timeout.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use capabilities_core::plugin_wire::{DescribeReply, HookPoint, HookRequest};
use capabilities_core::process::{
    own_process_group, process_group_id, terminate_and_reap, KillGroupOnDrop,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use capability_io::sandbox::{is_secret_variable, Launch, ProgramAccess};

use crate::hooks::HookSpec;
pub use crate::hooks::MAX_TIMEOUT;

/// The most characters of a hook's own text (an error's message, a parse
/// error that quotes the reply) a [`Reason`] keeps.
const MAX_DETAIL: usize = 200;
/// The most stdout a hook may write, in bytes. More is `ExtraOutput`: a reply
/// is one line, and a line this long is not a reply.
pub const MAX_STDOUT: usize = 1 << 20;
/// The most `async` processes of one plugin running at once.
pub const MAX_ASYNC: usize = 8;
/// How long an `async` process may run before it is killed.
pub const ASYNC_LIFETIME: Duration = Duration::from_secs(60);
/// The prefix of every variable lulu removes from a hook's environment.
const LULU_PREFIX: &str = "LULU_";

/// Which step of the wire's validation order failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    /// `jsonrpc` is not `"2.0"` (or the line is JSON but not an object).
    #[error("the reply is not JSON-RPC 2.0")]
    NotJsonRpc,
    /// `id` is not the `id` that was sent.
    #[error("the reply's id is not the request's")]
    IdMismatch,
    /// Both `result` and `error`, or neither.
    #[error("the reply must have exactly one of result and error")]
    ResultAndError,
    /// `result.protocol` is not 1. A missing or non-numeric one is `0`.
    #[error("the reply speaks protocol {0}, and lulu speaks 1")]
    Version(u32),
}

/// Why a hook failed. Every one is the hook's fail-safe value, never a reply.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    /// The program could not start: not found, not executable, a command that
    /// leaves the plugin, or a data folder that cannot be made. The detail is
    /// in the debug log.
    #[error("the program could not start")]
    Spawn,
    /// The OS sandbox is on and could not be applied, so the program did
    /// not start (`docs/design/sandbox.md`, "When it cannot be applied").
    #[error("the sandbox could not be applied: {0}")]
    Sandbox(String),
    /// It ran past its timeout and was killed.
    #[error("the hook timed out")]
    Timeout,
    /// It exited non-zero. A program a signal killed is `-1`.
    #[error("the program exited with {0}")]
    Exit(i32),
    /// It wrote no line.
    #[error("the hook wrote no reply")]
    NoReply,
    /// It wrote more than one non-empty line, or more than [`MAX_STDOUT`].
    #[error("the hook wrote more than one line")]
    ExtraOutput,
    /// The line is not JSON (or not UTF-8), or the result is not the hook's
    /// reply type.
    #[error("the reply is not valid: {0}")]
    BadJson(String),
    /// The reply breaks the JSON-RPC contract at one step.
    #[error("{0}")]
    Protocol(ProtocolError),
    /// The hook answered with a JSON-RPC `error`.
    #[error("the hook answered an error ({code}): {message}")]
    RpcError { code: i64, message: String },
}

/// What a hook run came to: its reply, or why it has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<R> {
    Reply(R),
    Failed(Reason),
}

impl<R> Outcome<R> {
    /// The reply, if there is one.
    #[must_use]
    pub fn reply(self) -> Option<R> {
        match self {
            Self::Reply(reply) => Some(reply),
            Self::Failed(_) => None,
        }
    }

    /// The failure, if there is one.
    #[must_use]
    pub fn failure(&self) -> Option<&Reason> {
        match self {
            Self::Reply(_) => None,
            Self::Failed(reason) => Some(reason),
        }
    }
}

/// What every run of one plugin's hooks needs to know.
#[derive(Debug, Clone)]
pub struct RunContext {
    /// The plugin's name.
    pub plugin: String,
    /// The plugin's folder: the working directory and `${PLUGIN_ROOT}`.
    pub dir: PathBuf,
    /// The plugin's data folder, `${PLUGIN_DATA}`: made before the first spawn.
    pub data_dir: PathBuf,
    /// The session's id, for `LULU_SESSION`.
    pub session: String,
    /// The variables the credential store names (`Config::secret_env_vars`),
    /// removed from the environment on top of `config::SECRET_ENV_VARS`.
    pub secret_env: Vec<String>,
    /// The OS sandbox's settings, under which every hook runs
    /// (`docs/design/sandbox.md`, "Plugins"); `None` runs it as it is, on a
    /// host that isolates its programs itself (a test binary, which cannot
    /// be the sandbox's launcher).
    pub sandbox: Option<capabilities_core::sandbox::Settings>,
}

/// The argument list with `${PLUGIN_ROOT}` and `${PLUGIN_DATA}` expanded in
/// every argument after `command[0]` (spec §9.2: never in `command`).
fn expand_args(command: &[String], dir: &Path, data_dir: &Path) -> Vec<String> {
    let root = dir.to_string_lossy();
    let data = data_dir.to_string_lossy();
    command
        .iter()
        .skip(1)
        .map(|arg| {
            arg.replace("${PLUGIN_ROOT}", &root)
                .replace("${PLUGIN_DATA}", &data)
        })
        .collect()
}

/// The names to remove from a hook's environment, out of the `inherited` ones:
/// every `LULU_*`, `config::SECRET_ENV_VARS` and the names `secret_env` adds.
fn scrubbed_names<I>(inherited: I, secret_env: &[String]) -> Vec<OsString>
where
    I: IntoIterator<Item = OsString>,
{
    let mut names: Vec<OsString> = inherited
        .into_iter()
        .filter(|name| {
            name.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with(LULU_PREFIX)
        })
        .collect();
    names.extend(config::SECRET_ENV_VARS.iter().map(OsString::from));
    names.extend(secret_env.iter().map(OsString::from));
    names
}

/// Resolve `command[0]`: a `./`-relative path against the plugin folder, with
/// links followed, refused when it leaves the folder; a bare name as it is.
fn resolve_program(spec: &HookSpec, dir: &Path) -> Result<OsString, String> {
    let program = spec.command.first().ok_or("the command is empty")?;
    if spec.command_outside_root {
        return Err(format!("{program} leaves the plugin folder"));
    }
    let Some(relative) = program.strip_prefix("./") else {
        return Ok(OsString::from(program));
    };
    let root = dir
        .canonicalize()
        .map_err(|error| format!("the plugin folder is unreadable: {error}"))?;
    let path = root.join(relative);
    let resolved = path
        .canonicalize()
        .map_err(|error| format!("{program} cannot be resolved: {error}"))?;
    if !resolved.starts_with(&root) {
        return Err(format!("{program} resolves outside the plugin folder"));
    }
    Ok(resolved.into_os_string())
}

/// A hook process, built and not started.
struct Prepared {
    command: Command,
    line: String,
    /// The launcher that starts it in the sandbox, when one does.
    launch: Option<Launch>,
}

/// Why a hook was not started: the program (the detail goes to the debug
/// log), or the sandbox, which says why at warn.
enum NotStarted {
    Program(String),
    Sandbox(String),
}

impl NotStarted {
    /// Log why, and the hook's fail-safe reason.
    fn reason(self, ctx: &RunContext, method: &str) -> Reason {
        match self {
            Self::Program(why) => {
                tracing::debug!(plugin = %ctx.plugin, hook = %method, "not started: {why}");
                Reason::Spawn
            }
            Self::Sandbox(why) => {
                tracing::warn!(plugin = %ctx.plugin, hook = %method, "not started: the sandbox could not be applied ({why})");
                Reason::Sandbox(bounded(&why))
            }
        }
    }
}

/// Build the command: the data folder made, the program resolved, the
/// arguments expanded, the environment scrubbed and set; in the sandbox, the
/// launcher with the plan, set last.
fn prepare(
    ctx: &RunContext,
    method: &str,
    spec: &HookSpec,
    request: &HookRequest,
) -> Result<Prepared, NotStarted> {
    // Owner-only, as `Plugin::ensure_data_dir` makes it: a plugin may keep
    // its own secrets there.
    secure_storage::ensure_private_dir(&ctx.data_dir)
        .map_err(|error| NotStarted::Program(format!("the data folder cannot be made: {error}")))?;
    let program = resolve_program(spec, &ctx.dir).map_err(NotStarted::Program)?;
    let args = expand_args(&spec.command, &ctx.dir, &ctx.data_dir);
    // A hook reads its plugin's folder, writes its data folder, and has no
    // network: the in-tree hook's power, and nothing a gate needs more of.
    let launch = match &ctx.sandbox {
        Some(settings) => {
            let program = program.to_str().ok_or_else(|| {
                NotStarted::Program(format!("{} is not UTF-8", program.to_string_lossy()))
            })?;
            let access = ProgramAccess {
                reads: vec![ctx.dir.clone()],
                writes: vec![ctx.data_dir.clone()],
                network: false,
                cache: Some(ctx.data_dir.join(".cache")),
            };
            Launch::program(program, &args, &access, settings).map_err(NotStarted::Sandbox)?
        }
        None => None,
    };
    // The launcher takes no arguments: its plan names the hook's.
    let mut command = if let Some(launch) = &launch {
        Command::new(launch.launcher())
    } else {
        let mut command = Command::new(program);
        command.args(args);
        command
    };
    command
        .current_dir(&ctx.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // The launcher leads a session of its own (`setsid`, which a group
    // leader may not call), whose group is its pid all the same.
    if launch.is_none() {
        own_process_group(&mut command);
    }
    for name in scrubbed_names(std::env::vars_os().map(|(name, _)| name), &ctx.secret_env) {
        command.env_remove(name);
    }
    if ctx
        .sandbox
        .as_ref()
        .is_some_and(|settings| settings.secrets)
        && launch.is_some()
    {
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(is_secret_variable) {
                command.env_remove(&name);
            }
        }
    }
    command
        .env("LULU_PLUGIN", &ctx.plugin)
        .env("LULU_SESSION", &ctx.session)
        .env("LULU_HOOK", method)
        .env("PLUGIN_ROOT", &ctx.dir)
        .env("PLUGIN_DATA", &ctx.data_dir);
    if let Some(launch) = &launch {
        launch.arm(&mut command);
    }
    let mut line = request.to_line();
    line.push('\n');
    Ok(Prepared {
        command,
        line,
        launch,
    })
}

/// Read what `reader` holds into the debug log, a chunk at a time so one
/// endless line cannot grow without bound. Ends when the pipe closes. The
/// launcher's refusal of `launch`'s plan, marked with a nonce the hook never
/// sees, goes to the warn log instead: the hook did not run.
async fn drain_to_log<R: AsyncRead + Unpin>(
    mut reader: R,
    plugin: String,
    hook: String,
    launch: Option<Launch>,
) {
    let mut buffer = [0_u8; 4096];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => {
                let text = String::from_utf8_lossy(&buffer[..read]);
                for line in text.lines().filter(|line| !line.trim().is_empty()) {
                    if let Some(why) = launch.as_ref().and_then(|launch| launch.failure(line)) {
                        tracing::warn!(plugin = %plugin, hook = %hook, "plugin hook not started: the sandbox could not be applied ({why})");
                        continue;
                    }
                    tracing::debug!(plugin = %plugin, hook = %hook, "plugin hook output: {line}");
                }
            }
        }
    }
}

/// What the stdout of a finished program holds, checked in the wire's order
/// from step 1 to step 8.
fn validate<R: DeserializeOwned>(stdout: &[u8]) -> Outcome<R> {
    match check::<R>(stdout) {
        Ok(reply) => Outcome::Reply(reply),
        Err(reason) => Outcome::Failed(reason),
    }
}

fn check<R: DeserializeOwned>(stdout: &[u8]) -> Result<R, Reason> {
    // 1. Exactly one non-empty line.
    if stdout.len() > MAX_STDOUT {
        return Err(Reason::ExtraOutput);
    }
    let text = std::str::from_utf8(stdout)
        .map_err(|error| Reason::BadJson(format!("the output is not UTF-8: {error}")))?;
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let line = lines.next().ok_or(Reason::NoReply)?;
    if lines.next().is_some() {
        return Err(Reason::ExtraOutput);
    }
    // 2. The line is JSON.
    let value: Value = serde_json::from_str(line).map_err(bad_json)?;
    // 3. `jsonrpc` is "2.0".
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(Reason::Protocol(ProtocolError::NotJsonRpc));
    }
    // 4. `id` is the id that was sent.
    if value.get("id").and_then(Value::as_u64) != Some(1) {
        return Err(Reason::Protocol(ProtocolError::IdMismatch));
    }
    // 5. Exactly one of `result` and `error`.
    let (result, error) = (value.get("result"), value.get("error"));
    if result.is_some() == error.is_some() {
        return Err(Reason::Protocol(ProtocolError::ResultAndError));
    }
    // 6. An `error` fails the hook with its code and message.
    if let Some(error) = error {
        return Err(Reason::RpcError {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: bounded(
                &error
                    .get("message")
                    .and_then(Value::as_str)
                    .map_or_else(|| error.to_string(), str::to_owned),
            ),
        });
    }
    let result = result.cloned().unwrap_or(Value::Null);
    // 7. `result.protocol` is 1.
    let version = result.get("protocol").and_then(Value::as_u64).unwrap_or(0);
    if version != 1 {
        return Err(Reason::Protocol(ProtocolError::Version(
            u32::try_from(version).unwrap_or(u32::MAX),
        )));
    }
    // 8. `result` parses into the hook's reply type.
    serde_json::from_value(result).map_err(bad_json)
}

/// A parse error as a [`Reason`]: serde quotes the reply's own text (an
/// unknown variant, say), so it is bounded as an error's message is.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used as `map_err(bad_json)`, which hands the error over by value"
)]
fn bad_json(error: serde_json::Error) -> Reason {
    Reason::BadJson(bounded(&error.to_string()))
}

/// A hook's own text, made fit for a log line or a row: at most
/// [`MAX_DETAIL`] characters, every control character a `?`, so a program
/// can neither flood the log nor write escape codes to a screen.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn bounded(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(MAX_DETAIL)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().nth(MAX_DETAIL).is_some() {
        out.push('…');
    }
    out
}

/// Write `line` and close stdin. A program may exit, or close its stdin,
/// without reading: that shows in its output and its exit code, not here.
async fn feed(mut stdin: ChildStdin, line: String) {
    let _ = stdin.write_all(line.as_bytes()).await;
}

/// Read stdout to its end, at most [`MAX_STDOUT`] bytes.
async fn read_reply<R: AsyncRead + Unpin>(stdout: R) -> Result<Vec<u8>, Reason> {
    let mut output = Vec::new();
    let mut limited = stdout.take(MAX_STDOUT as u64 + 1);
    if limited.read_to_end(&mut output).await.is_err() {
        return Err(Reason::BadJson("stdout could not be read".to_owned()));
    }
    if output.len() > MAX_STDOUT {
        return Err(Reason::ExtraOutput);
    }
    Ok(output)
}

/// Write the request while reading stdout up to the cap, then wait for the
/// exit. The two go together: a large request and a program that writes
/// before it has read all of it would otherwise each wait on the other's
/// full pipe until the timeout.
async fn converse(child: &mut Child, line: String) -> Result<Vec<u8>, Reason> {
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(Reason::Spawn);
    };
    let writing = feed(stdin, line);
    let reading = read_reply(stdout);
    tokio::pin!(writing, reading);
    let output = tokio::select! {
        // The output ended first (or passed the cap): what is left of the
        // request is dropped, and stdin with it.
        output = &mut reading => output,
        () = &mut writing => reading.await,
    }?;
    let status = child.wait().await.map_err(|_| Reason::Exit(-1))?;
    if status.success() {
        Ok(output)
    } else {
        Err(Reason::Exit(status.code().unwrap_or(-1)))
    }
}

/// Start `prepared`, drain its stderr, and run the conversation under
/// `timeout`. When this returns, or is dropped, the child and every process
/// it started are dead, and the child is reaped.
async fn execute<R: DeserializeOwned>(
    ctx: &RunContext,
    method: &str,
    prepared: Prepared,
    timeout: Duration,
) -> Outcome<R> {
    let Prepared {
        mut command,
        line,
        launch,
    } = prepared;
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!(plugin = %ctx.plugin, hook = %method, "spawn failed: {error}");
            return Outcome::Failed(Reason::Spawn);
        }
    };
    let group = process_group_id(&child);
    // A dropped run (a cancelled turn) kills the group too; `kill_on_drop`
    // ends the child itself.
    let mut guard = KillGroupOnDrop::new(group);
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(drain_to_log(
            stderr,
            ctx.plugin.clone(),
            method.to_owned(),
            launch,
        ));
    }
    let result = tokio::time::timeout(timeout, converse(&mut child, line))
        .await
        .unwrap_or(Err(Reason::Timeout));
    // Whatever the run came to, nothing it started outlives it: a timed-out
    // child, a grandchild holding the output open, a program left running in
    // the background. After a clean exit the child is already reaped, so the
    // group is signalled by an id the system could in theory hand out again;
    // it does not while any process of the group lives, and a new group
    // leader would need that very id within these microseconds.
    terminate_and_reap(&mut child, group).await;
    guard.disarm();
    match result {
        Ok(stdout) => validate(&stdout),
        Err(reason) => Outcome::Failed(reason),
    }
}

/// Log a failure once at warn, naming the plugin, the hook and the reason.
fn log_failure<R>(ctx: &RunContext, method: &str, outcome: &Outcome<R>) {
    if let Outcome::Failed(reason) = outcome {
        tracing::warn!(plugin = %ctx.plugin, hook = %method, "plugin hook failed: {reason}");
    }
}

async fn run_request<R: DeserializeOwned>(
    ctx: &RunContext,
    method: &str,
    spec: &HookSpec,
    request: HookRequest,
) -> Outcome<R> {
    let outcome = match prepare(ctx, method, spec, &request) {
        Ok(prepared) => execute(ctx, method, prepared, spec.timeout.min(MAX_TIMEOUT)).await,
        Err(why) => Outcome::Failed(why.reason(ctx, method)),
    };
    log_failure(ctx, method, &outcome);
    outcome
}

/// Run `spec`'s command for `point` with `input` and return its reply, or why
/// it has none. The timeout is `spec.timeout`, at most [`MAX_TIMEOUT`].
pub async fn run_hook<R: DeserializeOwned>(
    ctx: &RunContext,
    point: HookPoint,
    spec: &HookSpec,
    input: impl Serialize,
) -> Outcome<R> {
    let params = match serde_json::to_value(input) {
        Ok(params) => params,
        Err(error) => {
            tracing::warn!(plugin = %ctx.plugin, hook = %point.as_str(), "plugin hook input is not JSON: {error}");
            return Outcome::Failed(Reason::BadJson(error.to_string()));
        }
    };
    run_request(
        ctx,
        point.as_str(),
        spec,
        HookRequest::for_hook(point, params),
    )
    .await
}

/// Ask `spec`'s command `plugin/describe`: which protocol it speaks and which
/// hook points it implements.
pub async fn describe(ctx: &RunContext, spec: &HookSpec) -> Outcome<DescribeReply> {
    run_request(ctx, "plugin/describe", spec, HookRequest::describe()).await
}

/// What starting an `async` hook came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsyncStart {
    /// The process runs in the background.
    Started,
    /// [`MAX_ASYNC`] of this plugin's processes still run: the event was
    /// dropped and logged, not queued.
    Dropped,
    /// It could not be started.
    Failed(Reason),
}

struct Slot {
    kill: oneshot::Sender<()>,
    handle: JoinHandle<()>,
}

/// One plugin's running `async` processes.
#[derive(Default)]
pub struct AsyncProcesses {
    slots: Mutex<Vec<Slot>>,
}

impl AsyncProcesses {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many processes still run.
    #[must_use]
    pub fn running(&self) -> usize {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.retain(|slot| !slot.handle.is_finished());
        slots.len()
    }

    /// Start `spec`'s command for `point` with `input` in the background: the
    /// request is written and stdin closed, both outputs go to the debug log,
    /// and the reply is never read. A ninth process is dropped, and each one
    /// is killed after [`ASYNC_LIFETIME`].
    pub fn start(
        &self,
        ctx: &RunContext,
        point: HookPoint,
        spec: &HookSpec,
        input: impl Serialize,
    ) -> AsyncStart {
        self.start_for(ctx, point, spec, input, ASYNC_LIFETIME)
    }

    /// [`Self::start`] with a `lifetime` of the caller's choosing (a test
    /// that checks the kill need not wait a minute).
    pub fn start_for(
        &self,
        ctx: &RunContext,
        point: HookPoint,
        spec: &HookSpec,
        input: impl Serialize,
        lifetime: Duration,
    ) -> AsyncStart {
        let method = point.as_str();
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.retain(|slot| !slot.handle.is_finished());
        if slots.len() >= MAX_ASYNC {
            tracing::warn!(
                plugin = %ctx.plugin, hook = %method,
                "async hook dropped: {MAX_ASYNC} of this plugin's processes still run"
            );
            return AsyncStart::Dropped;
        }
        let failed = |reason: Reason| {
            tracing::warn!(plugin = %ctx.plugin, hook = %method, "async hook failed: {reason}");
            AsyncStart::Failed(reason)
        };
        let params = match serde_json::to_value(input) {
            Ok(params) => params,
            Err(error) => return failed(Reason::BadJson(error.to_string())),
        };
        let request = HookRequest::for_hook(point, params);
        let prepared = match prepare(ctx, method, spec, &request) {
            Ok(prepared) => prepared,
            Err(why) => return failed(why.reason(ctx, method)),
        };
        let Prepared {
            mut command,
            line,
            launch,
        } = prepared;
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                tracing::debug!(plugin = %ctx.plugin, hook = %method, "spawn failed: {error}");
                return failed(Reason::Spawn);
            }
        };
        // Made before the task, so a task dropped before it ever ran still
        // kills the group.
        let guard = KillGroupOnDrop::new(process_group_id(&child));
        let (kill, killed) = oneshot::channel();
        let (plugin, hook) = (ctx.plugin.clone(), method.to_owned());
        // Stderr is read from the start, where a launcher that refused its
        // plan says why.
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(drain_to_log(stderr, plugin.clone(), hook.clone(), launch));
        }
        let handle = tokio::spawn(async move {
            supervise(child, guard, line, &plugin, &hook, lifetime, killed).await;
        });
        slots.push(Slot { kill, handle });
        AsyncStart::Started
    }

    /// Kill every process still running and wait until each is gone: at
    /// `session_end`, and when the plugin is turned off.
    pub async fn kill_all(&self) {
        let slots = std::mem::take(&mut *self.slots.lock().unwrap_or_else(PoisonError::into_inner));
        for Slot { kill, handle } in slots {
            let _ = kill.send(());
            let _ = handle.await;
        }
    }

    /// Wait until every process still running has exited or outlived its
    /// lifetime, and its group is killed. A caller that stops waiting (a
    /// deadline cancels this future) drops each process's kill switch, which
    /// kills it at once: nothing is left running.
    pub async fn wait_all(&self) {
        let slots = std::mem::take(&mut *self.slots.lock().unwrap_or_else(PoisonError::into_inner));
        for Slot { kill, handle } in slots {
            let _ = handle.await;
            drop(kill);
        }
    }
}

impl Drop for AsyncProcesses {
    fn drop(&mut self) {
        // A dropped task drops its child, and `kill_on_drop` ends it.
        for slot in self
            .slots
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            slot.handle.abort();
        }
    }
}

/// Feed one `async` process its request, log what it writes, and end it when
/// it exits, outlives `lifetime`, or is told to stop. The request is written
/// inside the race, so a program that never reads a large one is still
/// killed on time. However it ends, `group` (the process and all it started)
/// is killed and the process reaped; a dropped task kills the group through
/// `guard`.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
async fn supervise(
    mut child: Child,
    mut guard: KillGroupOnDrop,
    line: String,
    plugin: &str,
    hook: &str,
    lifetime: Duration,
    killed: oneshot::Receiver<()>,
) {
    let group = process_group_id(&child);
    // Stderr was taken by the start, which reads the launcher's refusal.
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(drain_to_log(
            stdout,
            plugin.to_owned(),
            hook.to_owned(),
            None,
        ));
    }
    let stdin = child.stdin.take();
    let run = async {
        if let Some(stdin) = stdin {
            feed(stdin, line).await;
        }
        let _ = child.wait().await;
    };
    tokio::select! {
        () = run => {}
        () = tokio::time::sleep(lifetime) => {
            tracing::warn!(plugin = %plugin, hook = %hook, "async hook killed after {} s", lifetime.as_secs());
        }
        _ = killed => {}
    }
    terminate_and_reap(&mut child, group).await;
    guard.disarm();
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use serde_json::json;

    use super::*;

    #[test]
    fn arguments_expand_after_the_command_only() {
        let command = vec![
            "${PLUGIN_ROOT}/x".to_owned(),
            "--data=${PLUGIN_DATA}/f".to_owned(),
            "${PLUGIN_ROOT}".to_owned(),
        ];
        let args = expand_args(&command, Path::new("/p/root"), Path::new("/p/data"));
        assert_eq!(args, vec!["--data=/p/data/f", "/p/root"]);
    }

    #[test]
    fn the_scrub_names_lulu_variables_provider_keys_and_the_stores_names() {
        let inherited = ["LULU_HOME", "lulu_lower", "PATH", "HOME"].map(OsString::from);
        let names = scrubbed_names(inherited, &["GROQ_KEY".to_owned()]);
        for gone in [
            "LULU_HOME",
            "lulu_lower",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GROQ_KEY",
        ] {
            assert!(names.contains(&OsString::from(gone)), "{gone} stays");
        }
        for stays in ["PATH", "HOME"] {
            assert!(!names.contains(&OsString::from(stays)), "{stays} goes");
        }
    }

    fn line(value: &Value) -> Vec<u8> {
        format!("{value}\n").into_bytes()
    }

    #[test]
    fn the_wire_is_checked_in_the_documented_order() {
        let ok = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1, "x": 5}});
        assert_eq!(validate::<Value>(&line(&ok)).reply().unwrap()["x"], 5);

        let failed = |bytes: &[u8]| validate::<Value>(bytes).failure().cloned().unwrap();
        assert_eq!(failed(b""), Reason::NoReply);
        assert_eq!(failed(b"\n  \n"), Reason::NoReply);
        let two = [line(&ok), line(&ok)].concat();
        assert_eq!(failed(&two), Reason::ExtraOutput);
        assert!(matches!(failed(b"nope\n"), Reason::BadJson(_)));
        assert!(matches!(failed(&[0xff, 0xfe, b'\n']), Reason::BadJson(_)));
        // Step 3 before 4 before 5: each wrong thing is named by its own step.
        let both_wrong = json!({"jsonrpc": "1.0", "id": 2, "result": {}, "error": {}});
        assert_eq!(
            failed(&line(&both_wrong)),
            Reason::Protocol(ProtocolError::NotJsonRpc)
        );
        let id_and_both = json!({"jsonrpc": "2.0", "id": 2, "result": {}, "error": {}});
        assert_eq!(
            failed(&line(&id_and_both)),
            Reason::Protocol(ProtocolError::IdMismatch)
        );
        let both = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 9}, "error": {}});
        assert_eq!(
            failed(&line(&both)),
            Reason::Protocol(ProtocolError::ResultAndError)
        );
        let error_and_bad_result =
            json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 7, "message": "m"}});
        assert_eq!(
            failed(&line(&error_and_bad_result)),
            Reason::RpcError {
                code: 7,
                message: "m".to_owned()
            }
        );
        let v2 = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 2}});
        assert_eq!(
            failed(&line(&v2)),
            Reason::Protocol(ProtocolError::Version(2))
        );
        let none = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
        assert_eq!(
            failed(&line(&none)),
            Reason::Protocol(ProtocolError::Version(0))
        );
        // A line a viewer would call wrapped is still one line.
        assert!(validate::<Value>(&[b"\n".as_slice(), &line(&ok)].concat())
            .reply()
            .is_some());
    }

    #[test]
    fn a_hooks_own_text_is_bounded_and_has_no_control_characters() {
        let long = format!("\u{1b}[2J{}", "m".repeat(5 * MAX_DETAIL));
        let error = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 1, "message": long}});
        let Some(Reason::RpcError { message, .. }) =
            validate::<Value>(&line(&error)).failure().cloned()
        else {
            panic!("an error reply is an RpcError");
        };
        assert!(message.starts_with("?[2J"), "{message}");
        assert_eq!(message.chars().count(), MAX_DETAIL + 1);
        // A parse error quoting the reply is bounded the same way.
        let variant = json!({"jsonrpc": "2.0", "id": 1,
            "result": {"protocol": 1, "action": format!("\u{7}{}", "v".repeat(1000))}});
        let Some(Reason::BadJson(detail)) =
            validate::<capabilities_core::plugin_wire::BeforeTurnReply>(&line(&variant))
                .failure()
                .cloned()
        else {
            panic!("a bad variant is BadJson");
        };
        assert!(detail.chars().count() <= MAX_DETAIL + 1, "{detail}");
        assert!(!detail.chars().any(char::is_control), "{detail}");
    }

    #[test]
    fn a_reply_over_the_cap_is_extra_output() {
        let big = vec![b'a'; MAX_STDOUT + 1];
        assert_eq!(
            validate::<Value>(&big).failure(),
            Some(&Reason::ExtraOutput)
        );
    }
}
