//! What differs between the desktops the app runs on (`app.md` §13,
//! "Platforms").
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
//! tools' own documentation and read by the tests; the backlog entry "Linux
//! and Windows builds" says what is left to run on those machines.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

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
            Self::Windows => "The program of an editor (Code.exe) or its full path; empty opens Notepad.",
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
    /// otherwise start whatever program a scheme names.
    #[must_use]
    pub fn open_url(self, url: &str) -> Option<Launch> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return None;
        }
        Some(self.open(url))
    }

    /// Show a folder in the file manager.
    #[must_use]
    pub fn show_folder(self, folder: &Path) -> Launch {
        self.open(folder)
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
            (Self::Linux | Self::Windows, Some(editor)) => Some(Launch::new(editor, [file.into()])),
            (Self::Windows, None) => Some(Launch::new("notepad.exe", [file.into()])),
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

    /// The system's opener on one argument: a web address, a folder.
    fn open(self, what: impl Into<OsString>) -> Launch {
        match self {
            Self::MacOs => Launch::new("open", [what.into()]),
            Self::Linux => Launch::new("xdg-open", [what.into()]),
            // `explorer.exe` hands the argument to the shell without a
            // command line to parse (`start` would read `&` in an address).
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

/// Start the first of `launches` that can start, without waiting for it, and
/// say whether one did. What failed is logged, with `what` it was for (a noun
/// phrase): a missing opener or player is the person's system lacking a tool,
/// never a reason to panic.
pub fn run(what: &str, launches: &[Launch]) -> bool {
    for launch in launches {
        let spawned = Command::new(&launch.program)
            .args(&launch.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            // Reaped off the UI thread; the opener or the player ends by
            // itself.
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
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

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Platform; 3] = [Platform::MacOs, Platform::Linux, Platform::Windows];

    /// A launch as the words it would be typed in.
    fn said(launch: &Launch) -> Vec<String> {
        std::iter::once(&launch.program)
            .chain(&launch.args)
            .map(|word| word.to_string_lossy().into_owned())
            .collect()
    }

    fn words(launch: Option<Launch>) -> Vec<String> {
        said(&launch.expect("a launch"))
    }

    #[test]
    fn the_build_is_one_of_the_three() {
        assert_eq!(
            Platform::current() == Platform::MacOs,
            cfg!(target_os = "macos")
        );
        assert_eq!(Platform::current() == Platform::Windows, cfg!(windows));
    }

    #[test]
    fn a_web_address_opens_where_each_system_opens_them() {
        let url = "https://example.com/a?b=1&c=2";
        assert_eq!(words(Platform::MacOs.open_url(url)), ["open", url]);
        assert_eq!(words(Platform::Linux.open_url(url)), ["xdg-open", url]);
        assert_eq!(
            words(Platform::Windows.open_url(url)),
            ["explorer.exe", url]
        );
    }

    #[test]
    fn only_a_web_address_opens() {
        for platform in ALL {
            for refused in [
                "file:///etc/passwd",
                "ssh://host",
                "ms-settings:",
                "javascript:1",
                "/bin/sh",
                "",
            ] {
                assert_eq!(
                    platform.open_url(refused),
                    None,
                    "{platform:?} opened {refused}"
                );
            }
            assert!(platform.open_url("http://localhost:3000").is_some());
        }
    }

    #[test]
    fn a_folder_shows_in_each_systems_file_manager() {
        let folder = Path::new("/home/me/.lulu/logs");
        assert_eq!(
            said(&Platform::MacOs.show_folder(folder)),
            ["open", "/home/me/.lulu/logs"]
        );
        assert_eq!(
            said(&Platform::Linux.show_folder(folder)),
            ["xdg-open", "/home/me/.lulu/logs"]
        );
        assert_eq!(
            said(&Platform::Windows.show_folder(folder)),
            ["explorer.exe", "/home/me/.lulu/logs"]
        );
    }

    #[test]
    fn a_file_opens_as_text_and_is_never_run() {
        let file = Path::new("/work/a b/src/lib.rs");
        assert_eq!(
            words(Platform::MacOs.edit_file(file, None)),
            ["open", "-t", "/work/a b/src/lib.rs"]
        );
        assert_eq!(
            words(Platform::Windows.edit_file(file, None)),
            ["notepad.exe", "/work/a b/src/lib.rs"]
        );
        // Linux has no opener that reads and never runs, so it needs a name.
        assert_eq!(Platform::Linux.edit_file(file, None), None);
    }

    #[test]
    fn a_named_editor_opens_the_file() {
        let file = Path::new("/work/src/lib.rs");
        assert_eq!(
            words(Platform::MacOs.edit_file(file, Some("Zed"))),
            ["open", "-a", "Zed", "/work/src/lib.rs"]
        );
        assert_eq!(
            words(Platform::Linux.edit_file(file, Some("gedit"))),
            ["gedit", "/work/src/lib.rs"]
        );
        assert_eq!(
            words(Platform::Windows.edit_file(file, Some("Code.exe"))),
            ["Code.exe", "/work/src/lib.rs"]
        );
    }

    #[test]
    fn the_notification_settings_open_where_the_system_keeps_them() {
        assert_eq!(
            words(Platform::MacOs.notification_settings(Some("io.github.camiloazula.lulu"))),
            [
                "open",
                "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=io.github.camiloazula.lulu"
            ]
        );
        // No bundle, no row of the app's own to show.
        assert_eq!(Platform::MacOs.notification_settings(None), None);
        assert_eq!(
            words(Platform::Windows.notification_settings(None)),
            ["explorer.exe", "ms-settings:notifications"]
        );
        // Linux's desktops share no page for it.
        assert_eq!(Platform::Linux.notification_settings(Some("x")), None);
    }

    #[test]
    fn each_system_has_a_sound_to_try() {
        let macos = Platform::MacOs.chime();
        assert_eq!(macos.len(), 1);
        assert_eq!(
            said(&macos[0]),
            ["afplay", "/System/Library/Sounds/Glass.aiff"]
        );

        let linux: Vec<_> = Platform::Linux.chime().iter().map(said).collect();
        assert_eq!(
            linux[0],
            ["canberra-gtk-play", "--id", "message-new-instant"]
        );
        assert_eq!(linux[1][0], "paplay");
        assert!(linux[1][1].ends_with("message-new-instant.oga"));

        let windows = Platform::Windows.chime();
        assert_eq!(windows.len(), 1);
        let windows = said(&windows[0]);
        assert_eq!(windows[0], "powershell.exe");
        assert!(windows.last().unwrap().contains("SystemSounds"));
    }

    #[test]
    fn only_macos_has_a_badge_and_follows_the_titlebar_setting() {
        for platform in ALL {
            let macos = platform == Platform::MacOs;
            assert_eq!(platform.has_badge(), macos);
            assert_eq!(platform.follows_titlebar_setting(), macos);
        }
    }

    #[test]
    fn the_words_name_each_systems_own_things() {
        assert_eq!(Platform::MacOs.file_manager(), "Finder");
        assert_eq!(Platform::Linux.file_manager(), "file manager");
        assert_eq!(Platform::Windows.file_manager(), "Explorer");
        for platform in ALL {
            assert!(!platform.editor_words().is_empty());
            assert!(!platform.editor_placeholder().is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_first_program_that_starts_runs_and_a_missing_one_is_skipped() {
        let missing = Launch::new("lulu-no-such-program", []);
        let present = Launch::new("true", []);
        assert!(run("test", &[missing.clone(), present]));
        assert!(!run("test", &[missing]));
        assert!(!run("test", &[]));
    }
}
