//! The Skills page: managing skills, its boards, a crowded page of folders,
//! and the steps the folders' flow shares with them.

use super::skill_folders::skill_folders_are_managed_in_settings;
use super::*;

/// `/skills` opens Settings on Skills, where the session's skills are
/// managed: a switch turns one off in the config (none is locked), `/skills
/// remove` asks on a lulu skill's row before its folder goes (Keep keeps it),
/// another agent's skill has no Remove, `enter` in Add a skill's Name field
/// writes a project skill trusted to its content, and `/skills reload`
/// searches the sheet for Reload.
pub(super) fn skills_are_managed_in_settings(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    let profile = rig.saver.config().profile();
    let mine = skill_in(&folder.join(".lulu/skills"), "mine");
    let convention = profile.skill_roots().first().map(|root| folder.join(root));
    if let Some(root) = &convention {
        skill_in(root, "theirs");
    }
    a_typed_skills_opens_the_page(&mut cx, &rig, convention.is_some());
    the_switch_turns_one_off(&mut cx, &rig, &mine);
    remove_asks_on_the_row(&mut cx, &rig, &mine);
    a_named_skill_is_written_in_the_project(&mut cx, &rig, &folder);
    reload_lands_on_its_row(&mut cx, &rig);
}

/// A skill `name` written into the folder `root`, the folder it is in.
fn skill_in(root: &Path, name: &str) -> std::path::PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: The {name} skill\n---\nBody\n"),
    )
    .unwrap();
    dir
}

/// `/skills` opens Settings on Skills; project skills come first: lulu's
/// own, which can be removed, then a convention's (where `convention`), which
/// cannot.
fn a_typed_skills_opens_the_page(cx: &mut HeadlessAppContext, rig: &Rig, convention: bool) {
    type_line(cx, rig, "/skills");
    assert!(rig.settings_up(cx), "/skills opens Settings");
    assert_eq!(
        cx.update(|cx| settings::current(cx).unwrap().read(cx).section()),
        NavSection::Skills
    );
    // Project skills come first: lulu's own, then the convention's.
    assert!(skill_shows(cx, rig, ("skill", 0)), "mine is listed");
    assert!(
        skill_shows(cx, rig, ("skill-remove", 0)),
        "lulu's own can be removed"
    );
    if convention {
        assert!(skill_shows(cx, rig, ("skill", 1)), "theirs is listed");
        assert!(
            !skill_shows(cx, rig, ("skill-remove", 1)),
            "another agent's has no Remove"
        );
    }
}

/// The switch turns it off in the config.
fn the_switch_turns_one_off(cx: &mut HeadlessAppContext, rig: &Rig, mine: &Path) {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-switch", 0usize), cx);
    })
    .unwrap();
    rig.frame(cx);
    {
        use capability_skills::SkillsConfigExt as _;
        let off = rig.saver.config().skills_off();
        assert!(off.contains(&mine.display().to_string()), "{off:?}");
    }
}

/// `/skills remove mine` asks on its row: Keep keeps it, Remove deletes
/// its folder.
fn remove_asks_on_the_row(cx: &mut HeadlessAppContext, rig: &Rig, mine: &Path) {
    rig.press(cx, "escape");
    type_line(cx, rig, "/skills remove mine");
    assert!(
        skill_shows(cx, rig, ("skill-asking", 0)),
        "asked on the row"
    );
    assert!(mine.exists(), "nothing happens until you answer");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-remove-keep", 0usize), cx);
    })
    .unwrap();
    rig.frame(cx);
    assert!(
        !skill_shows(cx, rig, ("skill-asking", 0)),
        "Keep ends the question"
    );
    assert!(mine.exists(), "and keeps the skill");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-remove", 0usize), cx);
    })
    .unwrap();
    rig.frame(cx);
    assert!(
        skill_shows(cx, rig, ("skill-asking", 0)),
        "Remove… asks again"
    );
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("skill-remove-yes", 0usize), cx);
    })
    .unwrap();
    rig.frame(cx);
    assert!(!mine.exists(), "its folder is gone");
}

/// A name typed in Add a skill, Project chosen, and `enter`: the skill is
/// written in the workspace's `.lulu/skills`, trusted to what lulu wrote,
/// listed, and the field is emptied. (An editor that does not exist, so
/// the test opens no window.)
fn a_named_skill_is_written_in_the_project(cx: &mut HeadlessAppContext, rig: &Rig, folder: &Path) {
    cx.update(|cx| {
        cx.set_global(lulu_app::settings::Editor(Some(
            "lulu-test-no-such-editor".to_string(),
        )));
    });
    // Add a skill is at the page's end.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.scroll(
            "skills",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        );
    })
    .unwrap();
    rig.frame(cx);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click((settings::skills::WHERE_ID, 1usize), cx);
    })
    .unwrap();
    rig.frame(cx);
    let sheet = cx.update(|cx| settings::current(cx).unwrap());
    let name = cx
        .update(|cx| sheet.read(cx).input_of(settings::skills::NAME_KEY))
        .expect("the Name field is drawn");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        name.update(cx, |state, cx| state.focus(window, cx));
        window.input("fresh", cx);
        window.press("enter", cx);
    })
    .unwrap();
    rig.frame(cx);
    let fresh = folder.join(".lulu/skills/fresh/SKILL.md");
    assert!(fresh.exists(), "enter in the Name field creates the skill");
    {
        use capability_skills::SkillsConfigExt as _;
        let pins = rig.saver.config().skills_trusted_pins();
        assert!(pins.keys().any(|key| key.ends_with(":fresh")), "{pins:?}");
    }
    assert!(skill_shows(cx, rig, ("skill", 0)), "it is listed");
    assert_eq!(
        cx.update(|cx| name.read(cx).value().to_string()),
        "",
        "the field is emptied"
    );
}

/// `/skills reload` lands on the Reload row through the sheet's search.
/// (The first `esc` leaves the Name field, the next closes the sheet.)
fn reload_lands_on_its_row(cx: &mut HeadlessAppContext, rig: &Rig) {
    for _ in 0..3 {
        if !rig.up(cx) {
            break;
        }
        rig.press(cx, "escape");
    }
    assert!(!rig.up(cx), "the sheet is closed");
    type_line(cx, rig, "/skills reload");
    let hits = cx.update(|cx| settings::current(cx).unwrap().read(cx).found());
    assert_eq!(
        hits.first().map(|hit| hit.row.as_str()),
        Some(capability_skills::sheet::RELOAD_LABEL),
        "{:?}",
        hits.iter().map(|hit| &hit.row).collect::<Vec<_>>()
    );
}

/// Type `line` in the session's composer and send it, then draw two frames.
pub(super) fn type_line(cx: &mut HeadlessAppContext, rig: &Rig, line: &str) {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text(line, window, cx);
        });
    })
    .unwrap();
    rig.press(cx, "enter");
    rig.frame(cx);
    rig.frame(cx);
}

/// Whether the window draws `id`.
fn skill_shows(cx: &mut HeadlessAppContext, rig: &Rig, id: (&'static str, usize)) -> bool {
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// A skill `name` written into the folder `root`.
pub(super) fn folder_skill(root: &Path, name: &str) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: The {name} skill\n---\nBody\n"),
    )
    .unwrap();
}

/// The folders `rig`'s session lists, as the Skills page reads them.
fn skills_folders(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
) -> Vec<capability_skills::sheet::FolderRow> {
    let at = cx.update(|cx| rig.session_view.read(cx).skills_at());
    settings::skills::FoundSkills::read(&rig.saver.config(), at).folders
}

/// The row of the folder `label` among the page's Folders rows.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
pub(super) fn folder_row_of(cx: &mut HeadlessAppContext, rig: &Rig, label: &str) -> usize {
    skills_folders(cx, rig)
        .iter()
        .position(|folder| folder.label == label)
        .unwrap_or_else(|| panic!("no folder {label}"))
}

/// Write `changes` to the config the page reads, as the page does.
fn write_skill_changes(rig: &Rig, changes: &[capability_skills::sheet::Change]) {
    rig.saver.with_docs(|cfg, global, writer| {
        agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
            for change in changes {
                change.apply(doc);
            }
        });
    });
}

/// Add the folders `paths` to the config, each on.
fn add_skill_folders(rig: &Rig, paths: &[&str]) {
    let changes: Vec<_> = paths
        .iter()
        .map(|path| capability_skills::sheet::Change::Folder {
            path: (*path).to_string(),
            on: true,
        })
        .collect();
    write_skill_changes(rig, &changes);
}

/// The Skills page's board folder set: the session's profile (Agents) reads
/// `.agents/skills`; `.claude/skills` holds a skill and is off; the user added
/// `~/shared-skills` (global, two skills) and `.github/skills` (project, one).
/// `~` is the run's scratch home, never the developer's.
fn skills_board_folders(cx: &mut HeadlessAppContext, rig: &Rig) {
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    let home = crate::golden::clean_user_home();
    std::fs::remove_dir_all(crate::live::process_home().join("skills")).ok();
    folder_skill(&folder.join(".agents/skills"), "lint");
    folder_skill(&folder.join(".claude/skills"), "release");
    folder_skill(&folder.join(".github/skills"), "labeler");
    folder_skill(&home.join("shared-skills"), "changelog");
    folder_skill(&home.join("shared-skills"), "triage");
    add_skill_folders(rig, &["~/shared-skills", ".github/skills"]);
}

/// Take the folders the Skills boards and flow add under `~` out again: the
/// boards and flows after them read `~` too.
pub(super) fn teardown_skill_folders() {
    let home = crate::golden::user_home();
    std::fs::remove_dir_all(home.join("shared-skills")).ok();
    std::fs::remove_dir_all(home.join("Library")).ok();
}

/// The board of Settings › Skills at its Folders: a convention's folder on,
/// another's off, a global folder and a project folder the user added, each
/// with its Remove, then the Add folder row and Reload.
pub(crate) fn skills_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = named_rig(&mut cx);
    skills_board_folders(&mut cx, &rig);
    cx.update(|cx| settings::open_skills("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    show_folders(&mut cx, &rig);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    crate::golden::record(&image, out, &crate::golden::named("app-skills", dark));
    teardown_skill_folders();
}

/// Scroll the Skills page by `by` logical pixels, positive toward its top.
fn scroll_skills(cx: &mut HeadlessAppContext, rig: &Rig, by: f32) {
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.scroll(
            "skills",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(by))),
            cx,
        );
    })
    .unwrap();
    rig.frame(cx);
}

/// Where `id` is on the Skills page, when the window shows it.
fn shown_at(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let id = id.into();
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.try_find(id).map(|found| found.bounds())
    })
    .unwrap()
}

/// Scroll the Skills page to its Folders group as whole as the page allows:
/// the heading at the top when the rows, Add folder and Reload fit under it;
/// else Reload at the foot with the first row that is whole flush at the top
/// edge, so that no row is cut there.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
fn show_folders(cx: &mut HeadlessAppContext, rig: &Rig) {
    let rows = skills_folders(cx, rig).len();
    let page = cx
        .update_window(rig.handle.into(), |_, window, _| {
            window.find("skills").bounds()
        })
        .unwrap();
    let reach = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        scroll_skills(cx, rig, 100_000.);
        for _ in 0..80 {
            if let Some(at) = shown_at(cx, rig, id.clone()) {
                return at;
            }
            scroll_skills(cx, rig, -200.);
        }
        panic!("{id:?} never came into view");
    };
    // The first row, 48 below the top: its group's heading stands above it.
    let at = reach(cx, ("skill-folder", 0usize).into());
    scroll_skills(cx, rig, page.top().as_f32() + 48. - at.top().as_f32());
    let reload = shown_at(cx, rig, settings::skills::RELOAD_ID);
    if reload.is_some_and(|reload| reload.bottom() <= page.bottom() - px(16.)) {
        return;
    }
    let reload = reach(cx, settings::skills::RELOAD_ID.into());
    scroll_skills(
        cx,
        rig,
        page.bottom().as_f32() - 16. - reload.bottom().as_f32(),
    );
    let first = (0..rows)
        .find_map(|n| shown_at(cx, rig, ("skill-folder", n)).filter(|row| row.top() >= page.top()))
        .expect("a whole row is on the page");
    scroll_skills(cx, rig, page.top().as_f32() - first.top().as_f32());
}

/// Bring the element `id` of the Skills page into view: the window finds only
/// what it shows, so the page is scrolled to its top and down a step at a
/// time until `id` is found. One the top already shows is put `above` logical
/// pixels below the top of the view (48 leaves its group's heading above it);
/// one it had to scroll to is left where it came into view, a step clear of
/// the foot.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
pub(super) fn reveal(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    id: impl Into<gpui_kit::ElementId>,
    above: f32,
) {
    let id = id.into();
    let scroll = |cx: &mut HeadlessAppContext, by: f32| scroll_skills(cx, rig, by);
    let shown = |cx: &mut HeadlessAppContext| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id.clone()).is_some()
        })
        .unwrap()
    };
    scroll(cx, 100_000.);
    if shown(cx) {
        let top = cx
            .update_window(rig.handle.into(), |_, window, _| {
                let page = window.find("skills").bounds();
                window.find(id.clone()).bounds().top() - page.top() - px(above)
            })
            .unwrap();
        scroll(cx, -top.as_f32());
        return;
    }
    for _ in 0..80 {
        scroll(cx, -200.);
        if shown(cx) {
            // It may be only half in view at the foot: a step more.
            scroll(cx, -150.);
            return;
        }
    }
    panic!("{id:?} never came into view");
}

/// The folders in a crowd: a dozen the user added, global and project, with
/// paths longer than a row, in a window wide and narrow.
fn crowded_folders(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<String> {
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    let home = crate::golden::user_home();
    let mut paths = Vec::new();
    for n in 0..6 {
        let global = format!(
            "~/Library/Application Support/A Team With A Long Name/agent-skills/for-the-{n}th-project/skills"
        );
        folder_skill(
            &home.join(format!(
                "Library/Application Support/A Team With A Long Name/agent-skills/for-the-{n}th-project/skills"
            )),
            &format!("global-{n}"),
        );
        paths.push(global);
        let project =
            format!("tools/ai/assistants/shared-between-teams/{n}/skills-of-the-whole-company");
        folder_skill(&folder.join(&project), &format!("project-{n}"));
        paths.push(project);
    }
    // A path of long names that break only at its slashes.
    paths.push(format!(
        "/Volumes/{}/skills",
        "a-volume-with-a-long-name-nobody-would-break/another-long-segment-of-a-path"
    ));
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    add_skill_folders(rig, &refs);
    paths
}

/// The board of the same page in a crowd of folders with long paths.
pub(crate) fn skills_crowded_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = named_rig(&mut cx);
    skills_board_folders(&mut cx, &rig);
    crowded_folders(&mut cx, &rig);
    cx.update(|cx| settings::open_skills("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    show_folders(&mut cx, &rig);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    crate::golden::record(
        &image,
        out,
        &crate::golden::named("app-skills-crowded", dark),
    );
    teardown_skill_folders();
}

/// A crowd of folders with long paths keeps each row apart: a row stands under
/// the one before it, its switch and Remove stay inside it and Remove stands
/// left of the switch, and the Add folder row, then Reload, come after the
/// last row, in a window wide and narrow.
fn a_crowded_skills_page_keeps_its_folders_apart(mut cx: HeadlessAppContext) {
    use crate::sidebar::bounds_of;

    for width in [1280., 800.] {
        let rig = rig(&mut cx);
        skills_board_folders(&mut cx, &rig);
        crowded_folders(&mut cx, &rig);
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.resize(size(px(width), px(820.)));
        })
        .unwrap();
        cx.update(|cx| settings::open_skills("", cx));
        rig.frame(&mut cx);
        rig.frame(&mut cx);
        let folders = skills_folders(&mut cx, &rig);
        assert!(folders.len() > 20, "{} folders", folders.len());
        // Each row is brought into view with the one after it (the next
        // folder, or Reload), so that their places are read in one frame.
        for (n, folder) in folders.iter().enumerate() {
            reveal(&mut cx, &rig, ("skill-folder", n), 8.);
            let row = bounds_of(&mut cx, rig.handle, ("skill-folder", n));
            let next = if n + 1 < folders.len() {
                bounds_of(&mut cx, rig.handle, ("skill-folder", n + 1))
            } else {
                bounds_of(&mut cx, rig.handle, settings::skills::ADD_FOLDER_ID)
            };
            assert!(
                next.top() >= row.bottom(),
                "{width}: the row after {} overlaps it",
                folder.label
            );
            if folder.key.is_none() {
                continue;
            }
            let switch = bounds_of(&mut cx, rig.handle, ("skill-folder-switch", n));
            assert!(
                switch.left() >= row.left()
                    && switch.right() <= row.right()
                    && switch.top() >= row.top()
                    && switch.bottom() <= row.bottom(),
                "{width}: the switch of {} is outside its row",
                folder.label
            );
            if folder.removable() {
                let remove = bounds_of(&mut cx, rig.handle, ("skill-folder-remove", n));
                assert!(
                    remove.left() >= row.left()
                        && remove.right() <= switch.left()
                        && remove.top() >= row.top()
                        && remove.bottom() <= row.bottom(),
                    "{width}: Remove of {} is outside its row or over its switch",
                    folder.label
                );
            }
        }
        // The Add folder row follows the last folder with its button inside
        // it, and Reload follows it and ends the folders.
        reveal(&mut cx, &rig, settings::skills::ADD_FOLDER_ID, 8.);
        let add_row = bounds_of(&mut cx, rig.handle, settings::skills::ADD_FOLDER_ID);
        let add = bounds_of(&mut cx, rig.handle, settings::skills::ADD_FOLDER_BUTTON_ID);
        let reload = bounds_of(&mut cx, rig.handle, settings::skills::RELOAD_ID);
        assert!(
            add.left() >= add_row.left()
                && add.right() <= add_row.right()
                && add.top() >= add_row.top()
                && add.bottom() <= add_row.bottom(),
            "{width}: the Add folder button is outside its row"
        );
        assert!(
            reload.top() >= add_row.bottom(),
            "{width}: Reload follows the Add folder row"
        );
        teardown_skill_folders();
    }
}

/// The Skills page's flows: its folders.
pub(crate) fn skills_run(context: impl Fn() -> HeadlessAppContext) {
    skill_folders_are_managed_in_settings(context());
    a_crowded_skills_page_keeps_its_folders_apart(context());
}
