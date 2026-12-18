//! The Empty session and Approval boards, with the sidebar of two workspaces.

use super::*;

// -- the Empty session board ----------------------------------------------------

/// The Empty session board (§9.16, §11): two workspaces in the sidebar, one
/// session running and one waiting in the other; the welcome, the composer in
/// the middle of the column with its tray, the setup row over it and two
/// chips under it; the keys that reach the chips; and the composer at the
/// bottom, the setup row gone, once the first message goes.
pub(crate) fn empty_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    // What the empty session offers is read from the workspace, not set:
    // sessions saved through the memory capability, the last of which has an
    // io record of three files. A justfile is offered nothing for.
    std::fs::write(lulu.join("justfile"), "verify:\n    cargo test\n").unwrap();
    let store = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let memory_capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let memory = memory_capability.session_memory();
    // Oldest first, a second apart, so that the list is in this order.
    for (id, title, cwd) in [
        ("s-3", "Headless screenshot flows", &coco),
        ("s-bridge", "Refactor the bridge", &coco),
        ("s-2", "Long paste as a chip", &lulu),
        ("s-1", "Chips take syn_* colours", &lulu),
        ("s-run", "Shell card says esc skip", &lulu),
    ] {
        save_session(&bridge, &memory, id, title, cwd);
        std::thread::sleep(Duration::from_millis(1100));
    }
    let layout = memory.layout("s-run").expect("a layout");
    let changes = lulu.join(&layout.changes);
    std::fs::create_dir_all(&changes).unwrap();
    // The record counts the files that are on disk, so the board makes them.
    let changed = [
        "clients/cli/src/tui/shell.rs",
        "clients/cli/src/tui/tests.rs",
        "docs/design/tui.md",
    ];
    for file in changed {
        let path = lulu.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "changed\n").unwrap();
    }
    let lines: Vec<String> = changed
        .iter()
        .map(|file| json!({"op": "begin", "path": lulu.join(file), "base": null}).to_string())
        .collect();
    std::fs::write(changes.join("index.jsonl"), lines.join("\n") + "\n").unwrap();

    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        memory_capability,
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &lulu,
    );
    let env = Env {
        fleet,
        bridge,
        memory: Arc::clone(&memory),
        saver,
        state_path: None,
    };
    let rig = rig(&mut cx, 1440., 0, false, Some(env), |window, cx| {
        let empty = session(window, cx, &lulu, None, None);
        // The session that runs, and the one in the other workspace that
        // waits on you: both were doing it before the window drew them.
        let running = session(window, cx, &lulu, Some("s-run"), None);
        running.update(cx, |session_view, cx| {
            session_view.begin_turn("make the shell card say skip", cx);
            session_view.apply_events(vec![crate::boards::read("c1", SHELL_RS)], cx);
        });
        let waiting = session(window, cx, &coco, Some("s-bridge"), None);
        waiting.update(cx, |session_view, cx| {
            session_view.begin_turn("refactor the bridge", cx);
            session_view.apply_events(bridge_question(3), cx);
        });
        vec![empty, running, waiting]
    });
    // The sidebar's lists and the starters arrive from the memory capability
    // and the workspace, off the window's thread.
    wait_for(&mut cx, rig.handle, "the lists and the starters", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 2
                && shell.lists().groups()[0].saved.len() == 3
                && shell.lists().groups()[1].saved.len() == 2
                && rig.sessions[0].read(cx).welcome().starters().chips.len() == 1
        })
    });
    let offered = cx.update(|cx| rig.sessions[0].read(cx).welcome().starters().clone());
    assert_eq!(
        offered.chips[0].text(),
        "Review the 3 files the last session changed",
        "from the io record of the last session: nothing else is offered"
    );

    the_welcome(&mut cx, &rig);
    the_sidebar_drawn(&mut cx, &rig, out, dark);
    if !dark {
        return;
    }
    the_keys_and_a_chip(&mut cx, &rig);
}

/// The welcome: no transcript, the setup row over the composer and its tray,
/// and the chips under it.
fn the_welcome(cx: &mut HeadlessAppContext, rig: &Rig) {
    // The welcome: no transcript, the setup row over the composer and its
    // tray, and the chips under it, without Pick up or any group label.
    for part in [
        "empty-session",
        "setup",
        "setup-workspace",
        "setup-worktree",
        "composer",
        "tray",
        "starters",
    ] {
        assert!(has(cx, rig.handle, part), "{part} is drawn");
    }
    assert!(
        !has(cx, rig.handle, "transcript"),
        "no transcript yet: the welcome is the empty session's"
    );
    assert!(!has(cx, rig.handle, "pick-up"), "no Pick up");
    assert!(has(cx, rig.handle, ("starter", 0_usize)), "the chip");
    assert!(!has(cx, rig.handle, ("starter", 1_usize)), "one chip");
    assert_welcome_is_centred(cx, rig.handle);
}

/// The sidebar: two workspaces with their branches, each session with its
/// agent's state, and Needs you. The board.
fn the_sidebar_drawn(cx: &mut HeadlessAppContext, rig: &Rig, out: &Path, dark: bool) {
    // The sidebar: two workspaces with their branches, each session with the
    // state its agent is in.
    for part in [
        ("group", 0_usize),
        ("group", 1),
        ("new-session", 0),
        ("new-session", 1),
    ] {
        assert!(has(cx, rig.handle, part), "{part:?}");
    }
    let rows: Vec<(String, String)> = (0..6).map(|at| rig.row(cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    // One list by last activity: the session that runs is on top of its
    // workspace, the empty one (in front, made at the start) after it.
    assert_eq!(words(0), ("Shell card says esc skip", "running"));
    assert_eq!(
        words(1),
        ("New session", "now"),
        "the empty session in front"
    );
    // What waits on you is Needs you's first row, and its workspace's own.
    assert_eq!(
        rig.needs_row(cx, 0),
        (
            "Refactor the bridge".to_string(),
            "waiting on you".to_string()
        )
    );
    assert_eq!(rig.needs_workspace(cx, 0), "coco-mcp-inspector");
    assert!(!has(cx, rig.handle, ("needs-session", 1_usize)));
    assert_eq!(rows[2].0, "Chips take syn_* colours");
    assert_eq!(rows[3].0, "Long paste as a chip");
    assert_eq!(words(4), ("Refactor the bridge", "waiting on you"));
    assert_eq!(rows[5].0, "Headless screenshot flows");
    capture(
        cx,
        rig.handle,
        out,
        if dark {
            "app-empty-dark"
        } else {
            "app-empty-light"
        },
    );
}

/// `tab` reaches the chip and `esc` goes back; a chip sends its message and
/// ends the welcome.
fn the_keys_and_a_chip(cx: &mut HeadlessAppContext, rig: &Rig) {
    // The keys: `tab` from the composer to the chip, `esc` (or `tab`) back to
    // the composer.
    let lit = |cx: &mut HeadlessAppContext| -> Option<usize> {
        cx.update_window(rig.handle.into(), |_, window, _| {
            (window.find(("starter", 0_usize)).selected() == Some(true)).then_some(0)
        })
        .unwrap()
    };
    assert_eq!(lit(cx), None, "the composer holds the keyboard");
    press(cx, rig.handle, "tab");
    assert_eq!(lit(cx), Some(0), "tab goes to the chip");
    press(cx, rig.handle, "escape");
    assert_eq!(lit(cx), None, "esc returns to the composer");
    press(cx, rig.handle, "tab");
    press(cx, rig.handle, "tab");
    assert_eq!(lit(cx), None, "tab from a chip is back to the composer");

    // A chip sends its message. The first one ends the welcome: the setup row
    // goes, the transcript takes the column and the composer is at its
    // bottom, as wide as the capped column the welcome block already was.
    let before = placed(cx, rig.handle);
    press(cx, rig.handle, "tab");
    press(cx, rig.handle, "enter");
    assert!(
        !has(cx, rig.handle, "empty-session"),
        "the first message replaces the welcome with the transcript"
    );
    assert!(!has(cx, rig.handle, "setup"), "the setup row is gone");
    assert!(!has(cx, rig.handle, "starters"), "so are the chips");
    assert!(has(cx, rig.handle, "transcript"));
    assert!(has(cx, rig.handle, "composer"));
    let after = placed(cx, rig.handle);
    assert!(
        after[0][1] > before[0][1] + 100.,
        "the composer went down to the bottom: {before:?} then {after:?}"
    );
    assert_eq!(
        (after[0][0], after[0][2]),
        (before[0][0], before[0][2]),
        "and keeps the welcome block's place and width, the capped column's: {before:?} then {after:?}"
    );
    cx.update(|cx| {
        let session_view = rig.sessions[0].read(cx);
        let turns = session_view.conversation.turns();
        assert_eq!(
            turns[0].message,
            Some(
                "Review what the last session changed: \
                 clients/cli/src/tui/shell.rs, clients/cli/src/tui/tests.rs and 1 more."
            ),
            "the chip's message is what was sent"
        );
    });
}

/// The welcome's block is one column, 760 px wide at most, in the middle of
/// the centre column and a little above its middle; the setup row is over the
/// composer and the chips under it, and both line up with its box.
fn assert_welcome_is_centred(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    let [row, composer, chips, centre] = cx
        .update_window(handle.into(), |_, window, _| {
            ["setup", "composer", "starters", "empty-session"].map(|id| {
                let bounds = window.find(id).bounds();
                [
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                ]
            })
        })
        .unwrap();
    assert!(
        composer[2] <= 760.5 && composer[2] > 700.,
        "the composer is the block's width: {composer:?}"
    );
    let middle = centre[0] + centre[2] / 2.;
    assert!(
        (composer[0] + composer[2] / 2. - middle).abs() < 1.,
        "centred across: {composer:?} in {centre:?}"
    );
    let block_middle = (row[1] + chips[1] + chips[3]) / 2.;
    let column_middle = centre[1] + centre[3] / 2.;
    assert!(
        block_middle < column_middle && block_middle > column_middle - 120.,
        "a little above the middle: {block_middle} of {column_middle}"
    );
    assert!(
        row[1] + row[3] <= composer[1] + 1.,
        "the setup row is over the composer: {row:?} {composer:?}"
    );
    assert!(
        chips[1] >= composer[1] + composer[3] - 1.,
        "the chips are under it: {chips:?} {composer:?}"
    );
    assert!(
        // The row is as wide as the block, 16 px of margin each side of the box.
        (row[0] + 16. - composer[0]).abs() < 1. && (row[2] - 32. - composer[2]).abs() < 1.,
        "the row spans the composer's box: {row:?} {composer:?}"
    );
}

/// Where the composer and its tray are, as (x, y, width, height) each.
fn placed(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> [[f32; 4]; 2] {
    cx.update_window(handle.into(), |_, window, _| {
        ["composer", "tray"].map(|id| {
            let bounds = window.find(id).bounds();
            [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ]
        })
    })
    .unwrap()
}

/// A session saved through the memory capability: your first words, an
/// answer.
fn save_session(
    bridge: &Bridge,
    memory: &Arc<dyn SessionMemory>,
    id: &str,
    title: &str,
    cwd: &Path,
) {
    let memory = Arc::clone(memory);
    let (id, title, cwd) = (
        id.to_string(),
        title.to_string(),
        cwd.to_string_lossy().into_owned(),
    );
    bridge
        .block_on_for(Duration::from_secs(30), async move {
            let messages = vec![
                agent::model::Message::user(title),
                agent::model::Message::assistant_text("Done."),
            ];
            // Saved as another process would: nothing is left held.
            let saved = memory.save_transcript(&id, &messages, "fake", &cwd).await;
            memory.let_go_session(&id);
            saved
        })
        .unwrap()
        .unwrap();
}

// -- the Approval board ---------------------------------------------------------

/// The Approval board (§9.11, §11): this session's question as a card, the
/// sidebar marking it and another workspace's session as waiting, and that
/// session's question announced with Allow once / Deny / Open session.
pub(crate) fn approval_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let lulu = crate::boards::repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, crate::boards::KEYS_BEFORE).unwrap();
    let coco = folder("coco-mcp-inspector");
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        let here = session(window, cx, &lulu, Some("s-run"), None);
        let there = session(window, cx, &coco, Some("s-bridge"), None);
        there.update(cx, |session_view, cx| {
            session_view.begin_turn("refactor the bridge", cx);
        });
        vec![here, there]
    });
    rig.begin(&mut cx, 0, "the shell card should say esc skip");
    // The edit this session asks about, as the Approval board has it.
    let beats = beats_to_the_question();
    for beat in beats {
        match beat {
            Beat::Events(events) => rig.play(&mut cx, 0, events),
            Beat::Wait(by) => {
                cx.update(|cx| {
                    rig.sessions[0].update(cx, |session_view, _| session_view.advance_clock(by));
                });
            }
        }
    }
    assert!(has(&mut cx, rig.handle, "question"), "the card");
    assert!(
        rig.shell_announced(&mut cx).is_empty(),
        "the session in front asks on its own card, not in a notification"
    );
    // The other workspace's session asks.
    rig.play(&mut cx, 1, bridge_question(3));

    let (here, there) = (rig.row(&mut cx, 0), rig.row(&mut cx, 3));
    assert_eq!(
        here,
        (
            "Shell card says esc skip".to_string(),
            "waiting on you".to_string()
        )
    );
    assert_eq!(
        there,
        (
            "Refactor the bridge".to_string(),
            "waiting on you".to_string()
        )
    );
    let announced = rig.shell_announced(&mut cx);
    assert_eq!(announced.len(), 1, "{announced:?}");
    assert_eq!(
        announced[0].title,
        "coco-mcp-inspector · Refactor the bridge"
    );
    assert!(
        announced[0]
            .body
            .starts_with("Run a command? cargo test -p coco-mcp"),
        "{}",
        announced[0].body
    );
    assert_eq!(announced[0].kind, NoticeReason::Question { approval_id: 3 });
    for button in ["allow-once", "deny", "open"] {
        assert!(
            has(&mut cx, rig.handle, format!("announce-2-{button}")),
            "{button}"
        );
    }
    assert_eq!(rig.record.borrow().badge, 2, "both sessions wait on you");
    assert!(
        rig.record.borrow().up.is_empty(),
        "with the window in front the system says nothing"
    );
    capture(
        &mut cx,
        rig.handle,
        out,
        &crate::golden::named("app-approval-sessions", dark),
    );
}
