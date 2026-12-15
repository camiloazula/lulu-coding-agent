//! Tests of deleting, archiving, pinning and listing saved sessions.

use std::path::Path;

use capability_memory::FileMemory;
use model::Message;

use super::*;

#[tokio::test]
async fn a_session_is_deleted_unless_a_turn_of_it_runs_and_each_outcome_has_its_words() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    memory
        .save_transcript(&id, &[Message::user("hi")], "m", "/w")
        .await
        .unwrap();

    let busy = delete(&memory, &id, true).await;
    assert_eq!(busy, SessionChange::Said(present::session_in_use(&id)));
    assert!(memory.session_meta(&id).await.is_some(), "left alone");

    // Another lulu process (another memory on the store) holds it.
    let elsewhere = FileMemory::at(home.path().to_path_buf());
    assert_eq!(
        delete(&elsewhere, &id, false).await,
        SessionChange::Failed(present::session_open_elsewhere().to_string())
    );
    assert!(memory.session_meta(&id).await.is_some(), "left alone");

    let gone = delete(&memory, &id, false).await;
    assert_eq!(
        gone,
        SessionChange::Deleted(format!("Session deleted: {id}"))
    );
    assert!(memory.session_meta(&id).await.is_none());

    let again = delete(&memory, &id, false).await;
    assert_eq!(
        again,
        SessionChange::Said(format!("Session not found: {id}"))
    );
    assert_eq!(again.words(), format!("Session not found: {id}"));

    let bad = delete(&memory, "../escape", false).await;
    assert!(matches!(&bad, SessionChange::Failed(words) if words.starts_with("Delete failed: ")));
}

async fn saved(memory: &FileMemory, first: &str) -> String {
    let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    memory
        .save_transcript(&id, &[Message::user(first)], "m", "/w")
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn a_session_is_archived_and_restored_by_title_unless_a_turn_of_it_runs() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = saved(&memory, "fix the bridge").await;

    let busy = archive(&memory, &id, true, true).await;
    assert_eq!(busy, SessionChange::Said(present::session_in_use(&id)));
    assert!(
        !memory.session_meta(&id).await.unwrap().archived,
        "left alone"
    );

    let put_away = archive(&memory, &id, true, false).await;
    assert_eq!(
        put_away,
        SessionChange::Archived("Archived fix the bridge".into())
    );
    assert_eq!(put_away.words(), "Archived fix the bridge");
    assert!(memory.session_meta(&id).await.unwrap().archived);

    let busy = archive(&memory, &id, false, true).await;
    assert_eq!(busy, SessionChange::Said(present::session_in_use(&id)));
    assert!(
        memory.session_meta(&id).await.unwrap().archived,
        "left alone"
    );

    memory.set_title(&id, "Bridge rewrite").await.unwrap();
    let back = archive(&memory, &id, false, false).await;
    assert_eq!(
        back,
        SessionChange::Restored("Restored Bridge rewrite".into())
    );
    assert!(!memory.session_meta(&id).await.unwrap().archived);
}

#[tokio::test]
async fn archiving_what_is_not_saved_says_so_and_a_failure_says_why() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let again = archive(&memory, "never-saved", true, false).await;
    assert_eq!(
        again,
        SessionChange::Said("Session not found: never-saved".to_string())
    );
    let bad = archive(&memory, "../escape", true, false).await;
    assert!(matches!(
        &bad,
        SessionChange::Said(_) | SessionChange::Failed(_)
    ));
    assert_eq!(
        present::session_archive_failed(false, "disk full"),
        "Restore failed: disk full"
    );
}

#[tokio::test]
async fn the_current_session_is_archived_once_something_is_saved_and_before_that_says_so() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let nothing = SessionChange::Said(present::ARCHIVE_NOTHING_SAVED.to_string());
    assert_eq!(archive_current(&memory, None, false).await, nothing);
    let reserved = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    assert_eq!(
        archive_current(&memory, Some(&reserved), false).await,
        nothing,
        "reserved, never saved"
    );

    let id = saved(&memory, "fix the bridge").await;
    assert_eq!(
        archive_current(&memory, Some(&id), true).await,
        SessionChange::Said(present::session_in_use(&id))
    );
    assert_eq!(
        archive_current(&memory, Some(&id), false).await,
        SessionChange::Archived("Archived fix the bridge".into())
    );
}

#[tokio::test]
async fn opening_an_archived_session_restores_it_and_any_other_says_nothing() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = saved(&memory, "fix the bridge").await;
    assert_eq!(restore_if_archived(&memory, &id).await, None);
    assert_eq!(restore_if_archived(&memory, "never-saved").await, None);

    archive(&memory, &id, true, false).await;
    assert_eq!(
        restore_if_archived(&memory, &id).await,
        Some(SessionChange::Restored("Restored fix the bridge".into()))
    );
    assert!(!memory.session_meta(&id).await.unwrap().archived);
}

#[tokio::test]
async fn a_list_leaves_archived_sessions_out_or_shows_them_alone() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let kept = saved(&memory, "kept").await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let away = saved(&memory, "away").await;
    archive(&memory, &away, true, false).await;

    let ids = |sessions: Vec<SessionMeta>| -> Vec<String> {
        sessions.into_iter().map(|meta| meta.id).collect()
    };
    assert_eq!(ids(listed(&memory, 10, false).await), [kept]);
    assert_eq!(ids(listed(&memory, 10, true).await), [away]);
    assert!(listed(&memory, 0, false).await.is_empty());
}

/// The newest sessions being archived do not use up the list's room: it
/// reaches past them for `limit` that are not, and the archived list is
/// the other way round.
#[tokio::test]
async fn archived_sessions_at_the_top_do_not_eat_the_limit() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let mut ids = Vec::new();
    for n in 0..6 {
        ids.push(saved(&memory, &format!("session {n}")).await);
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    // The newest four are put away; the two oldest are not.
    for id in &ids[2..] {
        archive(&memory, id, true, false).await;
    }
    let ids_of = |sessions: Vec<SessionMeta>| -> Vec<String> {
        sessions.into_iter().map(|meta| meta.id).collect()
    };
    assert_eq!(
        ids_of(listed(&memory, 2, false).await),
        [ids[1].clone(), ids[0].clone()]
    );
    assert_eq!(ids_of(listed(&memory, 3, true).await).len(), 3);
    assert_eq!(listed(&memory, 10, true).await.len(), 4);
    assert_eq!(listed(&memory, 10, false).await.len(), 2);
}

#[tokio::test]
async fn a_session_is_pinned_and_unpinned_by_title_in_use_or_not() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = saved(&memory, "fix the bridge").await;

    let pinned = pin(&memory, &id, true).await;
    assert_eq!(
        pinned,
        SessionChange::Pinned("Pinned fix the bridge".into())
    );
    assert_eq!(pinned.words(), "Pinned fix the bridge");
    assert!(memory.session_meta(&id).await.unwrap().pinned.is_some());

    memory.set_title(&id, "Bridge rewrite").await.unwrap();
    let off = pin(&memory, &id, false).await;
    assert_eq!(
        off,
        SessionChange::Unpinned("Unpinned Bridge rewrite".into())
    );
    assert_eq!(memory.session_meta(&id).await.unwrap().pinned, None);

    assert_eq!(
        pin(&memory, "never-saved", true).await,
        SessionChange::Said("Session not found: never-saved".into())
    );
    assert_eq!(
        present::session_pin_failed(false, "disk full"),
        "Unpin failed: disk full"
    );
}

#[tokio::test]
async fn the_current_session_is_pinned_once_something_is_saved_and_before_that_says_so() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let nothing = SessionChange::Said(present::PIN_NOTHING_SAVED.to_string());
    assert_eq!(pin_current(&memory, None, true).await, nothing);
    let reserved = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    assert_eq!(pin_current(&memory, Some(&reserved), true).await, nothing);
    let id = saved(&memory, "fix the bridge").await;
    assert_eq!(
        pin_current(&memory, Some(&id), true).await,
        SessionChange::Pinned("Pinned fix the bridge".into())
    );
}

/// The pinned come first in pin order, however old, and are not listed
/// twice; the archived stay out, and the list keeps its length.
#[tokio::test]
async fn a_list_puts_the_pinned_first_in_pin_order() {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let mut ids = Vec::new();
    for n in 0..5 {
        ids.push(saved(&memory, &format!("session {n}")).await);
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    pin(&memory, &ids[3], true).await;
    pin(&memory, &ids[0], true).await;
    archive(&memory, &ids[4], true, false).await;

    let ids_of = |sessions: Vec<SessionMeta>| -> Vec<String> {
        sessions.into_iter().map(|meta| meta.id).collect()
    };
    assert_eq!(
        ids_of(pinned_first(&memory, 10).await),
        [
            ids[3].clone(),
            ids[0].clone(),
            ids[2].clone(),
            ids[1].clone()
        ]
    );
    assert_eq!(
        ids_of(pinned_first(&memory, 3).await),
        [ids[3].clone(), ids[0].clone(), ids[2].clone()]
    );
    assert_eq!(
        ids_of(pinned_first(&memory, 1).await),
        [ids[3].clone(), ids[0].clone()],
        "every pin is listed"
    );
}

fn meta(id: &str, cwd: &str) -> SessionMeta {
    SessionMeta {
        id: id.to_string(),
        timestamp: "2026-10-17T10:00:00Z".to_string(),
        model: String::new(),
        cwd: cwd.to_string(),
        turns: 1,
        title: None,
        archived: false,
        pinned: None,
    }
}

/// A session in `<workspace>/.lulu/worktrees/<name>` (or a folder in it,
/// even one that is gone) is its workspace's; another workspace's
/// worktree is not, and a folder is its own once both are resolved.
#[test]
fn a_worktrees_session_belongs_to_its_workspace() {
    let here = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let tree = |root: &Path, name: &str| {
        root.join(".lulu/worktrees")
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    assert!(same_directory(&tree(here.path(), "x"), here.path()));
    assert!(same_directory(
        &format!("{}/src", tree(here.path(), "gone0000")),
        here.path()
    ));
    assert!(!same_directory(&tree(here.path(), "x"), elsewhere.path()));
    assert!(same_directory(
        &here.path().join(".").to_string_lossy(),
        here.path()
    ));
    assert!(!same_directory(
        &elsewhere.path().to_string_lossy(),
        here.path()
    ));
}

/// Every session of a workspace is reached with no limit, not the first
/// window's; a limit is honoured, newest first, under the first window
/// too.
#[tokio::test]
async fn a_workspaces_listing_reaches_its_limit_and_no_further() {
    let here = tempfile::tempdir().unwrap();
    let cwd = here.path().to_string_lossy().into_owned();
    let all: Vec<SessionMeta> = (0..130).map(|n| meta(&format!("here-{n}"), &cwd)).collect();
    let list = |n: usize| std::future::ready(all.iter().take(n).cloned().collect());
    let every = workspace_sessions_up_to(list, here.path(), usize::MAX).await;
    assert_eq!(every.len(), 130);
    let some = workspace_sessions_up_to(list, here.path(), 70).await;
    assert_eq!(some.len(), 70);
    assert_eq!(some[0].id, "here-0", "newest first");
    let few = workspace_sessions_up_to(list, here.path(), 10).await;
    assert_eq!(few.len(), 10, "a limit under the first window is honoured");

    // A store with no session of the workspace ends the search.
    let few = [meta("only", "/elsewhere")];
    let none_here = workspace_sessions_up_to(
        |n| std::future::ready(few.iter().take(n).cloned().collect()),
        here.path(),
        FIRST_WINDOW,
    )
    .await;
    assert!(none_here.is_empty());
}

/// The lists of several workspaces from one listing are each what a
/// listing of its own gives, and the store is asked once per window,
/// not once per workspace: the window grows until the workspace that has
/// the fewest recent sessions has its limit or the store has no more.
#[tokio::test]
async fn one_listing_gives_every_workspace_the_list_of_its_own() {
    let folders: Vec<tempfile::TempDir> = (0..6).map(|_| tempfile::tempdir().unwrap()).collect();
    let cwd = |at: usize| folders[at].path().to_string_lossy().into_owned();
    // The first folder is the busiest, the last has old sessions only, a
    // worktree's session is its workspace's, and a folder of no
    // workspace is listed by none.
    let mut all: Vec<SessionMeta> = Vec::new();
    for n in 0..400 {
        let at = [0, 0, 0, 1, 2, 3, 4][n % 7];
        all.push(meta(&format!("s{n}"), &cwd(at)));
    }
    let tree = folders[2].path().join(".lulu/worktrees/ab12cd34");
    all.insert(0, meta("tree", &tree.to_string_lossy()));
    all.insert(0, meta("away", "/elsewhere"));
    all.extend((0..60).map(|n| meta(&format!("old{n}"), &cwd(5))));
    let workspaces: Vec<PathBuf> = folders.iter().map(|dir| dir.path().to_path_buf()).collect();

    for limit in [10, FIRST_WINDOW, 200, usize::MAX] {
        let asked = std::cell::RefCell::new(Vec::new());
        let lists = by_workspace_up_to(
            |n| {
                asked.borrow_mut().push(n);
                std::future::ready(all.iter().take(n).cloned().collect())
            },
            &workspaces,
            limit,
        )
        .await;
        // Each workspace's list is the newest `limit` of the whole store
        // that are its own, as a listing of its own would find them.
        let alone: Vec<Vec<SessionMeta>> = workspaces
            .iter()
            .map(|wanted| {
                all.iter()
                    .filter(|meta| same_directory(&meta.cwd, wanted))
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .collect();
        assert_eq!(lists, alone, "limit {limit}");
        // The last folder's sixty sessions are past the first 400: the
        // window grows to reach them, and once more for a limit they do
        // not fill, to see that the store has no more.
        let expected: &[usize] = match limit {
            10 => &[10, 40, 160, 640],
            FIRST_WINDOW => &[50, 200, 800],
            _ => &[50, 200, 800, 3200],
        };
        assert_eq!(*asked.borrow(), expected, "limit {limit}");
    }
    let lists = by_workspace_up_to(
        |n| std::future::ready(all.iter().take(n).cloned().collect()),
        &workspaces,
        FIRST_WINDOW,
    )
    .await;
    assert!(lists[2].iter().any(|meta| meta.id == "tree"));
    assert!(lists.iter().flatten().all(|meta| meta.id != "away"));
    assert_eq!(lists[5].len(), FIRST_WINDOW);

    let none = by_workspace_up_to(
        |_| -> std::future::Ready<Vec<SessionMeta>> { unreachable!("no workspace, no listing") },
        &[],
        FIRST_WINDOW,
    )
    .await;
    assert!(none.is_empty());
}

/// One workspace's list puts its own pins first, in pin order, then its
/// newest others, its worktrees' sessions with them; another workspace's
/// sessions and pins are not in it, and the archived stay out.
#[tokio::test]
async fn a_workspaces_list_puts_its_own_pins_first_and_holds_its_worktrees() {
    let home = tempfile::tempdir().unwrap();
    let here = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let save = async |cwd: &Path| {
        let id = memory.reserve_session_id(cwd).await.unwrap();
        memory
            .save_transcript(&id, &[Message::user("hi")], "m", &cwd.to_string_lossy())
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        id
    };
    let tree = here.path().join(".lulu/worktrees/ab12cd34");
    let old = save(here.path()).await;
    let pinned = save(here.path()).await;
    let in_tree = save(&tree).await;
    let away = save(elsewhere.path()).await;
    let put_away = save(here.path()).await;
    let newest = save(here.path()).await;
    pin(&memory, &pinned, true).await;
    pin(&memory, &away, true).await;
    archive(&memory, &put_away, true, false).await;

    let ids_of = |sessions: Vec<SessionMeta>| -> Vec<String> {
        sessions.into_iter().map(|meta| meta.id).collect()
    };
    assert_eq!(
        ids_of(pinned_first_in(&memory, here.path(), 10).await),
        [pinned.clone(), newest.clone(), in_tree.clone(), old.clone()]
    );
    assert_eq!(
        ids_of(pinned_first_in(&memory, here.path(), 2).await),
        [pinned.clone(), newest.clone()]
    );
    assert_eq!(
        ids_of(pinned_first_in(&memory, elsewhere.path(), 10).await),
        [away]
    );
}
