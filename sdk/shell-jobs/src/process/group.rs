//! The processes of one command, held together so that a stopped run leaves
//! nothing behind: a shell starts other programs, and killing it alone leaves
//! them running. On Unix they are the process group the shell leads; on
//! Windows the job object it is put in before it runs.

use std::time::Duration;

use tokio::process::{Child, Command};

#[cfg(windows)]
use crate::program_path::CREATE_NO_WINDOW;

/// How long to wait for a killed child to be reaped before leaving it to
/// `kill_on_drop`.
const PROCESS_REAP_TIMEOUT: Duration = Duration::from_secs(2);

/// How often at most a kill signals its group again where a `fork` can
/// outrun the signal ([`ProcessGroup::kill`]), and how far apart.
#[cfg(unix)]
const KILL_AGAIN_TIMES: u32 = 16;
#[cfg(unix)]
const KILL_AGAIN_EVERY: Duration = Duration::from_millis(1);

/// The `CreateProcess` flag that starts a child not yet running. A command has
/// it with [`CREATE_NO_WINDOW`]: with no console of its own, a console Ctrl-C
/// reaches lulu alone.
#[cfg(windows)]
const CREATE_SUSPENDED: u32 = 0x0000_0004;

/// One command's processes. Cheap to clone. Dropping it leaves them running:
/// only [`Self::kill`] ends them.
#[derive(Debug, Clone)]
pub struct ProcessGroup {
    /// The group's id, which is its leader's process id.
    #[cfg(unix)]
    id: i32,
    /// The job; `None` once it was killed, which closed it.
    #[cfg(windows)]
    job: std::sync::Arc<std::sync::Mutex<Option<win32job::Job>>>,
}

impl ProcessGroup {
    #[cfg(unix)]
    fn led_by(child: &Child) -> Option<Self> {
        let id = child.id().and_then(|id| i32::try_from(id).ok())?;
        Some(Self { id })
    }

    /// Put a suspended `child` in a job of its own and let it run. Assigned
    /// before it runs, so that nothing it starts is outside the job.
    #[cfg(windows)]
    fn holding(child: &Child) -> std::io::Result<Self> {
        use std::io::Error;

        let job = win32job::Job::create().map_err(Error::other)?;
        let exited = || Error::other("the child has no process handle");
        let handle = child.raw_handle().ok_or_else(exited)?;
        job.assign_process(handle as isize).map_err(Error::other)?;
        let process =
            process_wrap::tokio::ChildWrapper::process_handle(child).ok_or_else(exited)?;
        process_wrap::tokio::resume_process(process)?;
        Ok(Self {
            job: std::sync::Arc::new(std::sync::Mutex::new(Some(job))),
        })
    }

    /// The group's id.
    #[cfg(unix)]
    #[must_use]
    pub const fn id(&self) -> i32 {
        self.id
    }

    /// End every process of the group. It does not wait for them to go, but on
    /// Unix systems other than Linux it may block for some milliseconds. On
    /// Windows a job that cannot be made to end them is kept, and the failure
    /// logged.
    pub fn kill(&self) {
        #[cfg(unix)]
        {
            // Linux restarts a `fork` that a signal to the group interrupts.
            // macOS does not: the signal misses a child still being made,
            // which joins the group and lives on. So there the group is
            // signalled again for as long as it takes a signal.
            let group = nix::unistd::Pid::from_raw(self.id);
            let mut again = if cfg!(target_os = "linux") {
                0
            } else {
                KILL_AGAIN_TIMES
            };
            while nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL).is_ok()
                && again > 0
            {
                std::thread::sleep(KILL_AGAIN_EVERY);
                again -= 1;
            }
        }
        // Closing a job that says so ends its processes: there is no other
        // handle to it.
        #[cfg(windows)]
        {
            use crate::RecoverPoisonedLock as _;
            let mut slot = self.job.lock().recover_poisoned();
            let closed = drop_once_armed(&mut slot, |job| {
                let mut limits = win32job::ExtendedLimitInfo::new();
                limits.limit_kill_on_job_close();
                job.set_extended_limit_info(&limits)
            });
            if let Err(error) = closed {
                tracing::warn!("a command's processes were not stopped: {error}");
            }
        }
    }
}

/// Close what `slot` holds, by dropping it, only once `arm` has made closing it
/// end what it holds. On a failure it stays in the slot, so that it still
/// counts as running and the next kill tries again.
#[cfg(any(windows, test))]
pub(super) fn drop_once_armed<T, E>(
    slot: &mut Option<T>,
    arm: impl FnOnce(&T) -> Result<(), E>,
) -> Result<(), E> {
    if let Some(held) = slot.as_ref() {
        arm(held)?;
        *slot = None;
    }
    Ok(())
}

/// Spawn `command`'s child in a group of its own, so that a kill reaches the
/// entire tree it starts, backgrounded children included.
///
/// # Errors
///
/// The child could not be started, or on Windows could not be put in its job:
/// it is then killed before it ran.
pub fn spawn_grouped(command: &mut Command) -> std::io::Result<(Child, Option<ProcessGroup>)> {
    #[cfg(unix)]
    {
        command.process_group(0);
        spawn_group_leader(command)
    }
    #[cfg(windows)]
    {
        command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        let mut child = command.spawn()?;
        match ProcessGroup::holding(&child) {
            Ok(group) => Ok((child, Some(group))),
            Err(error) => {
                let _ = child.start_kill();
                Err(error)
            }
        }
    }
}

/// [`spawn_grouped`] for a child that makes itself the leader of its group:
/// the sandbox's launcher calls `setsid`, which a group leader may not.
///
/// # Errors
///
/// As [`spawn_grouped`].
pub fn spawn_group_leader(command: &mut Command) -> std::io::Result<(Child, Option<ProcessGroup>)> {
    #[cfg(unix)]
    {
        let child = command.spawn()?;
        let group = ProcessGroup::led_by(&child);
        Ok((child, group))
    }
    // No sandbox on Windows, so no child that does.
    #[cfg(windows)]
    {
        spawn_grouped(command)
    }
}

/// A look at one group, asked again and again: on Linux it remembers the
/// member it found, so that the next look reads that one process's `/proc`
/// entry and scans the whole table only once the member is gone.
#[derive(Debug)]
pub struct GroupWatch {
    group: ProcessGroup,
    /// A process found in the group, which may have left or died since.
    #[cfg(unix)]
    member: Option<i32>,
}

impl GroupWatch {
    #[must_use]
    pub fn new(group: &ProcessGroup) -> Self {
        Self {
            group: group.clone(),
            #[cfg(unix)]
            member: None,
        }
    }

    /// Whether any process of the group is still running. A process that has
    /// exited and is waiting to be reaped is not running: on Linux the group's
    /// members are read from `/proc`, since a signal sent to the group reaches
    /// a zombie as well. A killed job has none.
    #[must_use]
    pub fn alive(&mut self) -> bool {
        #[cfg(unix)]
        {
            let group = nix::unistd::Pid::from_raw(self.group.id);
            let reached = match nix::sys::signal::killpg(group, None) {
                Ok(()) => true,
                // The group is there, and this process may not signal it.
                Err(nix::errno::Errno::EPERM) => true,
                Err(_) => false,
            };
            if !reached {
                self.member = None;
                return false;
            }
            self.has_a_running_member()
        }
        #[cfg(windows)]
        {
            use crate::RecoverPoisonedLock as _;
            self.group
                .job
                .lock()
                .recover_poisoned()
                .as_ref()
                .is_some_and(|job| {
                    job.query_basic_and_io_accounting_info()
                        .is_ok_and(|info| info.active_processes > 0)
                })
        }
    }

    /// On Linux, whether a member of the group is not a zombie. Elsewhere the
    /// signal's answer stands (the system reaps what it is left).
    #[cfg(unix)]
    fn has_a_running_member(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        {
            let runs_here = |pid| {
                member_state(pid).is_some_and(|(group, zombie)| group == self.group.id && !zombie)
            };
            if let Some(pid) = self.member {
                if runs_here(pid) {
                    return true;
                }
                self.member = None;
            }
            let Ok(entries) = std::fs::read_dir("/proc") else {
                return true;
            };
            for entry in entries.flatten() {
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
                    .and_then(|name| name.parse::<i32>().ok())
                else {
                    continue;
                };
                if runs_here(pid) {
                    self.member = Some(pid);
                    return true;
                }
            }
            false
        }
        #[cfg(not(target_os = "linux"))]
        {
            true
        }
    }

    /// The member the last look found, for a test.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn member(&self) -> Option<i32> {
        self.member
    }
}

/// The process group of process `pid` and whether it is a zombie, from its
/// `/proc` entry; `None` when it is gone or cannot be read.
#[cfg(target_os = "linux")]
fn member_state(pid: i32) -> Option<(i32, bool)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid pgrp …`: `comm` may hold spaces and
    // parentheses, so the fields are read after the last `)`.
    let rest = stat.rsplit_once(')')?.1;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?;
    let _parent = fields.next();
    let group = fields.next()?.parse::<i32>().ok()?;
    Some((group, state == "Z"))
}

/// Kill `child`'s whole group, then the child itself, and reap it.
pub async fn terminate_and_reap(child: &mut Child, group: Option<&ProcessGroup>) {
    if let Some(group) = group {
        group.kill();
    }
    // The group's kill handles descendants; this is the direct-child fallback
    // and explicit reap. `kill_on_drop` remains a final guard if reaping itself
    // cannot complete within the cleanup bound.
    let _ = child.start_kill();
    let _ = tokio::time::timeout(PROCESS_REAP_TIMEOUT, child.wait()).await;
}

/// Kills a group when dropped, unless disarmed: a run that is dropped (a
/// cancel, a timeout) must not leave what its shell started behind.
pub struct KillGroupOnDrop(Option<ProcessGroup>);

impl KillGroupOnDrop {
    /// Guard the group a spawn returned; `None` guards nothing.
    #[must_use]
    pub const fn new(group: Option<ProcessGroup>) -> Self {
        Self(group)
    }

    /// Leave the group alone when this is dropped.
    pub fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for KillGroupOnDrop {
    fn drop(&mut self) {
        if let Some(group) = &self.0 {
            group.kill();
        }
    }
}
