//! The editor's session list, and deleting a session with the worktree it ran in.

use super::*;

/// `session/list` leaves archived sessions out, as `/resume list` does.
#[tokio::test]
async fn the_editors_session_list_leaves_archived_sessions_out() {
    let ((kept, _away, listed), _harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let kept = saved_session(harness).await?;
            let away = saved_session(harness).await?;
            agent::sessions::archive(harness.store.as_ref(), &away, true, false).await;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((kept, away, listed))
        },
    )
    .await;
    let ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    assert_eq!(ids, [kept.as_str()]);
}

/// `session/list` puts the pinned sessions first, in pin order, ahead of the
/// newer ones.
#[tokio::test]
async fn the_editors_session_list_puts_pinned_sessions_first() {
    let ((oldest, middle, newest, listed), _harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let oldest = saved_session(harness).await?;
            let middle = saved_session(harness).await?;
            let newest = saved_session(harness).await?;
            agent::sessions::pin(harness.store.as_ref(), &middle, true).await;
            agent::sessions::pin(harness.store.as_ref(), &oldest, true).await;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((oldest, middle, newest, listed))
        },
    )
    .await;
    let ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    assert_eq!(ids, [middle.as_str(), oldest.as_str(), newest.as_str()]);
}

/// A session saved in `cwd`, as the agent saves one.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn saved_in(harness: &Harness, cwd: &Path) -> Result<String> {
    std::fs::create_dir_all(cwd).map_err(|e| util::internal_error(e.to_string()))?;
    let id = harness
        .store
        .reserve_session_id(cwd)
        .await
        .map_err(|e| util::internal_error(e.to_string()))?;
    harness
        .store
        .save_transcript(
            &id,
            &[Message::user("earlier")],
            "openai:alpha",
            &cwd.to_string_lossy(),
        )
        .await
        .map_err(|e| util::internal_error(e.to_string()))?;
    Ok(id)
}

/// `session/list` for the editor's folder holds the sessions that ran in its
/// worktrees (`<folder>/.lulu/worktrees/<name>`), as the app's sidebar does,
/// and leaves another folder's out.
#[tokio::test]
async fn the_editors_session_list_holds_its_worktrees_sessions() {
    let ((in_folder, in_tree, listed), _harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let folder = harness.dir.0.clone();
            let in_folder = saved_in(harness, &folder).await?;
            let in_tree = saved_in(harness, &folder.join(".lulu/worktrees/ab12cd34")).await?;
            saved_in(harness, &folder.join("elsewhere")).await?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(folder))
                .block_task()
                .await?;
            Ok((in_folder, in_tree, listed))
        },
    )
    .await;
    let mut ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    ids.sort_unstable();
    let mut expected = [in_folder.as_str(), in_tree.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);
}

/// `git` in `dir`, as a test of a repository needs it: a committer, no signing.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=T",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// What is different about the worktree a deleted session ran in.
#[derive(Clone, Copy, Default)]
struct Worktree {
    /// A file in it is not committed.
    dirty: bool,
    /// Another saved session ran in it.
    other_session: bool,
    /// An editor thread is open in it.
    thread_in_it: bool,
    /// Its folder is gone.
    folder_gone: bool,
    /// The agent's own workspace folder is it.
    agent_folder_in_it: bool,
    /// The session deleted is the active thread's own conversation, and the
    /// thread is open in the worktree.
    active_session: bool,
    /// Git cannot say what is changed in it: its record is corrupt.
    broken: bool,
}

/// A session deleted by `/resume delete`, and where it ran.
struct Deleted {
    harness: Harness,
    repo: PathBuf,
    folder: PathBuf,
    id: String,
}

impl Deleted {
    fn said(&self) -> String {
        all_agent_text(&self.harness.client.lock().unwrap())
    }

    fn questions(&self) -> Vec<RequestPermissionRequest> {
        self.harness
            .client
            .lock()
            .unwrap()
            .permission_requests
            .clone()
    }

    fn branches(&self) -> String {
        git(&self.repo, &["branch", "--list", "lulu/ab12cd34"])
    }
}

/// `/resume delete` of a session saved in a worktree `ab12cd34` of a real
/// repository, the editor answering with `decision`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn deleted_in_worktree(decision: &'static str, worktree: Worktree) -> Deleted {
    let (found, harness) = run(
        Script::new(),
        decision,
        Some("openai:alpha"),
        async move |cx, harness| {
            let repo = harness.dir.0.join("repo");
            std::fs::create_dir_all(&repo).map_err(|e| util::internal_error(e.to_string()))?;
            git(&repo, &["init", "-q", "-b", "main"]);
            std::fs::write(repo.join("a.txt"), "one\n").unwrap();
            git(&repo, &["add", "a.txt"]);
            git(&repo, &["commit", "-q", "-m", "one"]);
            let made = agent::worktree::add(&repo, "ab12cd34").unwrap();
            let id = if worktree.active_session {
                // The conversation the thread opens on, saved where it ran.
                harness
                    .store
                    .save_transcript(
                        RESERVED_ID,
                        &[Message::user("earlier")],
                        "openai:alpha",
                        &made.folder.to_string_lossy(),
                    )
                    .await
                    .map_err(|e| util::internal_error(e.to_string()))?;
                RESERVED_ID.to_string()
            } else {
                saved_in(harness, &made.folder).await?
            };
            if worktree.other_session {
                saved_in(harness, &made.folder).await?;
            }
            if worktree.dirty {
                std::fs::write(made.folder.join("notes.txt"), "not committed\n").unwrap();
            }
            if worktree.broken {
                std::fs::write(repo.join(".git/worktrees/ab12cd34/HEAD"), "garbage\n").unwrap();
            }
            if worktree.agent_folder_in_it {
                harness.state.set_workspace_dirs(vec![made.folder.clone()]);
            }
            let opened_in = if worktree.thread_in_it || worktree.active_session {
                made.folder.clone()
            } else {
                harness.dir.0.clone()
            };
            let session_id = initialize_and_open(&cx, &opened_in).await?;
            if worktree.folder_gone {
                std::fs::remove_dir_all(&made.folder).unwrap();
            }
            prompt(&cx, &session_id, &format!("/resume delete {id}")).await?;
            Ok((repo, made.folder, id))
        },
    )
    .await;
    let (repo, folder, id) = found;
    Deleted {
        harness,
        repo,
        folder,
        id,
    }
}

/// A session deleted from a clean worktree takes the worktree with it, its
/// branch kept, and says nothing about it: no second question either.
#[tokio::test]
async fn deleting_a_session_removes_its_clean_worktree_without_a_word() {
    let left = deleted_in_worktree("delete", Worktree::default()).await;
    assert!(!left.folder.exists(), "the worktree is gone");
    assert!(!left.branches().is_empty(), "its branch is kept");
    assert_eq!(left.said(), format!("Session deleted: `{}`.", left.id));
    assert_eq!(left.questions().len(), 1, "only the session's question");
}

/// A worktree with a file not committed asks the editor, the file in the
/// question's content: `Remove` takes the worktree and says so; `Keep` and a
/// closed question leave it and its file.
#[tokio::test]
async fn deleting_a_session_asks_before_removing_a_worktree_with_uncommitted_files() {
    let dirty = Worktree {
        dirty: true,
        ..Worktree::default()
    };
    for (decision, removed) in [
        ("delete_then_delete", true),
        ("delete_then_keep", false),
        ("delete_then_cancelled", false),
    ] {
        let left = deleted_in_worktree(decision, dirty).await;
        let questions = left.questions();
        assert_eq!(questions.len(), 2, "{decision}");
        let ask = &questions[1];
        assert_eq!(
            ask.tool_call.fields.title.as_deref(),
            Some(agent::present::worktree_delete_question(&left.id).as_str()),
            "{decision}"
        );
        assert_eq!(
            serde_json::to_value(ask.tool_call.fields.kind).unwrap(),
            json!("delete"),
            "{decision}"
        );
        let detail = serde_json::to_value(&ask.tool_call.fields.content).unwrap();
        assert_eq!(
            detail,
            json!([{
                "type": "content",
                "content": {
                    "type": "text",
                    "text": agent::present::worktree_uncommitted(&["?? notes.txt".to_string()])
                }
            }]),
            "{decision}"
        );
        let options: Vec<(String, String)> = ask
            .options
            .iter()
            .map(|option| (option.option_id.0.to_string(), option.name.clone()))
            .collect();
        assert_eq!(
            options,
            [
                ("delete".to_string(), "Remove".to_string()),
                ("keep".to_string(), "Keep".to_string())
            ],
            "{decision}"
        );
        assert!(!left.branches().is_empty(), "{decision}: the branch stays");
        let session_gone = format!("Session deleted: `{}`.", left.id);
        if removed {
            assert!(!left.folder.exists(), "{decision}");
            assert_eq!(
                left.said(),
                format!(
                    "{session_gone}\n\n{}",
                    agent::present::worktree_removed(Some("lulu/ab12cd34"))
                ),
                "{decision}"
            );
        } else {
            assert!(left.folder.join("notes.txt").is_file(), "{decision}");
            assert_eq!(left.said(), session_gone, "{decision}");
        }
    }
}

/// Another saved session in the worktree keeps it, and it is said.
#[tokio::test]
async fn a_worktree_another_saved_session_works_in_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            dirty: true,
            other_session: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.join("notes.txt").is_file(), "left as it was");
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{}`.\n\n{}",
            left.id,
            agent::present::WORKTREE_IN_USE
        )
    );
    assert_eq!(left.questions().len(), 1, "nothing more is asked");
}

/// A thread the editor opened in the worktree works in it, so it stays: the
/// session deleted is another saved one.
#[tokio::test]
async fn a_worktree_an_open_thread_works_in_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            thread_in_it: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir(), "the thread's folder is not removed");
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{}`.\n\n{}",
            left.id,
            agent::present::WORKTREE_IN_USE
        )
    );
}

/// The agent's own workspace folder in the worktree keeps it.
#[tokio::test]
async fn a_worktree_the_agents_workspace_folder_is_in_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            agent_folder_in_it: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir());
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{}`.\n\n{}",
            left.id,
            agent::present::WORKTREE_IN_USE
        )
    );
}

/// Deleting the active thread's own conversation, run in the worktree the
/// thread is open in: the thread moves to a fresh conversation in the same
/// folder, so the worktree stays; one text says both.
#[tokio::test]
async fn deleting_the_active_threads_conversation_keeps_the_worktree_it_runs_in() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            active_session: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir());
    assert_eq!(left.id, RESERVED_ID);
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{RESERVED_ID}`. This thread continues in a new session: \
             `{NEXT_RESERVED_ID}`.\n\n{}",
            agent::present::WORKTREE_IN_USE
        )
    );
    assert_eq!(left.questions().len(), 1);
}

/// A second question the editor fails to answer is a `Keep`: the session is
/// deleted already, so its text is still said and the worktree stays.
#[tokio::test]
async fn a_failed_worktree_question_keeps_the_worktree_and_the_command_goes_on() {
    let left = deleted_in_worktree(
        "delete_then_error",
        Worktree {
            dirty: true,
            ..Worktree::default()
        },
    )
    .await;
    let questions = left.questions();
    assert_eq!(questions.len(), 2);
    assert!(left.folder.join("notes.txt").is_file());
    assert_eq!(left.said(), format!("Session deleted: `{}`.", left.id));
    // The failed question's entry is settled, not left pending.
    let client = left.harness.client.lock().unwrap();
    let settled = client.updates.iter().rev().find_map(|update| match update {
        SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id == questions[1].tool_call.tool_call_id =>
        {
            update.fields.status
        }
        _ => None,
    });
    assert_eq!(serde_json::to_value(settled).unwrap(), json!("failed"));
}

/// When git cannot say what is changed, the refusal reaches the editor as a
/// command failure after the session's words, and the worktree stays.
#[tokio::test]
async fn a_worktree_git_cannot_read_says_why_it_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            broken: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir());
    let said = left.said();
    let first = format!("Session deleted: `{}`.\n\n", left.id);
    let failure = said.strip_prefix(first.as_str()).unwrap_or(&said);
    assert!(
        failure.starts_with(&format!("{} ", agent::present::glyph::FAILED)),
        "{said}"
    );
    assert!(said.starts_with(&first), "{said}");
}

/// A worktree whose folder is gone has git's record pruned, and nothing fails.
#[tokio::test]
async fn deleting_a_session_whose_worktree_folder_is_gone_prunes_it_quietly() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            folder_gone: true,
            ..Worktree::default()
        },
    )
    .await;
    assert_eq!(left.said(), format!("Session deleted: `{}`.", left.id));
    assert_eq!(left.questions().len(), 1);
    assert_eq!(
        git(&left.repo, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1,
        "git's record of it is pruned"
    );
}

/// A session that ran outside a worktree is deleted as before.
#[tokio::test]
async fn deleting_a_session_outside_a_worktree_says_only_that_it_is_deleted() {
    let ((id, said, asked), _harness) = run(
        Script::new(),
        "delete",
        Some("openai:alpha"),
        async |cx, harness| {
            let id = saved_in(harness, &harness.dir.0.join("plain")).await?;
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, &format!("/resume delete {id}")).await?;
            let client = harness.client.lock().unwrap();
            Ok((
                id,
                all_agent_text(&client),
                client.permission_requests.len(),
            ))
        },
    )
    .await;
    assert_eq!(said, format!("Session deleted: `{id}`."));
    assert_eq!(asked, 1);
}

/// A folder whose sessions are all older than the newest 200 of other
/// folders still lists them: the listing grows until it finds them.
#[tokio::test]
async fn the_editors_session_list_reaches_past_other_folders_newer_sessions() {
    let ((old, listed), _harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let folder = harness.dir.0.clone();
            let old = saved_in(harness, &folder).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
            let busy = folder.join("busy");
            for _ in 0..210 {
                saved_in(harness, &busy).await?;
            }
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(folder))
                .block_task()
                .await?;
            Ok((old, listed))
        },
    )
    .await;
    let ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    assert_eq!(ids, [old.as_str()]);
}
