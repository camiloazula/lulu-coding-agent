//! How a program is started by the name a user wrote: looked for on `PATH`
//! as Windows spells it, and with no console window of its own there.

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

/// The endings of the files Windows starts, out of those `PATHEXT` may list:
/// a script of another kind needs its interpreter named.
const STARTABLE: [&str; 4] = [".com", ".exe", ".bat", ".cmd"];

/// The file the bare name `name` names on `path`, as Windows looks for it: in
/// each absolute folder of `path` in turn, with each ending of `pathext` in
/// its order (all of [`STARTABLE`] when there is no `pathext`), or as written
/// when it already has one. `None` for a name with a folder or a drive, and
/// when no folder holds it.
pub fn program_on_path(
    name: &str,
    path: Option<&OsStr>,
    pathext: Option<&OsStr>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let mut parts = Path::new(name).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let endings: Vec<String> = if STARTABLE.iter().any(|ending| lower.ends_with(ending)) {
        vec![String::new()]
    } else {
        pathext
            .and_then(OsStr::to_str)
            .filter(|listed| !listed.is_empty())
            .map_or_else(|| STARTABLE.join(";"), str::to_ascii_lowercase)
            .split(';')
            .filter(|ending| STARTABLE.contains(ending))
            .map(str::to_string)
            .collect()
    };
    std::env::split_paths(path?)
        .filter(|folder| folder.is_absolute())
        .find_map(|folder| {
            endings
                .iter()
                .map(|ending| folder.join(format!("{name}{ending}")))
                .find(|file| is_file(file))
        })
}

/// What to start for the program `name`, looked for on the `path` its child
/// gets: on Windows the file found there (`npx` is `npx.cmd`, which `Command`
/// does not look for). Anywhere else, and when none is found, `name` as
/// written.
#[must_use]
pub fn program_to_start(name: &str, path: Option<&OsStr>) -> OsString {
    if cfg!(windows) {
        let pathext = std::env::var_os("PATHEXT");
        if let Some(file) = program_on_path(name, path, pathext.as_deref(), Path::is_file) {
            return file.into_os_string();
        }
    }
    name.into()
}

/// The `relative` path of a program in `folder`, with the system's ending for
/// one (`.exe` on Windows) when only the file so named is there. The same
/// path where programs have no ending.
#[must_use]
pub fn program_file(folder: &Path, relative: &str) -> String {
    let ended = format!("{relative}{}", std::env::consts::EXE_SUFFIX);
    if !folder.join(relative).exists() && folder.join(&ended).is_file() {
        ended
    } else {
        relative.to_string()
    }
}

/// The `CreateProcess` flag that gives a child no console window of its own.
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Start `command`'s program with no console window of its own on Windows,
/// where one would flash up from the app. Nothing elsewhere.
pub fn no_window(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Keep the programs `command`'s child starts by name out of the folder it
/// starts in. On Windows `cmd.exe`, which runs every `.cmd` (`npx`, a package
/// manager's shims), looks there before `PATH`, so a `node.exe` planted in the
/// workspace would run; this variable stops it, for what the child starts too.
/// Nothing elsewhere.
pub fn no_current_folder_search(command: &mut std::process::Command) {
    if cfg!(windows) {
        command.env("NoDefaultCurrentDirectoryInExePath", "1");
    }
}

#[cfg(test)]
mod tests;
