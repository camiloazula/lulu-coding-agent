//! The list's rows: the newest six, when each was saved, the top row, one reading of the lists.

use super::*;

/// The fold: the newest six sessions of a workspace and `▸ N more`, which
/// lists the rest, `▾ Show fewer` which does not, and that the choice is not
/// kept: the file has no `show_all` and the next launch folds again.
pub(crate) fn the_list_shows_the_newest_six_and_the_rest_on_request(mut cx: HeadlessAppContext) {
    // The repository has two sessions open or saved and ten more: twelve.
    let memory = memory_with(10);
    let repository = memory.repository.clone();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "all the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[1].saved.len() == 12)
    });
    // The worktree's three, then the newest six of the repository's twelve;
    // nothing past them.
    let titles_drawn = |cx: &mut HeadlessAppContext| {
        let mut drawn = Vec::new();
        for at in 0..30_usize {
            if has(cx, handle, ("session", at)) {
                drawn.push(rig.row(cx, at).0);
            }
        }
        drawn
    };
    let drawn = titles_drawn(&mut cx);
    assert_eq!(drawn.len(), 3 + 6);
    assert_eq!(drawn[3], "Extra 10", "the newest first");
    assert_eq!(label_of(&mut cx, handle, ("fold", 1_usize)), "6 more");
    assert!(!has(&mut cx, handle, ("fold", 0_usize)), "three are few");
    click(&mut cx, handle, ("fold", 1_usize));
    assert_eq!(titles_drawn(&mut cx).len(), 3 + 12);
    assert_eq!(label_of(&mut cx, handle, ("fold", 1_usize)), "Show fewer");
    click(&mut cx, handle, ("fold", 1_usize));
    assert_eq!(titles_drawn(&mut cx).len(), 3 + 6);
    assert_eq!(label_of(&mut cx, handle, ("fold", 1_usize)), "6 more");

    // Open, it is not kept: the file holds the workspaces and neither
    // `show_all` nor `order`, and the next launch folds the list again.
    click(&mut cx, handle, ("fold", 1_usize));
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.workspaces.contains(&repository)
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(
        !text.contains("show_all") && !text.contains("order"),
        "the file keeps neither: {text}"
    );
    let mut again = None;
    let reopened = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &repository, Some("p-2"), None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, state.clone(), window, cx);
                shell.hold_clock_still();
                let rows: Vec<(String, String, String)> = (1..=12)
                    .map(|n| (format!("r-{n}"), format!("Row {n}"), format!("{n}h ago")))
                    .collect();
                let rows: Vec<(&str, &str, &str)> = rows
                    .iter()
                    .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
                    .collect();
                shell.set_saved(&repository, saved(&rows), None);
                shell.adopt(first, repository.clone(), window, cx);
                shell
            });
            again = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, reopened);
    assert!(cx.update(|cx| {
        again
            .unwrap()
            .read(cx)
            .lists()
            .groups()
            .iter()
            .all(|group| !group.show_all)
    }));
    assert!(
        !has(&mut cx, reopened, ("session", 6_usize)),
        "the next launch lists six: the open session and five of the twelve"
    );
    assert_eq!(
        label_of(&mut cx, reopened, ("fold", 1_usize)),
        "7 more",
        "thirteen in all"
    );
}

/// The words of a row come from what the memory capability saved, read by the
/// app's own code: transcripts dated yesterday, three days and three weeks ago
/// say so, in the person's zone, and no day heading is drawn in a folder.
pub(crate) fn the_rows_say_when_the_sessions_were_saved_and_no_heading_is_drawn(
    mut cx: HeadlessAppContext,
) {
    use chrono::Local;
    let memory = memory();
    // Each transcript is dated a whole number of 24 hours before now, so the
    // age it is read at is the same at any hour (a fixed noon was "12h ago"
    // before noon, not "yesterday"). An instant, not a calendar day: the same
    // wall time a day back can fall in a DST gap, where there is none.
    let days_ago = |days: i64| (Local::now() - chrono::TimeDelta::days(days)).to_rfc3339();
    for (id, days) in [("w-2", 1), ("w-1", 3), ("p-1", 21)] {
        // A log is dated by its saves: every record's time goes back.
        let path = memory.sessions.join(format!("{id}.jsonl"));
        let mut dated = String::new();
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
            record["at"] = serde_json::Value::String(days_ago(days));
            dated.push_str(&record.to_string());
            dated.push('\n');
        }
        std::fs::write(&path, dated).unwrap();
    }
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    // The worktree: w-3 open (saved a moment ago), then w-2 yesterday and w-1
    // three days ago; the repository: p-2 (a moment ago), then p-1 three weeks
    // ago. One list each, newest first, whether open or saved.
    assert_eq!(rig.row(&mut cx, 1).1, "yesterday");
    assert_eq!(rig.row(&mut cx, 2).1, "3 days ago");
    assert_eq!(rig.row(&mut cx, 4).1, "21 days ago");
    for at in 0..8_usize {
        assert!(!has(&mut cx, handle, ("span", at)), "no day heading");
    }
}

/// A top row, the strip's or the sidebar's, moves the window only while its
/// press is held: a press let go off the row is forgotten, and a move with no
/// button down never starts a window move (on macOS one holds the pointer's
/// events, so the toggles there neither hover nor click until the next
/// release).
pub(crate) fn a_top_row_moves_the_window_only_while_held(mut cx: HeadlessAppContext) {
    use gpui_kit::{
        point, InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    let send = |cx: &mut HeadlessAppContext, event: gpui_kit::PlatformInput| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    let down = |at| {
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input()
    };
    let up = |at| {
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input()
    };
    let move_to = |at, held: bool| {
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: gpui_kit::Modifiers::default(),
        }
        .to_platform_input()
    };
    let moves =
        |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).top().move_requests());
    let pressed = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).top().pressed());
    render(&mut cx, handle);
    // A spot on each row with nothing on it: past the strip's title and
    // folder, and the far end of the sidebar's, past Back and Forward.
    let strip = bounds_of(&mut cx, handle, "strip");
    let gutter = bounds_of(&mut cx, handle, "gutter");
    let top = bounds_of(&mut cx, handle, "sidebar-top");
    let spots = [
        ("strip", point(gutter.right() + px(6.), strip.center().y)),
        ("sidebar", point(top.right() - px(8.), top.center().y)),
    ];
    for (row, at) in spots {
        let near = at + point(px(3.), px(0.));
        let below = point(at.x, px(400.));

        // (A held press that moves starts a window move: the test window
        // cannot, and panics if asked, so every case here must ask for none.)

        // Pressed, its first move already off the row, let go over the chat:
        // the press is forgotten, and a move back over the row moves nothing.
        send(&mut cx, down(at));
        assert!(pressed(&mut cx), "{row}: pressed");
        send(&mut cx, move_to(below, true));
        send(&mut cx, up(below));
        assert!(
            !pressed(&mut cx),
            "{row}: a release off the row ends the press"
        );
        send(&mut cx, move_to(at, false));
        send(&mut cx, move_to(near, false));

        // A release the window never heard: the next move has no button
        // down, and starts no window move.
        send(&mut cx, down(at));
        send(&mut cx, move_to(near, false));
        assert!(!pressed(&mut cx), "{row}: the stale press is dropped");
        send(&mut cx, up(near));
    }
    assert_eq!(moves(&mut cx), 0, "no window move without a held press");

    // The toggles in both rows still hear the mouse.
    click(&mut cx, handle, "sidebar-toggle");
    assert!(cx.update(|cx| rig.shell.read(cx).dock().is_hidden()));
    click(&mut cx, handle, "show-sidebar");
    assert!(!cx.update(|cx| rig.shell.read(cx).dock().is_hidden()));
    click(&mut cx, handle, "pane-toggle");
    assert!(cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    assert!(!pressed(&mut cx), "a toggle's press is not its row's");
}

/// A memory that lists the sessions it was given, newest first, and counts
/// the reads that make a store bring its index up to date: each listing (by
/// the limit it asked for) and each read of the pins.
struct Counted {
    sessions: Vec<agent::capabilities_core::SessionMeta>,
    listings: std::sync::Mutex<Vec<usize>>,
    pin_reads: std::sync::atomic::AtomicUsize,
}

impl Counted {
    fn counts(&self) -> (Vec<usize>, usize) {
        (
            self.listings.lock().unwrap().clone(),
            self.pin_reads.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

#[async_trait::async_trait]
impl SessionMemory for Counted {
    async fn reserve_session_id(
        &self,
        _cwd: &Path,
    ) -> Result<String, agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn save_transcript(
        &self,
        _session_id: &str,
        _messages: &[agent::model::Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn list_sessions(&self, limit: usize) -> Vec<agent::capabilities_core::SessionMeta> {
        self.listings.lock().unwrap().push(limit);
        self.sessions.iter().take(limit).cloned().collect()
    }

    async fn pinned_sessions(&self) -> Vec<agent::capabilities_core::SessionMeta> {
        self.pin_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.sessions
            .iter()
            .filter(|meta| meta.pinned.is_some())
            .cloned()
            .collect()
    }

    async fn set_title(
        &self,
        _session_id: &str,
        _title: &str,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn set_archived(
        &self,
        _session_id: &str,
        _archived: bool,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn set_pinned(
        &self,
        _session_id: &str,
        _pinned: bool,
    ) -> Result<(), agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::Backend(
            "lists only".into(),
        ))
    }

    async fn load_transcript(
        &self,
        session_id: &str,
    ) -> Result<Vec<agent::model::Message>, agent::capabilities_core::MemoryError> {
        Err(agent::capabilities_core::MemoryError::NotFound(
            session_id.into(),
        ))
    }

    async fn delete_session(
        &self,
        _session_id: &str,
    ) -> Result<bool, agent::capabilities_core::MemoryError> {
        Ok(false)
    }

    fn layout(&self, _session_id: &str) -> Option<agent::capabilities_core::SessionLayout> {
        None
    }
}

/// One reading of the sidebar's lists is one growing listing of the store,
/// however many workspaces it lists: grown until every workspace has its
/// fifty or the store has no more, and one read of the pins. Each read makes
/// the store bring its index up to date with every session's log, so a
/// reading per workspace scanned the sessions folder over and over. Each
/// workspace still gets its own list: its worktrees' sessions, and a pin
/// older than its fifty after them.
pub(crate) fn one_reading_of_the_lists_is_one_listing_whatever_the_folders(
    mut cx: HeadlessAppContext,
) {
    let folders: Vec<PathBuf> = (0..6)
        .map(|n| {
            let dir = crate::golden::scratch().join(format!("one-reading-{n}"));
            std::fs::create_dir_all(&dir).unwrap();
            lulu_app::directory::resolve(&dir)
        })
        .collect();
    let meta = |id: String, cwd: &Path, minutes: i64, pinned: Option<u64>| {
        let at = chrono::DateTime::parse_from_rfc3339("2026-10-17T12:00:00Z").unwrap()
            - chrono::Duration::minutes(minutes);
        agent::capabilities_core::SessionMeta {
            id,
            timestamp: at.to_rfc3339(),
            model: String::new(),
            cwd: cwd.to_string_lossy().into_owned(),
            turns: 1,
            title: None,
            archived: false,
            pinned,
        }
    };
    // The second workspace is the busy one: its sixty newest come first, so
    // the others are found only as the listing grows, and its pin is older
    // than its fifty. The first has a session in a worktree.
    let mut sessions: Vec<_> = (0..60)
        .map(|n| meta(format!("busy-{n}"), &folders[1], n, None))
        .collect();
    sessions.push(meta(
        "tree".to_string(),
        &folders[0].join(".lulu/worktrees/ab12cd34"),
        100,
        None,
    ));
    for (at, folder) in folders.iter().enumerate() {
        sessions.extend((0..2).map(|n| meta(format!("w{at}-{n}"), folder, 200 + n, None)));
    }
    sessions.push(meta("old-pin".to_string(), &folders[1], 900, Some(1)));
    let memory = Arc::new(Counted {
        sessions,
        listings: std::sync::Mutex::new(Vec::new()),
        pin_reads: std::sync::atomic::AtomicUsize::new(0),
    });

    let store = tempfile::tempdir().unwrap();
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let memory_capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        memory_capability,
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &folders[0],
    );
    let env = Env {
        fleet,
        bridge: Bridge::new().unwrap(),
        memory: Arc::clone(&memory) as Arc<dyn SessionMemory>,
        saver,
        state_path: None,
    };
    let mut out = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(Some(env), WindowState::default(), window, cx);
                for folder in &folders {
                    shell.set_saved(folder, Vec::new(), None);
                }
                shell
            });
            out = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let shell = out.unwrap();
    render(&mut cx, handle);
    assert_eq!(memory.counts(), (Vec::new(), 0), "nothing read yet");

    cx.update(|cx| shell.update(cx, Shell::refresh_groups));
    let ids = |cx: &mut HeadlessAppContext| -> Vec<Vec<String>> {
        cx.update(|cx| {
            shell
                .read(cx)
                .lists()
                .groups()
                .iter()
                .map(|group| group.saved.iter().map(|row| row.id.clone()).collect())
                .collect()
        })
    };
    wait_for(&mut cx, handle, "the lists", |cx| {
        ids(cx).iter().all(|listed| !listed.is_empty())
    });
    // The busy workspace's fifty fill the first window; the listing grows to
    // find the others and once more to see the store has no more.
    assert_eq!(memory.counts(), (vec![50, 200, 800], 1));
    let lists = ids(&mut cx);
    assert_eq!(lists[0], ["tree", "w0-0", "w0-1"]);
    assert_eq!(lists[1].len(), 51, "its fifty, then the pin past them");
    assert_eq!(lists[1][0], "busy-0");
    assert_eq!(lists[1][49], "busy-49");
    assert_eq!(lists[1][50], "old-pin");
    for (at, listed) in lists.iter().enumerate().skip(2) {
        assert_eq!(*listed, [format!("w{at}-0"), format!("w{at}-1")]);
    }
}
