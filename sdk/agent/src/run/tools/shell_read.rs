//! A `bash` line that only reads one file, served by `read` ([`shell_read`]),
//! and where the workspace and the shell's folder are for the guards.

use std::path::{Path, PathBuf};

use capabilities_core::guard_paths::{canonical, tool_home};
use capabilities_core::sandbox::hides;
use capabilities_core::shell_read::{plain_read, MAX_UNRANGED_READ_BYTES};
use capabilities_core::workspace_fs::{resolve_existing, tool_path, ToolSpelling};
use capabilities_core::{ShellScope, ToolIdentity};

use crate::run::api::context::tool_hooks_skip;
use crate::run::open::open_run::OpenRun;
use crate::run::state::Advertised;
use crate::run::{is_gathering_call, Deps, RunnerCore};

/// Whether `read` may serve a plain read of `place`, a path made absolute
/// against the shell's folder: the real file is a regular file that
/// [`resolve_existing`] places inside a root (given in both spellings, since
/// the shell's folder may be spelled as the disk names it, `/private/var/…`
/// for a root `/var/…`), that the sandbox would not hide from a command (the
/// real path and the path as spelled are both judged, so a folder link in the
/// workspace to `.ssh` or `/proc` is no way round), that `read` returns whole
/// without a range, and that is valid UTF-8, which `read` refuses to return
/// otherwise. Blocking: run off the async runtime.
fn servable_by_read(roots: &[PathBuf], place: &Path) -> bool {
    let mut spelled = roots.to_vec();
    for root in roots {
        let real = canonical(root);
        if !spelled.contains(&real) {
            spelled.push(real);
        }
    }
    let Ok(resolved) = resolve_existing(&spelled, Some(place)) else {
        return false;
    };
    let lulu_home = config::StorageDirs::lulu_home().root().to_path_buf();
    let homes = [lulu_home.clone(), canonical(&lulu_home)];
    let homes: Vec<&Path> = homes.iter().map(PathBuf::as_path).collect();
    let real = canonical(&resolved.path);
    if hides(&resolved.path, &homes) || hides(&real, &homes) {
        return false;
    }
    let Ok(file) = std::fs::metadata(&real) else {
        return false;
    };
    if !file.is_file() || file.len() > MAX_UNRANGED_READ_BYTES {
        return false;
    }
    std::fs::read(&real).is_ok_and(|bytes| std::str::from_utf8(&bytes).is_ok())
}

/// A `bash` call that only reads one file, as the `read` call that serves it.
pub(super) struct ShellRead<'a> {
    /// The `read` tool's registered name.
    pub(super) tool: &'a str,
    /// Its arguments.
    pub(super) args: serde_json::Value,
}

/// The registered name of the `read` tool, when the request offered it.
pub(super) fn read_tool<'r, D: Deps>(
    runner: &'r RunnerCore<D>,
    advertised: &Advertised,
) -> Option<&'r str> {
    runner
        .tools
        .iter()
        .map(|tool| tool.def.name.as_str())
        .find(|name| {
            ToolIdentity::parse(name) == Some(ToolIdentity::Read) && advertised.offers(name)
        })
}

/// The `read` that serves a `bash` call that only reads one file
/// ([`plain_read`]), when it can: the call is a foreground `bash` line,
/// the request offered `read` (a plugin may drop it), and no plugin hook
/// that guards `bash` would miss the call as a `read`. The file is a
/// regular file (no link, no folder) that [`resolve_existing`] places
/// inside a workspace root, that the sandbox would not hide (`/proc`, a
/// credential folder), that `read` returns whole, or by range, without
/// asking for a range, and that is valid UTF-8 (`read` refuses any
/// other). Any other line, a file outside the workspace, a link, a file
/// `read` would refuse for its size (it answers with a shell line to run,
/// which this would send back to `read`) and a file the in-process read
/// has no business serving keep running in the sandboxed shell.
pub(super) async fn shell_read<'r, D: Deps>(
    run: &OpenRun<'r, D>,
    name: &str,
    args: &serde_json::Value,
) -> Option<ShellRead<'r>> {
    if ToolIdentity::parse(name) != Some(ToolIdentity::Bash)
        || args.get("background").and_then(serde_json::Value::as_bool) == Some(true)
    {
        return None;
    }
    let read = plain_read(args.get("command")?.as_str()?)?;
    // A request that did offer `read` (a resumed run has no such request,
    // and a plugin may have dropped the tool from the one the deferred
    // calls were made under).
    let runner = run.runner;
    let tool = runner.tools.iter().find(|tool| {
        ToolIdentity::parse(&tool.def.name) == Some(ToolIdentity::Read)
            && run.state.advertised.confirms(&tool.def.name)
    })?;
    // A hook of a plugin on `bash` that `read` does not meet. Asked before
    // anything is looked at on the disk, so a refused reroute reads nothing.
    if tool_hooks_skip(run, name, &tool.def.name).await {
        return None;
    }
    let (roots, cwd) = workspace_place(run);
    let first = roots.first()?;
    let place = tool_path(
        cwd.as_deref().unwrap_or(first),
        tool_home().as_deref(),
        Path::new(&read.path),
    );
    let mut read_args = serde_json::json!({ "path": ToolSpelling::new(first).of(&place) });
    if let Some(start) = read.start_line {
        read_args["start_line"] = start.into();
    }
    if let Some(end) = read.end_line {
        read_args["end_line"] = end.into();
    }
    tool.check_args(&read_args).ok()?;
    // The file work is blocking I/O, off the run loop's thread.
    let roots = roots.clone();
    tokio::task::spawn_blocking(move || servable_by_read(&roots, &place))
        .await
        .ok()
        .filter(|servable| *servable)?;
    Some(ShellRead {
        tool: tool.def.name.as_str(),
        args: read_args,
    })
}

/// Whether the call `name(args)` gathers ([`is_gathering_call`]). For a
/// `bash` line the answer depends on where the workspace is: a file in it
/// is never scratch, however the workspace is placed, so the roots and the
/// shell's folder (the first root before its first command) come from the
/// run's context.
pub(super) fn gathers<D: Deps>(run: &OpenRun<'_, D>, name: &str, args: &serde_json::Value) -> bool {
    if ToolIdentity::parse(name) != Some(ToolIdentity::Bash) {
        return is_gathering_call(name, args, ShellScope::NONE);
    }
    let context = run.hook_ctx();
    let roots: Vec<PathBuf> = context
        .as_ref()
        .map(|context| context.session.workspace_dirs.to_vec())
        .unwrap_or_default();
    let cwd = context
        .as_ref()
        .and_then(capabilities_core::shell_cwd_now)
        .or_else(|| roots.first().cloned());
    is_gathering_call(
        name,
        args,
        ShellScope {
            roots: &roots,
            cwd: cwd.as_deref(),
        },
    )
}

/// The workspace's roots, which make an absolute path and a relative one
/// the same file for the gathering guard, and the folder the shell's next
/// command runs in, where a relative path of a `bash` line starts.
pub(super) fn workspace_place<D: Deps>(run: &OpenRun<'_, D>) -> (Vec<PathBuf>, Option<PathBuf>) {
    run.hook_ctx()
        .map(|context| {
            (
                context.session.workspace_dirs.to_vec(),
                capabilities_core::shell_cwd_now(&context),
            )
        })
        .unwrap_or_default()
}
