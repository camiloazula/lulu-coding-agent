//! What differs between the desktops the app runs on.
//!
//! The app asks the system for four things that no portable crate does for it:
//! to open a web address or a folder, to open a file in an editor, to play the
//! alert sound, and to show a count on the app's icon. [`Platform`] is plain
//! data, and each of the answers is a pure function of it returning what to
//! run ([`Launch`]), so a test on any host reads what Linux and Windows would
//! run. [`Platform::current`] is the one place the build's target is read;
//! `cfg` attributes stay only where code does not compile elsewhere (the dock
//! tile and the permission request, which are Objective-C).
//!
//! Only macOS has been run. The Linux and Windows rows are written from the
//! tools' own documentation and read by the tests.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use agent::capabilities_core::program_path::no_window;

/// A desktop the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    /// Any other Unix: the freedesktop tools (`xdg-open`, the sound theme).
    Linux,
    Windows,
}

impl Platform {
    /// The platform this build is for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// What the system calls its file manager, for a button that shows a
    /// folder in it.
    #[must_use]
    pub const fn file_manager(self) -> &'static str {
        match self {
            Self::MacOs => "Finder",
            Self::Linux => "file manager",
            Self::Windows => "Explorer",
        }
    }

    /// What Settings › Editor says it takes.
    #[must_use]
    pub const fn editor_words(self) -> &'static str {
        match self {
            Self::MacOs => "The name of an application (Zed, Visual Studio Code) or the path of its bundle; empty opens the default text editor.",
            Self::Linux => "The command of an editor (gedit, code) or its full path; with none named, a file does not open.",
            Self::Windows => "The full path of an editor's .exe (C:\\Program Files\\Notepad++\\notepad++.exe) or a command that is one; empty opens Notepad.",
        }
    }

    /// What the Editor box shows while it is empty.
    #[must_use]
    pub const fn editor_placeholder(self) -> &'static str {
        match self {
            Self::MacOs => "default text editor",
            Self::Linux => "an editor's command",
            Self::Windows => "Notepad",
        }
    }

    /// Whether the app's icon can carry the count of sessions waiting: the
    /// dock tile on macOS. Windows (a taskbar overlay) and Linux (a launcher
    /// entry on some desktops) have no call that needs no new dependency.
    #[must_use]
    pub const fn has_badge(self) -> bool {
        matches!(self, Self::MacOs)
    }

    /// Whether a double click on the title strip does what the system's own
    /// setting for the title bar says (zoom or minimize) rather than zooming.
    #[must_use]
    pub const fn follows_titlebar_setting(self) -> bool {
        matches!(self, Self::MacOs)
    }

    /// Open a web address in the browser. Only `http` and `https` open: a
    /// link in an answer is the model's, and the system's opener would
    /// otherwise start whatever program a scheme names. An address with a
    /// space or a control character is not one (a valid address has none) and
    /// is refused on every platform. On Windows `explorer.exe` parses its own
    /// command line (commas split it; `/root,` and `/select,` are switches
    /// that start programs) and Rust hands it an argument with no space
    /// unquoted, so the comma and the quote are percent-encoded there: it is
    /// the same address, and nothing in it can read as a switch.
    #[must_use]
    pub fn open_url(self, url: &str) -> Option<Launch> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return None;
        }
        if url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
            return None;
        }
        if self == Self::Windows {
            return Some(self.open(url.replace(',', "%2C").replace('"', "%22")));
        }
        Some(self.open(url))
    }

    /// Show a folder in the file manager. On macOS a folder whose name has an
    /// extension (`x.app`, `x.prefPane`) can be a bundle, which `open` would
    /// start rather than show: a plugin or skill folder a repository brings is
    /// named by it, so such a folder is revealed in its parent (`open -R`)
    /// instead, which never runs anything.
    #[must_use]
    pub fn show_folder(self, folder: &Path) -> Launch {
        if self == Self::MacOs && folder.extension().is_some() {
            return Launch::new("open", ["-R".into(), folder.into()]);
        }
        self.open(self.shown(folder))
    }

    /// Open `file` as text, in `editor` when the person named one (Settings ›
    /// Editor), else in the platform's default text editor, so that a file is
    /// read and never run: macOS's `open -t`, Windows's Notepad. Linux has no
    /// such opener (`xdg-open` starts what a file type names, a `.desktop`
    /// file among it), so without an editor it opens nothing.
    #[must_use]
    pub fn edit_file(self, file: &Path, editor: Option<&str>) -> Option<Launch> {
        match (self, editor) {
            (Self::MacOs, Some(editor)) => Some(Launch::new(
                "open",
                ["-a".into(), editor.into(), file.into()],
            )),
            (Self::MacOs, None) => Some(Launch::new("open", ["-t".into(), file.into()])),
            (Self::Linux, Some(editor)) => Some(Launch::new(editor, [file.into()])),
            (Self::Windows, Some(editor)) => Some(Launch::new(editor, [self.shown(file)])),
            (Self::Windows, None) => Some(Launch::new("notepad.exe", [self.shown(file)])),
            (Self::Linux, None) => None,
        }
    }

    /// Open the system's notification settings. macOS opens the pane on the
    /// app's own row, so it needs the bundle id (`None` outside a bundle: no
    /// row to show); Windows opens Settings › Notifications; Linux has no
    /// settings page that every desktop shares.
    #[must_use]
    pub fn notification_settings(self, bundle_id: Option<&str>) -> Option<Launch> {
        match self {
            Self::MacOs => {
                let id = bundle_id?;
                Some(Launch::new(
                    "open",
                    [format!(
                        "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={id}"
                    )
                    .into()],
                ))
            }
            Self::Windows => Some(Launch::new(
                "explorer.exe",
                ["ms-settings:notifications".into()],
            )),
            Self::Linux => None,
        }
    }

    /// The alert sound, as the programs to try in order until one starts.
    #[must_use]
    pub fn chime(self) -> Vec<Launch> {
        match self {
            Self::MacOs => vec![Launch::new(
                "afplay",
                ["/System/Library/Sounds/Glass.aiff".into()],
            )],
            // The freedesktop sound theme's "new message": libcanberra plays
            // it by id, through whichever sound server the desktop runs;
            // `paplay` (PulseAudio, and PipeWire's compatible tool) plays the
            // theme's file when libcanberra's player is not installed.
            Self::Linux => vec![
                Launch::new(
                    "canberra-gtk-play",
                    ["--id".into(), "message-new-instant".into()],
                ),
                Launch::new(
                    "paplay",
                    ["/usr/share/sounds/freedesktop/stereo/message-new-instant.oga".into()],
                ),
            ],
            // The sound the user chose for "Asterisk" in the Sound control
            // panel; the sleep keeps the process alive while it plays.
            Self::Windows => vec![Launch::new(
                "powershell.exe",
                [
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "[System.Media.SystemSounds]::Asterisk.Play(); Start-Sleep -Milliseconds 1500"
                        .into(),
                ],
            )],
        }
    }

    /// `path` as the platform's programs take it. Windows' canonical paths
    /// carry the verbatim prefix (`\\?\C:\work`, `\\?\UNC\host\share`), which
    /// editors and Explorer do not all accept, so it is dropped there; every
    /// other platform leaves a path as it is.
    fn shown(self, path: &Path) -> OsString {
        let Some(text) = path.to_str().filter(|_| self == Self::Windows) else {
            return path.into();
        };
        match text.strip_prefix(r"\\?\UNC\") {
            Some(rest) => format!(r"\\{rest}").into(),
            None => text.strip_prefix(r"\\?\").unwrap_or(text).into(),
        }
    }

    /// The system's opener on one argument: a web address, a folder.
    fn open(self, what: impl Into<OsString>) -> Launch {
        match self {
            Self::MacOs => Launch::new("open", [what.into()]),
            Self::Linux => Launch::new("xdg-open", [what.into()]),
            // `explorer.exe`, not `cmd /c start`, which would read an `&` in
            // an address as a second command. Explorer parses its own
            // command line too: `open_url` keeps a comma out of it.
            Self::Windows => Launch::new("explorer.exe", [what.into()]),
        }
    }
}

/// A program to run and its arguments: what a [`Platform`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: OsString,
    pub args: Vec<OsString>,
}

impl Launch {
    fn new(program: impl Into<OsString>, args: impl IntoIterator<Item = OsString>) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().collect(),
        }
    }
}

/// What a test keeps of the programs the window would start for it, in
/// place of starting them: set as a global, it takes each launch [`run_in`]
/// is handed.
#[derive(Debug, Clone, Default)]
pub struct Launched(pub std::rc::Rc<std::cell::RefCell<Vec<Launch>>>);

impl gpui_kit::Global for Launched {}

/// What the platform's file chooser is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choose {
    /// Files, any number: what Add files or photos attaches.
    Files,
    /// Folders, any number: what Add folder mentions.
    Folders,
}

/// What a test keeps of the choosers the window would open for it, in place
/// of opening them: set as a global, it takes each ask, and the test answers
/// it itself.
#[derive(Debug, Clone, Default)]
pub struct Choosers(pub std::rc::Rc<std::cell::RefCell<Vec<Choose>>>);

impl gpui_kit::Global for Choosers {}

/// [`run`], unless a test set [`Launched`]: then the first of `launches` is
/// kept there and nothing starts.
pub fn run_in(cx: &gpui_kit::App, what: &str, launches: &[Launch]) -> bool {
    if let Some(launched) = cx.try_global::<Launched>() {
        launched.0.borrow_mut().extend(launches.first().cloned());
        return !launches.is_empty();
    }
    run(what, launches)
}

/// Start the first of `launches` that can start, without waiting for it, and
/// say whether one did. What failed is logged, with `what` it was for (a noun
/// phrase): a missing opener or player is the person's system lacking a tool,
/// never a reason to panic. A program that starts and then exits with a
/// failure is logged by its reaper, which is all that waits for it.
pub fn run(what: &str, launches: &[Launch]) -> bool {
    for launch in launches {
        match start(launch) {
            Ok(mut child) => {
                // Reaped off the UI thread. `open`, `xdg-open` and the sound
                // players end by themselves; an editor started directly
                // (Linux, Windows) is waited on for as long as it runs, one
                // parked thread for each file opened in it.
                let program = launch.program.clone();
                let what = what.to_string();
                std::thread::spawn(move || match child.wait() {
                    Ok(status) if status.success() => {}
                    Ok(status) => tracing::warn!(%status, ?program, what, "a program failed"),
                    Err(error) => tracing::warn!(%error, ?program, what, "a program was lost"),
                });
                return true;
            }
            Err(error) => {
                tracing::warn!(%error, program = ?launch.program, what, "a program did not start");
            }
        }
    }
    if launches.is_empty() {
        tracing::warn!(what, "this system has no program for it");
    }
    false
}

/// Play a sound: try each of `launches` in turn, on a thread of its own, until
/// one ends well. Unlike [`run`], a program that starts and then exits with a
/// failure (libcanberra with no sound server, say) is followed by the next.
/// Each player ends with its sound, so the thread is short.
pub fn play(what: &str, launches: Vec<Launch>) {
    let what = what.to_string();
    std::thread::spawn(move || {
        if !try_each(&what, &launches) {
            tracing::warn!(what, "no program played it");
        }
    });
}

/// Run `launches` one after the other, waiting for each, until one exits
/// successfully; whether one did.
fn try_each(what: &str, launches: &[Launch]) -> bool {
    for launch in launches {
        match start(launch).and_then(|mut child| child.wait()) {
            Ok(status) if status.success() => return true,
            Ok(status) => {
                tracing::warn!(%status, program = ?launch.program, what, "a program failed");
            }
            Err(error) => {
                tracing::warn!(%error, program = ?launch.program, what, "a program did not run");
            }
        }
    }
    false
}

/// Start `launch` with no input and no output of its own.
fn start(launch: &Launch) -> std::io::Result<std::process::Child> {
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut command);
    command.spawn()
}

#[cfg(test)]
mod tests;
