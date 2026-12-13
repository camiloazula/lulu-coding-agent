//! What differs per desktop: what opens where, sounds, the badge, and each system's words.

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
        words(Platform::Windows.edit_file(file, Some(r"C:\Program Files\Notepad++\notepad++.exe"))),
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
