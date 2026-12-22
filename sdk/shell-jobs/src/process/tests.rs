//! Capped output: the head kept, chunks shown, a verbose child, and its process group.

use super::group::drop_once_armed;
use super::*;
use crate::shell_program::shell_program;
use crate::witness::Witness;
use std::time::Duration;

#[tokio::test]
async fn read_capped_keeps_the_head_and_drains_the_rest() {
    let data = vec![b'a'; 20_000];
    let out = read_capped(std::io::Cursor::new(data), 1_000).await;
    assert_eq!(out.len(), 1_000);
    assert!(out.iter().all(|&byte| byte == b'a'));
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

/// `script` run by the shell, as the runners spawn it.
fn shell(script: &str) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(shell_program().expect("a shell"));
    command.arg("-c").arg(script).kill_on_drop(true);
    command
}

#[tokio::test]
async fn output_capped_bounds_a_verbose_child_and_keeps_its_status() {
    // Twice the cap on stdout, a line on stderr, and a non-zero exit: the
    // head of each stream survives, the status is real, and the run ends
    // (the child was not left blocked on a full pipe).
    let mut command = shell(&format!(
        "head -c {} /dev/zero; echo err >&2; exit 3",
        MAX_STREAM_BYTES * 2
    ));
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
#[tokio::test]
async fn output_capped_dropped_kills_the_whole_process_group() {
    let mut witness = Witness::bind().await.expect("a port");
    let mut command = shell(&format!("{}\nsleep 30 & echo >&3; wait", witness.line()));
    tokio::select! {
        output = output_capped(&mut command) => panic!("the run ended: {output:?}"),
        said = witness.said() => said.expect("the sleep is started"),
    }
    witness
        .gone()
        .await
        .expect("nothing outlives the dropped run");
}

/// A group is watched through the one member it was found by, and found
/// again by a scan once that member is gone.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_group_watch_follows_one_member_and_rescans_when_it_dies() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let mut command = shell(&format!(
        "sleep 30 & sleep 31 & echo up > {}; wait",
        ready.display()
    ));
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let (mut child, group) = spawn_grouped(&mut command).expect("the shell starts");
    let group = group.expect("a group");
    // The shell has started both of its children.
    for _ in 0..200 {
        if ready.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ready.exists());
    let mut watch = GroupWatch::new(&group);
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
    group.kill();
    let _ = child.wait().await;
    for _ in 0..100 {
        if !watch.alive() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the group outlived its kill");
}

/// A job closed without being told to end its processes leaves them running
/// and reads as gone.
#[test]
fn what_cannot_be_armed_is_kept() {
    let mut slot = Some("job");

    assert_eq!(
        drop_once_armed(&mut slot, |_| Err("refused")),
        Err("refused")
    );
    assert_eq!(slot, Some("job"));

    assert_eq!(drop_once_armed(&mut slot, |_| Ok::<(), ()>(())), Ok(()));
    assert_eq!(slot, None);
}
