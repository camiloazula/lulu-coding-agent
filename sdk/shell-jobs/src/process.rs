//! Bounded child-process output capture, shared by every shell runner (the
//! `bash` tool and the `!cmd` bang shells). A wall-clock timeout alone does
//! not bound memory: a fast, verbose command (`yes`, an uncapped build log)
//! can produce gigabytes inside the timeout window.
//!
//! The shell runners also share what a stopped run must leave behind: nothing.
//! A shell starts other programs, so killing it alone leaves them running;
//! the child goes in a process group of its own ([`own_process_group`]) and
//! the whole group is killed ([`terminate_and_reap`], or by dropping the run
//! in [`output_capped`]).

use std::time::Duration;

use tokio::io::AsyncReadExt;

/// How long to wait for a killed child to be reaped before leaving it to
/// `kill_on_drop`.
const PROCESS_REAP_TIMEOUT: Duration = Duration::from_secs(2);

/// Put `command`'s child in a process group of its own, so a kill can signal
/// the entire tree it starts, backgrounded children included, not just the
/// shell. Unix only: elsewhere there is no process-group kill, so a stopped
/// run only `kill_on_drop`s the shell itself, and its background children
/// survive; no Windows Job Object equivalent is implemented, a known gap.
pub fn own_process_group(command: &mut tokio::process::Command) {
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(not(unix))]
    let _ = command;
}

/// The id of the process group `child` leads, once [`own_process_group`] put
/// it in one of its own (a process leads the group named by its own id).
#[must_use]
pub fn process_group_id(child: &tokio::process::Child) -> Option<i32> {
    child.id().and_then(|id| i32::try_from(id).ok())
}

/// Send `SIGKILL` to every process of the group `process_group_id`.
pub fn kill_process_group(process_group_id: i32) {
    #[cfg(unix)]
    let _ = nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(process_group_id),
        nix::sys::signal::Signal::SIGKILL,
    );
    #[cfg(not(unix))]
    let _ = process_group_id;
}

/// Whether any process of the group `process_group_id` is still running. A
/// process that has exited and is waiting to be reaped is not running: on Linux
/// the group's members are read from `/proc`, since a signal sent to the group
/// reaches a zombie as well. Always `false` where there is no process group.
///
/// A caller that asks again and again keeps a [`GroupWatch`] instead.
#[must_use]
pub fn group_alive(process_group_id: i32) -> bool {
    GroupWatch::new(process_group_id).alive()
}

/// A look at one process group, asked again and again: it remembers the member
/// it found, so that the next look reads that one process's `/proc` entry and
/// scans the whole table only once the member is gone.
#[derive(Debug)]
pub struct GroupWatch {
    group: i32,
    /// A process found in the group, which may have left or died since.
    /// Only Unix looks for one.
    #[cfg(unix)]
    member: Option<i32>,
}

impl GroupWatch {
    #[must_use]
    pub const fn new(group: i32) -> Self {
        Self {
            group,
            #[cfg(unix)]
            member: None,
        }
    }

    /// Whether any process of the group is still running ([`group_alive`]).
    #[must_use]
    pub fn alive(&mut self) -> bool {
        #[cfg(unix)]
        {
            let reached =
                match nix::sys::signal::killpg(nix::unistd::Pid::from_raw(self.group), None) {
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
        #[cfg(not(unix))]
        {
            let _ = self.group;
            false
        }
    }

    /// On Linux, whether a member of the group is not a zombie. Elsewhere the
    /// signal's answer stands (the system reaps what it is left).
    #[cfg(unix)]
    fn has_a_running_member(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        {
            if let Some(pid) = self.member {
                if member_state(pid).is_some_and(|(group, zombie)| group == self.group && !zombie) {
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
                if member_state(pid).is_some_and(|(group, zombie)| group == self.group && !zombie) {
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
    fn member(&self) -> Option<i32> {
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

/// Kill `child`'s whole process group, then the child itself, and reap it.
pub async fn terminate_and_reap(child: &mut tokio::process::Child, process_group_id: Option<i32>) {
    if let Some(process_group_id) = process_group_id {
        kill_process_group(process_group_id);
    }
    // The group signal handles descendants; this is the direct-child fallback
    // and explicit reap. `kill_on_drop` remains a final guard if reaping itself
    // cannot complete within the cleanup bound.
    let _ = child.start_kill();
    let _ = tokio::time::timeout(PROCESS_REAP_TIMEOUT, child.wait()).await;
}

/// Kills a process group when dropped, unless disarmed: a run that is dropped
/// (a cancel, a timeout) must not leave what its shell started behind.
pub struct KillGroupOnDrop(Option<i32>);

impl KillGroupOnDrop {
    /// Guard the group [`process_group_id`] named; `None` guards nothing.
    #[must_use]
    pub const fn new(process_group_id: Option<i32>) -> Self {
        Self(process_group_id)
    }

    /// Leave the group alone when this is dropped.
    pub fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for KillGroupOnDrop {
    fn drop(&mut self) {
        if let Some(process_group_id) = self.0 {
            kill_process_group(process_group_id);
        }
    }
}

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
///
/// The child leads a process group of its own ([`own_process_group`]), and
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
    own_process_group(command);
    let mut child = command.spawn()?;
    let mut group = KillGroupOnDrop(process_group_id(&child));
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        let output = tokio::time::timeout(Duration::from_secs(30), output_capped(&mut command))
            .await
            .expect("a capped read cannot stall on the child")
            .expect("spawns");
        assert_eq!(output.stdout.len(), MAX_STREAM_BYTES);
        assert_eq!(output.stderr, b"err\n");
        assert_eq!(output.status.code(), Some(3));
    }

    /// Dropping a run (a timeout, a cancel) kills what the shell started, not
    /// only the shell: the `sleep` it backgrounded is gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn output_capped_dropped_kills_the_whole_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        let mut command = tokio::process::Command::new("sh");
        command
            .arg("-c")
            .arg(format!("sleep 30 & echo $! > {}; wait", pidfile.display()))
            .kill_on_drop(true);
        let timed_out =
            tokio::time::timeout(Duration::from_millis(500), output_capped(&mut command)).await;
        assert!(timed_out.is_err(), "the run is cut short");
        let pid = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .to_string();
        let runs = |pid: &str| {
            std::process::Command::new("kill")
                .args(["-0", pid])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        for _ in 0..100 {
            if !runs(&pid) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the grandchild {pid} outlived the dropped run");
    }

    /// A group is watched through the one member it was found by, and found
    /// again by a scan once that member is gone.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_group_watch_follows_one_member_and_rescans_when_it_dies() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let mut command = tokio::process::Command::new("sh");
        command
            .arg("-c")
            .arg(format!(
                "sleep 30 & sleep 31 & echo up > {}; wait",
                ready.display()
            ))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        own_process_group(&mut command);
        let mut child = command.spawn().expect("sh starts");
        let group = process_group_id(&child).expect("a group");
        // The shell has started both of its children.
        for _ in 0..200 {
            if ready.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(ready.exists());
        let mut watch = GroupWatch::new(group);
        let mut found = false;
        for _ in 0..100 {
            if watch.alive() {
                found = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(found, "the group runs");
        let first = watch.member().expect("a member is remembered");
        assert!(watch.alive());
        assert_eq!(watch.member(), Some(first), "the same one is looked at");
        // Its death sends the watch to scan again: the group is still alive.
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(first),
            nix::sys::signal::Signal::SIGKILL,
        );
        let mut moved = false;
        for _ in 0..100 {
            if watch.alive() && watch.member() != Some(first) {
                moved = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(moved, "another member of the group was found");
        kill_process_group(group);
        let _ = child.wait().await;
        for _ in 0..100 {
            if !watch.alive() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the group outlived its kill");
    }
}
