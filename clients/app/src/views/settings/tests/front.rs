//! The sheet is for the session in front: another brought to the front
//! under it, the sheet follows, and what was half done for the one before
//! goes.

use capability_skills::ops::Command as SkillsCommand;
use lulu_sdk::capabilities::plugins::ops::Command as PluginsCommand;

use super::*;

/// The sheet on `section` over a window of `groups`, opened over the second
/// session of `open`.
pub(super) fn over_the_second(
    cx: &mut TestAppContext,
    groups: &[&[(&str, &str)]],
    open: &[(usize, Option<&str>)],
    section: NavSection,
) -> Sheet {
    let home = tempfile::tempdir().unwrap();
    let opened = window_of(cx, groups, open);
    let mut backend = backend_of(&rich_config(), home.path());
    backend.workspace = Some(opened.sessions[1].downgrade());
    let sheet = cx
        .update(|cx| open_with(backend, Show::section(section), cx))
        .expect("Settings opens on the window");
    settle(cx);
    Sheet {
        opened,
        sheet,
        _home: home,
    }
}

/// Bring the window's session `at` to the front, under the sheet.
pub(super) fn bring(sheet: &Sheet, cx: &mut TestAppContext, at: usize) {
    cx.update_window(sheet.opened.window.into(), |_, window, cx| {
        sheet
            .opened
            .shell
            .update(cx, |shell, cx| shell.switch_to(at, window, cx));
    })
    .unwrap();
    settle(cx);
}

/// Whether a row of the page on show asks the question `id` (`skill-asking`,
/// `plugin-asking`).
fn asks(sheet: &Sheet, cx: &mut TestAppContext, id: &'static str) -> bool {
    cx.update_window(sheet.opened.window.into(), |_, window, _| {
        (0..32_usize).any(|at| gpui_kit::test::TestWindowExt::try_find(window, (id, at)).is_some())
    })
    .unwrap()
}

#[gpui::test]
fn the_sheet_follows_the_session_brought_to_the_front(cx: &mut TestAppContext) {
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first"), ("s2", "second")]],
        &[(0, Some("s1")), (0, Some("s2"))],
        NavSection::Editor,
    );
    bring(&sheet, cx, 0);
    let front = sheet.read(cx, |settings, _| {
        settings
            .backend
            .workspace
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
    });
    assert_eq!(
        front.map(|session| session.entity_id()),
        Some(sheet.opened.sessions[0].entity_id())
    );
}

/// `⌘,` opens Settings for the session in front: the Hub is the front
/// session's, whichever session was made last or was in front before.
#[gpui::test]
fn settings_opens_for_the_session_in_front(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let opened = window_of(
        cx,
        &[&[("s1", "first"), ("s2", "second")]],
        &[(0, Some("s1")), (0, Some("s2"))],
    );
    // The rig's sessions have no agent: each is given a link to one that
    // never hears, as a started session has one.
    let backend = backend_of(&rich_config(), home.path());
    let (op_tx, _ops) = tokio::sync::mpsc::channel(1);
    let storage = agent::StorageDirs::at(home.path());
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory: capability_memory::MemoryCapability::in_storage(&storage).session_memory(),
        saver: backend.saver,
    };
    cx.update(|cx| {
        for session in &opened.sessions {
            session.update(cx, |session, _| session.link = Some(link.clone()));
        }
    });
    for at in [1, 0] {
        cx.update_window(opened.window.into(), |_, window, cx| {
            opened
                .shell
                .update(cx, |shell, cx| shell.switch_to(at, window, cx));
        })
        .unwrap();
        settle(cx);
    }
    cx.update(|cx| open(Show::default(), cx));
    settle(cx);
    let front = cx.update(|cx| {
        current(cx).and_then(|sheet| {
            sheet
                .read(cx)
                .backend
                .workspace
                .as_ref()
                .and_then(gpui_kit::WeakEntity::upgrade)
        })
    });
    assert_eq!(
        front.map(|session| session.entity_id()),
        Some(opened.sessions[0].entity_id())
    );
}

/// A limit half typed on Context was for the model of the session that was
/// in front: once another comes to the front, its box shows the config's
/// value again, and leaving it saves nothing.
#[gpui::test]
fn a_limit_half_typed_goes_with_the_session_before(cx: &mut TestAppContext) {
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first"), ("s2", "second")]],
        &[(0, Some("s1")), (0, Some("s2"))],
        NavSection::Context,
    );
    sheet.update(cx, |settings, window, cx| {
        let state = settings.input_of("m.context-window").unwrap();
        state.update(cx, |state, cx| state.set_value("32000", window, cx));
        cx.notify();
    });
    bring(&sheet, cx, 0);
    let boxes = sheet.boxes(cx);
    let limit = boxes.iter().find(|drawn| drawn.id == "m.context-window");
    assert_eq!(limit.map(|drawn| drawn.value.as_str()), Some(""));
    // Leaving it, as closing the sheet does, saves nothing, and so says
    // nothing.
    sheet.update(cx, SettingsSheet::leave_for_close);
    assert_eq!(
        sheet.read(cx, |settings, _| settings.status().cloned()),
        None
    );
}

/// A skill's and a plugin's removal asked of the session in front: another
/// comes to the front, whose lists do not have them, and the questions go.
/// They are not asked again when the first comes back, and `esc` on Plugins
/// closes the sheet instead of answering a question nobody sees.
#[gpui::test]
fn a_removal_asked_of_the_session_before_is_withdrawn(cx: &mut TestAppContext) {
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first")], &[("s2", "second")]],
        &[(0, Some("s1")), (1, Some("s2"))],
        NavSection::Skills,
    );
    let folder = cx.update(|cx| sheet.opened.sessions[1].read(cx).folder().to_path_buf());
    let skill = folder.join(".lulu/skills/tidy-notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: tidy-notes\ndescription: Tidies notes\n---\nBody\n",
    )
    .unwrap();
    let plugin = folder.join(".lulu/plugins/tidy-plugin");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"tidy-plugin","description":"Tidies"}"#,
    )
    .unwrap();
    sheet.update(cx, |settings, _, cx| {
        settings.skills.forget();
        settings.plugins.forget();
        settings.skills_command(SkillsCommand::Remove("tidy-notes".to_string()), cx);
        settings.plugins_command(PluginsCommand::Remove("tidy-plugin".to_string()), cx);
    });
    assert!(asks(&sheet, cx, "skill-asking"));
    sheet.go(cx, NavSection::Plugins);
    assert!(asks(&sheet, cx, "plugin-asking"));
    bring(&sheet, cx, 0);
    bring(&sheet, cx, 1);
    assert!(!asks(&sheet, cx, "plugin-asking"));
    sheet.go(cx, NavSection::Skills);
    assert!(!asks(&sheet, cx, "skill-asking"));
    sheet.go(cx, NavSection::Plugins);
    bring(&sheet, cx, 0);
    sheet.update(cx, SettingsSheet::escape);
    assert!(!cx.update(|cx| sheet.opened.shell.read(cx).sheet_open()));
}

/// Compact from Context over the second session, then bring the first to
/// the front, in one update: the compaction is the second's, and the first's
/// page says nothing of it and its button does not wait. Back on the second,
/// whose agent has not answered yet, the button waits for it.
#[gpui::test]
fn a_compaction_says_nothing_on_another_session(cx: &mut TestAppContext) {
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first"), ("s2", "second")]],
        &[(0, Some("s1")), (0, Some("s2"))],
        NavSection::Context,
    );
    // The rig's sessions have no agent: the second is given a link to one
    // that never answers, so its compaction runs on.
    let home = tempfile::tempdir().unwrap();
    let backend = backend_of(&rich_config(), home.path());
    let (op_tx, _ops) = tokio::sync::mpsc::channel(1);
    let storage = agent::StorageDirs::at(home.path());
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory: capability_memory::MemoryCapability::in_storage(&storage).session_memory(),
        saver: backend.saver,
    };
    cx.update(|cx| {
        sheet.opened.sessions[1].update(cx, |session, _| session.link = Some(link));
    });
    cx.update_window(sheet.opened.window.into(), |_, window, cx| {
        sheet.sheet.update(cx, SettingsSheet::compact);
        sheet
            .opened
            .shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    settle(cx);
    assert_eq!(
        sheet.read(cx, |settings, _| settings.status().cloned()),
        None
    );
    assert!(!sheet.read(cx, |settings, _| settings.compacting_here()));
    bring(&sheet, cx, 1);
    assert!(sheet.read(cx, |settings, _| settings.compacting_here()));
}

/// Compact from Context, and stay: the outcome is said where it ran (the
/// rig's sessions have no agent, so it is the refusal).
#[gpui::test]
fn a_compaction_still_says_its_outcome_where_it_ran(cx: &mut TestAppContext) {
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first"), ("s2", "second")]],
        &[(0, Some("s1")), (0, Some("s2"))],
        NavSection::Context,
    );
    sheet.update(cx, |settings, _, cx| settings.compact(cx));
    settle(cx);
    assert_eq!(
        sheet.read(cx, |settings, _| settings.status().cloned()),
        Some((Tone::Err, agent::present::COMPACT_UNAVAILABLE.to_string()))
    );
}

/// Every project closed, Settings opened as `⌘,` opens it, and a change
/// saved: no session is left, so no agent is asked to reload, and the page
/// says the change's words, not that an agent could not use it.
#[gpui::test]
fn a_save_with_no_project_open_asks_no_agent(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let opened = window_of(cx, &[&[("s1", "first")]], &[(0, Some("s1"))]);
    // The rig's session has no agent: it is given a link to one that has
    // stopped, as a closed session's has.
    let backend = backend_of(&rich_config(), home.path());
    let (op_tx, _) = tokio::sync::mpsc::channel(1);
    let storage = agent::StorageDirs::at(home.path());
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory: capability_memory::MemoryCapability::in_storage(&storage).session_memory(),
        saver: backend.saver,
    };
    cx.update(|cx| {
        opened.sessions[0].update(cx, |session, _| session.link = Some(link));
    });
    cx.update_window(opened.window.into(), |_, window, cx| {
        opened.shell.update(cx, |shell, cx| {
            shell.switch_to(0, window, cx);
            shell.close_workspace(0, window, cx);
        });
    })
    .unwrap();
    settle(cx);
    assert_eq!(cx.update(|cx| opened.shell.read(cx).sessions().count()), 0);
    cx.update(|cx| open(Show::default(), cx));
    settle(cx);
    let sheet = cx
        .update(|cx| current(cx))
        .expect("Settings opens with no project");
    sheet.update(cx, |settings, cx| {
        settings.effect(
            agent::provider_ops::Effect::ReloadWith("Saved.".to_string()),
            cx,
        );
    });
    let mut said = None;
    for _ in 0..200 {
        settle(cx);
        said = cx.update(|cx| sheet.read(cx).status().cloned());
        if said.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(said, Some((Tone::Muted, "Saved.".to_string())));
}

/// Settings up over the window's one project, and the project closed under
/// it: no session is left, so a change saved asks no agent to reload, and
/// the page says the change's words, not that an agent could not use it.
#[gpui::test]
fn a_save_after_the_last_project_closes_under_the_sheet_asks_no_agent(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let opened = window_of(cx, &[&[("s1", "first")]], &[(0, Some("s1"))]);
    // The rig's session has no agent: it is given a link to one that has
    // stopped, as a closed session's has.
    let backend = backend_of(&rich_config(), home.path());
    let (op_tx, _) = tokio::sync::mpsc::channel(1);
    let storage = agent::StorageDirs::at(home.path());
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory: capability_memory::MemoryCapability::in_storage(&storage).session_memory(),
        saver: backend.saver,
    };
    cx.update(|cx| {
        opened.sessions[0].update(cx, |session, _| session.link = Some(link));
    });
    cx.update_window(opened.window.into(), |_, window, cx| {
        opened
            .shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    settle(cx);
    cx.update(|cx| open(Show::default(), cx));
    settle(cx);
    let sheet = cx
        .update(|cx| current(cx))
        .expect("Settings opens over the project");
    cx.update_window(opened.window.into(), |_, window, cx| {
        opened
            .shell
            .update(cx, |shell, cx| shell.close_workspace(0, window, cx));
    })
    .unwrap();
    settle(cx);
    assert_eq!(cx.update(|cx| opened.shell.read(cx).sessions().count()), 0);
    assert!(cx.update(|cx| opened.shell.read(cx).sheet_open()));
    sheet.update(cx, |settings, cx| {
        settings.effect(
            agent::provider_ops::Effect::ReloadWith("Saved.".to_string()),
            cx,
        );
    });
    let mut said = None;
    for _ in 0..200 {
        settle(cx);
        said = cx.update(|cx| sheet.read(cx).status().cloned());
        if said.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(said, Some((Tone::Muted, "Saved.".to_string())));
}
