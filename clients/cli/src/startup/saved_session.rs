//! The saved session `--session` resumes: its lock, its transcript and the folder it runs in.

use crate::args::Cli;
use crate::shutdown::{hard_exit, run_headless_until_termination};
use crate::{runtime, sanitize};
use anyhow::{anyhow, Result};

/// Open the session `--session` names and move into its folder: the session's
/// id and the notice to show at start (both `None` without the flag), or the
/// exit code of a refusal.
pub(crate) async fn open(
    cli: &Cli,
    memory_capability: &std::sync::Arc<capability_memory::MemoryCapability>,
    termination: &mut runtime::terminal::TerminationSignals,
) -> Result<Result<(Option<String>, Option<String>), std::process::ExitCode>> {
    // What `--session` has to say at start: that the session runs in the folder
    // it was saved in, or that it recorded none.
    let mut resumed_notice = None;
    let loaded_session = if let Some(session_id) = cli.session.as_deref() {
        let memory = memory_capability.session_memory();
        // Its writer lock first: a session open in another lulu window is not
        // resumed here. The bundle shares this memory, so the agent's own
        // open finds the lock held.
        let opened = async {
            memory.hold_session(session_id).await?;
            memory.load_transcript(session_id).await?;
            Ok::<_, agent::capabilities_core::MemoryError>(memory.session_meta(session_id).await)
        };
        let loaded = run_headless_until_termination(opened, termination.recv()).await;
        // The load only validates the session: the agent keeps the id and
        // each turn reads the transcript from session memory.
        match loaded {
            Ok(result) => {
                let meta = result.map_err(|error| {
                    anyhow!(
                        "cannot resume session `{session_id}`: {}",
                        agent::present::memory_failure(&error)
                    )
                })?;
                // A saved session runs in the folder it was saved in, so the
                // process moves there before anything reads the working
                // directory (the project and its config, the tools' workspace
                // and sandbox, the guide files, the welcome), as `--worktree`
                // moves into its worktree.
                match enter_saved_folder(session_id, meta.as_ref()) {
                    Ok(notice) => resumed_notice = notice,
                    Err(refusal) => {
                        eprintln!("lulu: {}", sanitize::sanitize_text(&refusal));
                        return Ok(Err(std::process::ExitCode::from(2)));
                    }
                }
                Some(session_id.to_string())
            }
            Err(signal) => {
                hard_exit(signal.exit_code());
            }
        }
    } else {
        None
    };
    Ok(Ok((loaded_session, resumed_notice)))
}

/// Move the process into the folder the saved session `id` was saved in
/// (`agent::session_folder::start`), and say what to print once at start: that
/// it runs there and not in the folder `lulu` was started in, or that it
/// recorded no folder and runs here. A folder that is gone is refused, in
/// words that name it.
fn enter_saved_folder(
    id: &str,
    meta: Option<&agent::capabilities_core::SessionMeta>,
) -> Result<Option<String>, String> {
    let here = std::env::current_dir().unwrap_or_default();
    let cwd = meta.map_or("", |meta| meta.cwd.as_str());
    let start = agent::session_folder::start(id, cwd, &here).map_err(|error| error.to_string())?;
    if start.folder != here {
        std::env::set_current_dir(&start.folder)
            .map_err(|error| format!("cannot enter {}: {error}", start.folder.display()))?;
    }
    Ok(start.notice)
}
