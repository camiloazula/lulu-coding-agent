//! Per-session state: one id shares it, clear and remove, and a session's jobs ended.

use super::*;

#[test]
fn one_id_shares_state_and_another_does_not() {
    let states = SessionStates::default();
    states.get("a").set("cap", "key", 1_u32);
    assert_eq!(*states.get("a").get::<u32>("cap", "key").unwrap(), 1);
    assert!(states.get("b").get::<u32>("cap", "key").is_none());
}

#[test]
fn clones_share_the_map_and_clear_empties_it() {
    let states = SessionStates::default();
    let clone = states.clone();
    states.get("a").set("cap", "key", 1_u32);
    assert!(clone.get("a").get::<u32>("cap", "key").is_some());
    clone.clear();
    assert!(states.get("a").get::<u32>("cap", "key").is_none());
}

#[test]
fn remove_drops_one_session_and_keeps_the_others() {
    let states = SessionStates::default();
    states.get("a").set("cap", "key", 1_u32);
    states.get("b").set("cap", "key", 2_u32);
    states.remove("a");
    assert!(states.get("a").get::<u32>("cap", "key").is_none());
    assert_eq!(*states.get("b").get::<u32>("cap", "key").unwrap(), 2);
}

/// A session that ends takes its background job, and what the job
/// started, with it; another session's job runs on.
#[tokio::test]
async fn ending_a_sessions_jobs_kills_its_whole_process_group() {
    use capabilities_core::jobs::{JobBoard, JobOrigin, ShellProcess};
    use capabilities_core::process::{own_process_group, process_group_id};

    let start = |states: &SessionStates, id: &str| {
        let mut command = tokio::process::Command::new("sh");
        command
            .arg("-c")
            .arg("sleep 300 & sleep 300")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        own_process_group(&mut command);
        let child = command.spawn().expect("sh starts");
        let group = process_group_id(&child);
        let run = ShellProcess::spawn(child, group, None);
        JobBoard::of(&states.get(id))
            .register(&run, "sleep 300 & sleep 300", JobOrigin::Explicit, "run-1")
            .expect("no job yet");
        (run, group)
    };
    let states = SessionStates::default();
    let (gone, gone_group) = start(&states, "a");
    let (kept, kept_group) = start(&states, "b");

    states.end_jobs_of("a");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !gone.is_done() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the killed job is over; its group holds:\n{}",
            members_of(gone_group)
        )
    });
    assert!(!kept.is_done());

    states.end_jobs();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !kept.is_done() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the other job is over too; its group holds:\n{}",
            members_of(kept_group)
        )
    });
}

/// The rows `ps` gives for the processes of `group`, under its heading:
/// a live `sleep` (the kill missed it) reads apart from a zombie (`Z`,
/// killed and not reaped). Kept while the cause of this test's timeout on
/// macOS CI is only suspected (a child forked across the kill, which a
/// killed run now kills again; or a zombie member counted as running): a
/// red run says which.
fn members_of(group: Option<i32>) -> String {
    let Some(group) = group else {
        return "(no group)".to_owned();
    };
    let Ok(listed) = std::process::Command::new("ps")
        .args(["-axo", "pid,ppid,pgid,stat,command"])
        .output()
    else {
        return "(ps did not run)".to_owned();
    };
    let group = group.to_string();
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .enumerate()
        .filter(|(row, line)| *row == 0 || line.split_whitespace().nth(2) == Some(&group))
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
}
