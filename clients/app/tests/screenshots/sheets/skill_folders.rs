//! The Skills page's folders, managed in Settings: lulu's own, a
//! convention's, the ones the user adds, and the composer's forms of them.

use super::skills::{folder_row_of, folder_skill, reveal, teardown_skill_folders, type_line};
use super::*;

/// Settings › Skills › Folders: lulu's own folder has its words and no
/// control; a convention's has a switch, which turns it on and off in the
/// config and brings its skills in and out; Add folder…, whose chooser's
/// answer is handed to the page, adds a global folder, a project folder
/// inside the workspace, switches a listed one on, and refuses one listed
/// already, in the capability's words; a folder the user added has a Remove,
/// which asks nothing and touches no file; and `/skills folder …` typed in
/// the composer does the same on the page.
pub(super) fn skill_folders_are_managed_in_settings(mut cx: HeadlessAppContext) {
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    let home = crate::golden::clean_user_home();
    folder_skill(&folder.join(".claude/skills"), "theirs");
    folder_skill(&folder.join(".agents/skills"), "ours");
    folder_skill(&home.join("shared-skills"), "shared");
    cx.update(|cx| settings::open_skills("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    lulus_folder_and_a_conventions(&mut cx, &rig);
    let sheet = cx.update(|cx| settings::current(cx).unwrap());
    the_chooser_is_put_up_and_taken_down(&mut cx, &rig, &sheet);
    a_chosen_folder_is_added_or_refused(&mut cx, &rig, &sheet, &folder, home);
    remove_asks_nothing_and_leaves_the_disk(&mut cx, &rig, home);
    the_composers_forms_reach_the_page(&mut cx, &rig);
    teardown_skill_folders();
}

/// Lulu's own folder: its words and nothing to press. A convention's: a
/// switch, and no Remove; the switch turns it on and off.
fn lulus_folder_and_a_conventions(cx: &mut HeadlessAppContext, rig: &Rig) {
    let own = folder_row_of(cx, rig, ".lulu/skills");
    assert!(folder_shows(cx, rig, ("skill-folder", own)));
    assert!(
        !folder_shows(cx, rig, ("skill-folder-switch", own)),
        "always read"
    );
    assert!(!folder_shows(cx, rig, ("skill-folder-remove", own)));
    let claude = folder_row_of(cx, rig, ".claude/skills");
    assert!(folder_shows(cx, rig, ("skill-folder-switch", claude)));
    assert!(!folder_shows(cx, rig, ("skill-folder-remove", claude)));
    assert!(!listed(cx, rig, "theirs"), "off: its skills are not read");
    assert!(listed(cx, rig, "ours"));

    // The switch turns it on and off.
    folder_click(cx, rig, ("skill-folder-switch", claude));
    assert_eq!(kept(rig), [(".claude/skills".to_string(), true)]);
    assert!(listed(cx, rig, "theirs"), "on: its skills are listed");
    folder_click(cx, rig, ("skill-folder-switch", claude));
    assert_eq!(kept(rig), [(".claude/skills".to_string(), false)]);
    assert!(!listed(cx, rig, "theirs"));
}

/// Add folder…: the chooser's answer is handed to the page (no test opens
/// the system's chooser). The button puts the chooser up and the answer,
/// here a dismissal, takes it down and changes nothing.
fn the_chooser_is_put_up_and_taken_down(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    sheet: &Entity<settings::SettingsSheet>,
) {
    reveal(cx, rig, settings::skills::ADD_FOLDER_BUTTON_ID, 8.);
    assert!(!cx.update(|cx| sheet.read(cx).choosing_skills_folder()));
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(settings::skills::ADD_FOLDER_BUTTON_ID, cx);
    })
    .unwrap();
    rig.frame(cx);
    assert!(
        cx.update(|cx| sheet.read(cx).choosing_skills_folder()),
        "Add folder… puts the chooser up"
    );
    pick(cx, rig, sheet, None);
    assert_eq!(kept(rig), [(".claude/skills".to_string(), false)]);
    assert!(!cx.update(|cx| sheet.read(cx).choosing_skills_folder()));
}

/// A folder outside the workspace is global, one inside it is a project
/// folder by its path from the workspace, one listed and off is switched
/// on, and one listed already, or lulu's own, is refused in words that name
/// its row.
fn a_chosen_folder_is_added_or_refused(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    sheet: &Entity<settings::SettingsSheet>,
    folder: &Path,
    home: &Path,
) {
    pick(cx, rig, sheet, Some(home.join("shared-skills")));
    assert_eq!(
        kept(rig),
        [
            (".claude/skills".to_string(), false),
            ("~/shared-skills".to_string(), true)
        ]
    );
    assert!(listed(cx, rig, "shared"));
    let shared = folder_row_of(cx, rig, "~/shared-skills");
    assert!(folder_shows(cx, rig, ("skill-folder-switch", shared)));
    assert!(folder_shows(cx, rig, ("skill-folder-remove", shared)));

    pick(cx, rig, sheet, Some(folder.join(".github/skills")));
    assert!(kept(rig).contains(&(".github/skills".to_string(), true)));
    assert_eq!(
        kept(rig).len(),
        3,
        "a folder inside the workspace is added by its path from it: {:?}",
        kept(rig)
    );

    pick(cx, rig, sheet, Some(folder.join(".claude/skills")));
    assert!(kept(rig).contains(&(".claude/skills".to_string(), true)));
    assert!(listed(cx, rig, "theirs"), "a listed folder is switched on");

    for (chosen, words) in [
        (
            folder.join(".github/skills"),
            ".github/skills is listed already.",
        ),
        (
            home.join("shared-skills"),
            "~/shared-skills is listed already.",
        ),
        (
            folder.join(".claude/skills"),
            ".claude/skills is listed already.",
        ),
        (folder.join(".lulu/skills"), "lulu's own folder"),
    ] {
        let before = kept(rig);
        pick(cx, rig, sheet, Some(chosen.clone()));
        assert!(
            status(cx).is_some_and(|said| said.contains(words)),
            "{}: {:?}",
            chosen.display(),
            status(cx)
        );
        assert_eq!(kept(rig), before, "a refusal changes nothing");
    }
}

/// Remove: no question; the folder leaves the config and stays on disk.
fn remove_asks_nothing_and_leaves_the_disk(cx: &mut HeadlessAppContext, rig: &Rig, home: &Path) {
    let github = folder_row_of(cx, rig, ".github/skills");
    folder_click(cx, rig, ("skill-folder-remove", github));
    assert!(kept(rig).iter().all(|(path, _)| path != ".github/skills"));
    let shared = folder_row_of(cx, rig, "~/shared-skills");
    folder_click(cx, rig, ("skill-folder-remove", shared));
    assert!(kept(rig).iter().all(|(path, _)| path != "~/shared-skills"));
    assert!(
        home.join("shared-skills/shared/SKILL.md").exists(),
        "nothing on disk is touched"
    );
    assert!(!listed(cx, rig, "shared"));
}

/// The composer's forms reach the page.
fn the_composers_forms_reach_the_page(cx: &mut HeadlessAppContext, rig: &Rig) {
    rig.press(cx, "escape");
    type_line(cx, rig, "/skills folder add ~/shared-skills");
    assert!(rig.settings_up(cx), "the page opens on the folder");
    assert!(kept(rig).contains(&("~/shared-skills".to_string(), true)));
    rig.press(cx, "escape");
    type_line(cx, rig, "/skills folder off .agents/skills");
    assert!(kept(rig).contains(&(".agents/skills".to_string(), false)));
    assert!(!listed(cx, rig, "ours"));
    rig.press(cx, "escape");
    type_line(cx, rig, "/skills folder remove .agents/skills");
    assert!(
        status(cx).is_some_and(|words| words.contains("/skills folder off")),
        "{:?}",
        status(cx)
    );
    assert!(kept(rig).contains(&(".agents/skills".to_string(), false)));
}

/// Whether the window draws `id`, once the row of the folder `id` names is
/// brought into view: the window finds only what it shows.
fn folder_shows(cx: &mut HeadlessAppContext, rig: &Rig, id: (&'static str, usize)) -> bool {
    reveal(cx, rig, ("skill-folder", id.1), 8.);
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// Click `id` once the row of the folder it names is in view, then draw a
/// frame.
fn folder_click(cx: &mut HeadlessAppContext, rig: &Rig, id: (&'static str, usize)) {
    reveal(cx, rig, ("skill-folder", id.1), 8.);
    cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    rig.frame(cx);
}

/// Whether the page lists the skill `name`.
fn listed(cx: &mut HeadlessAppContext, rig: &Rig, name: &str) -> bool {
    let at = cx.update(|cx| rig.session_view.read(cx).skills_at());
    settings::skills::FoundSkills::read(&rig.saver.config(), at)
        .skills
        .iter()
        .any(|entry| entry.skill.name == name)
}

/// The folders the config keeps, each with whether it is on.
fn kept(rig: &Rig) -> Vec<(String, bool)> {
    use capability_skills::SkillsConfigExt as _;
    rig.saver
        .config()
        .skills_folders()
        .into_iter()
        .map(|folder| (folder.path, folder.on))
        .collect()
}

/// What the sheet's status line says, if anything.
fn status(cx: &mut HeadlessAppContext) -> Option<String> {
    cx.update(|cx| {
        settings::current(cx)
            .and_then(|sheet| sheet.read(cx).status().map(|(_, words)| words.clone()))
    })
}

/// Hand the chooser's answer `path` to the page, as the system's chooser
/// would.
fn pick(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    sheet: &Entity<settings::SettingsSheet>,
    path: Option<std::path::PathBuf>,
) {
    cx.update(|cx| sheet.update(cx, |sheet, cx| sheet.chosen_skills_folder(path, cx)));
    rig.frame(cx);
    rig.frame(cx);
}
