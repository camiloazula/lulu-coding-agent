//! Capped output: the head kept, chunks shown, a verbose child, and its process group.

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
