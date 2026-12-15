//! The words for a project's entries and folders, and the project report.

use super::folder;

/// A project of the user's config, as a notice names it: by its name
/// (`"lulu"`), or by its place in the list, counted from 1, when it has none
/// (`number 2`). The name is from a file, so a client passes the words
/// through its sanitiser.
#[must_use]
pub fn project_entry(name: &str, position: usize) -> String {
    let name = name.trim();
    if name.is_empty() {
        format!("number {position}")
    } else {
        format!("\"{name}\"")
    }
}

/// Why a project cannot be used: its name is empty. This and the clauses below
/// are what follows the colon of [`project_skipped`] and [`project_not_saved`],
/// one set of words for the entry skipped at start and the one the app's
/// dialog refuses to save.
pub const PROJECT_NO_NAME: &str = "it has no name";

/// Why a project cannot be used: it lists no folder.
pub const PROJECT_NO_FOLDERS: &str = "it has no folders";

/// Why a project cannot be used: a folder is not an absolute path (an empty
/// one is said as such, not as a blank).
#[must_use]
pub fn project_relative_folder(folder: &str) -> String {
    if folder.is_empty() {
        "it lists an empty folder".to_string()
    } else {
        format!("{folder} is not an absolute path")
    }
}

/// Why a project cannot be saved: a folder is not a folder on this machine (a
/// file, or not there).
#[must_use]
pub fn project_not_a_folder(folder: &str) -> String {
    format!("{folder} is not a folder")
}

/// Why a project cannot be used: an earlier project (`entry`, as
/// [`project_entry`] names it) has the same primary folder, and one folder
/// finds one project.
#[must_use]
pub fn project_primary_taken(folder: &str, entry: &str) -> String {
    format!("{folder} is already the primary folder of project {entry}")
}

/// The notice for a project the SDK skips: `Project "lulu" in your config is
/// skipped: it has no folders.`
#[must_use]
pub fn project_skipped(entry: &str, why: &str) -> String {
    format!("Project {entry} in your config is skipped: {why}.")
}

/// A project that is not saved, for `why` (one of the clauses above): `The
/// project is not saved: it has no name.`
#[must_use]
pub fn project_not_saved(why: &str) -> String {
    format!("The project is not saved: {why}.")
}

/// Said after a project refused for a folder that is not on this machine: the
/// file keeps such an entry (a disk not mounted), the app's dialog does not.
pub const PROJECT_EDIT_IN_FILE: &str =
    "A folder that is not there today can be kept in projects: in your config.yaml.";

/// The user's config file could not be written, for `why` (the writer's
/// words; control characters a path may hold are left out): `Could not save
/// the config: …`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn config_not_saved(why: &str) -> String {
    let why: String = why.chars().filter(|c| !c.is_control()).collect();
    format!("Could not save the config: {why}")
}

/// Said in the session in front once a project is saved: a running agent's
/// folders were fixed when its session started, so the sources reach the
/// sessions started after. `Saved project "lulu". Its folders apply to new
/// sessions.` The name is the user's, so a client passes the words through
/// its sanitiser.
#[must_use]
pub fn project_saved(name: &str) -> String {
    format!(
        "Saved project \"{}\". Its folders apply to new sessions.",
        name.trim()
    )
}

/// A project removal named a primary folder no project has.
#[must_use]
pub fn project_not_found(folder: &str) -> String {
    format!("No project has {folder} as its primary folder.")
}

/// Why a project cannot be saved: a folder is listed twice.
#[must_use]
pub fn project_duplicate_folder(folder: &str) -> String {
    format!("{folder} is listed twice")
}

/// Why a project cannot be saved: the primary folder is listed again as a
/// source.
#[must_use]
pub fn project_primary_as_source(folder: &str) -> String {
    format!("{folder} is the primary folder, which is not a source as well")
}

/// Why a project cannot be saved: `inner` is a folder inside `outer`, which
/// the project lists as well, so a search would find each hit in it twice.
#[must_use]
pub fn project_nested_folder(inner: &str, outer: &str) -> String {
    format!("{inner} is inside {outer}, which the project lists too")
}

/// Why a source cannot be removed: the project does not list the folder.
#[must_use]
pub fn project_not_a_source(folder: &str) -> String {
    format!("{folder} is not a source folder of this project")
}

/// Why a source cannot be removed: the folder is the project's primary.
#[must_use]
pub fn project_remove_primary(folder: &str) -> String {
    format!("{folder} is the primary folder, which stays with the project")
}

/// What `/project` takes.
pub const PROJECT_USAGE: &str =
    "Usage: /project, /project add <path>, /project remove <path> or /project new <name>";

/// `/project add`, `remove` or `new` has saved the project `name`: a running
/// session works in the folders it started with, so these reach the next
/// start. The name is the user's, so a client passes the words through its
/// sanitiser.
#[must_use]
pub fn project_saved_restart(name: &str) -> String {
    format!(
        "Saved project \"{}\". Restart lulu to use its folders.",
        name.trim()
    )
}

/// `/project`: the project's name, primary and sources, then the folders in
/// effect when the session started with others than a start now would give
/// (`saved`: the saved ones, the session's own folder first). `home` shortens
/// the paths ([`folder`]).
#[must_use]
pub fn project_report(
    name: &str,
    defined: bool,
    folders: &[std::path::PathBuf],
    saved: &[std::path::PathBuf],
    in_effect: &[std::path::PathBuf],
    home: Option<&std::path::Path>,
) -> String {
    let mut lines = vec![if defined {
        format!("Project: {name}")
    } else {
        format!("Project: {name} (this folder alone; nothing is saved for it)")
    }];
    if let Some((primary, sources)) = folders.split_first() {
        lines.push(format!("Primary folder: {}", folder(primary, home)));
        lines.push(if sources.is_empty() {
            "Source folders: none".to_string()
        } else {
            let named: Vec<String> = sources.iter().map(|path| folder(path, home)).collect();
            format!("Source folders: {}", named.join(", "))
        });
    }
    if !in_effect.is_empty() && !same_folders(saved, in_effect) {
        lines.push(format!(
            "In effect in this session: {}",
            in_effect
                .iter()
                .map(|path| folder(path, home))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push("Restart lulu to use the saved folders.".to_string());
    }
    if !defined {
        lines.push(
            "Add a folder with /project add <path>, or name this project with /project new <name>."
                .to_string(),
        );
    }
    lines.join("\n")
}

/// Whether two lists of folders hold the same folders, in any order.
fn same_folders(saved: &[std::path::PathBuf], in_effect: &[std::path::PathBuf]) -> bool {
    saved.len() == in_effect.len()
        && saved.iter().all(|path| {
            in_effect
                .iter()
                .any(|other| crate::sessions::worktree::same_folder(path, other))
        })
}

/// `/project` typed in the app with words after it: the app has no `add` or
/// `remove`, its dialog does them.
pub const PROJECT_IN_APP: &str =
    "In the app, /project opens the project dialog; add and remove folders there.";

/// A skill or plugin command is named `project`, a name `/project` keeps for
/// itself: the command is not offered.
pub const PROJECT_COMMAND_HIDDEN: &str =
    "A skill or plugin command named /project is hidden: /project is lulu's own.";
