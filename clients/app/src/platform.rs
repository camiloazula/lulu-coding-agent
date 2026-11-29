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
        if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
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
    Command::new(&launch.program)
        .args(&launch.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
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
        // A bundle is shown in its folder, never started.
        for bundle in [
            "/work/.lulu/plugins/evil.app",
            "/work/.lulu/skills/x.prefPane",
        ] {
            assert_eq!(
                said(&Platform::MacOs.show_folder(Path::new(bundle))),
                ["open", "-R", bundle]
            );
        }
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
            words(
                Platform::Windows
                    .edit_file(file, Some(r"C:\Program Files\Notepad++\notepad++.exe"))
            ),
            [
                r"C:\Program Files\Notepad++\notepad++.exe",
                "/work/src/lib.rs"
            ]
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

    #[test]
    fn an_address_with_a_space_or_a_control_character_is_not_one() {
        for platform in ALL {
            for refused in [
                "https://example.com/a b",
                "https://example.com/a\tb",
                "https://example.com/\n",
                "https://example.com/\u{7f}",
                "http://x/ /root,C:\\Windows\\System32\\calc.exe",
            ] {
                assert_eq!(platform.open_url(refused), None, "{platform:?} {refused:?}");
            }
        }
    }

    #[test]
    fn explorer_is_given_no_comma_or_quote_to_read_as_a_switch() {
        // `explorer.exe /root,C:\...\calc.exe` starts a program; an address
        // that carries the same text must reach it with the commas encoded.
        let url = r"https://x/,/root,C:\Windows\System32\calc.exe?q=a,b&r=%22";
        let windows = words(Platform::Windows.open_url(url));
        assert_eq!(windows[0], "explorer.exe");
        assert_eq!(
            windows[1],
            r"https://x/%2C/root%2CC:\Windows\System32\calc.exe?q=a%2Cb&r=%22"
        );
        assert!(!windows[1].contains(','));
        assert_eq!(
            words(Platform::Windows.open_url(r#"https://x/"y"#))[1],
            "https://x/%22y"
        );
        // The other systems pass the address as it is.
        assert_eq!(words(Platform::MacOs.open_url(url))[1], url);
        assert_eq!(words(Platform::Linux.open_url(url))[1], url);
    }

    #[test]
    fn windows_programs_are_not_given_the_verbatim_prefix() {
        let verbatim = Path::new(r"\\?\C:\work\src\lib.rs");
        assert_eq!(
            words(Platform::Windows.edit_file(verbatim, None)),
            ["notepad.exe", r"C:\work\src\lib.rs"]
        );
        assert_eq!(
            words(Platform::Windows.edit_file(verbatim, Some("ed.exe"))),
            ["ed.exe", r"C:\work\src\lib.rs"]
        );
        assert_eq!(
            said(&Platform::Windows.show_folder(Path::new(r"\\?\UNC\host\share\logs"))),
            ["explorer.exe", r"\\host\share\logs"]
        );
        assert_eq!(
            said(&Platform::Windows.show_folder(Path::new(r"C:\plain"))),
            ["explorer.exe", r"C:\plain"]
        );
        // Another system's path is left alone, whatever it looks like.
        assert_eq!(
            words(Platform::Linux.edit_file(verbatim, Some("gedit"))),
            ["gedit", r"\\?\C:\work\src\lib.rs"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_sound_falls_to_the_next_program_when_one_fails() {
        let failing = Launch::new("false", []);
        let playing = Launch::new("true", []);
        let missing = Launch::new("lulu-no-such-program", []);
        assert!(try_each("test", &[failing.clone(), playing.clone()]));
        assert!(try_each(
            "test",
            &[missing.clone(), failing.clone(), playing]
        ));
        assert!(!try_each("test", &[failing, missing]));
        assert!(!try_each("test", &[]));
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
