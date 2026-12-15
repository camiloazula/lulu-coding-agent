//! Picking the theme: the terminal's reply, `NO_COLOR`, 256 colours, and reading the answer.

use super::*;
use crate::theme::Token;
use agent::config::DiffPalette;
use ratatui::style::Color;

const DARK_REPLY: &str = "\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b[?62;22c";
const LIGHT_REPLY: &str = "\x1b]11;rgb:fbfb/fafa/f7f7\x07\x1b[?1;2c";
const WITH_COLOUR: TerminalFacts = TerminalFacts {
    no_color: false,
    truecolor: true,
    is_terminal: true,
};

fn auto() -> UiSettings {
    UiSettings::default()
}

fn vars(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    }
}

#[test]
fn a_light_reply_picks_the_light_tokens() {
    let theme = detect(&auto(), WITH_COLOUR, |_| Some(LIGHT_REPLY.into()));
    assert_eq!(
        theme,
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard)
    );
    assert_eq!(theme.accent, Color::Rgb(0xB6, 0x3C, 0x0A));
}

#[test]
fn a_dark_reply_picks_the_dark_tokens() {
    let theme = detect(&auto(), WITH_COLOUR, |_| Some(DARK_REPLY.into()));
    assert_eq!(
        theme,
        Theme::new(Background::Dark, Depth::TrueColor, DiffPalette::Standard)
    );
    assert_eq!(theme.accent, Color::Rgb(0xFF, 0x70, 0x33));
}

#[test]
fn no_reply_means_dark_and_the_query_gets_the_timeout() {
    let mut asked = None;
    let theme = detect(&auto(), WITH_COLOUR, |timeout| {
        asked = Some(timeout);
        None
    });
    assert_eq!(asked, Some(Duration::from_millis(100)));
    assert_eq!(theme, Theme::default());
    // A terminal that answers only the DA1 request is "no reply" too.
    let theme = detect(&auto(), WITH_COLOUR, |_| Some("\x1b[?62c".into()));
    assert_eq!(theme, Theme::default());
}

#[test]
fn no_color_paints_nothing_and_asks_nothing() {
    let terminal =
        TerminalFacts::from_vars(vars(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]), true);
    assert!(terminal.no_color);
    let theme = detect(&auto(), terminal, |_| panic!("NO_COLOR must not query"));
    for token in Token::ALL {
        assert_eq!(theme.get(token), Color::Reset, "{}", token.as_str());
    }
    // An empty NO_COLOR does not count (no-color.org).
    assert!(!TerminalFacts::from_vars(vars(&[("NO_COLOR", "")]), true).no_color);
}

#[test]
fn without_truecolor_the_256_colour_values_are_used() {
    for colorterm in [&[][..], &[("COLORTERM", "yes")][..]] {
        let terminal = TerminalFacts::from_vars(vars(colorterm), true);
        let theme = detect(&auto(), terminal, |_| Some(DARK_REPLY.into()));
        assert_eq!(theme.accent, Color::Indexed(202));
        assert_eq!(theme.diff_add_word, Color::Indexed(22));
        // A null 256-colour value leaves that background unpainted.
        assert_eq!(theme.diff_add, Color::Reset);
    }
    assert!(TerminalFacts::from_vars(vars(&[("COLORTERM", "truecolor")]), true).truecolor);
    assert!(TerminalFacts::from_vars(vars(&[("COLORTERM", "24bit")]), true).truecolor);
}

#[test]
fn a_set_theme_or_a_pipe_never_queries() {
    for (choice, mode) in [
        (ThemeChoice::Dark, Background::Dark),
        (ThemeChoice::Light, Background::Light),
    ] {
        let ui = UiSettings {
            theme: Some(choice),
            diff_palette: None,
        };
        let theme = detect(&ui, WITH_COLOUR, |_| panic!("{choice:?} must not query"));
        assert_eq!(
            theme,
            Theme::new(mode, Depth::TrueColor, DiffPalette::Standard)
        );
    }
    let piped = TerminalFacts {
        is_terminal: false,
        ..WITH_COLOUR
    };
    let theme = detect(&auto(), piped, |_| panic!("stdout is not a terminal"));
    assert_eq!(theme, Theme::default());
}

#[test]
fn the_diff_palette_setting_swaps_only_the_diff_tokens() {
    let ui = UiSettings {
        theme: Some(ThemeChoice::Dark),
        diff_palette: Some(DiffPalette::ColourBlindSafe),
    };
    let safe = detect(&ui, WITH_COLOUR, |_| None);
    let standard = Theme::default();
    assert_eq!(safe.sign_add, Color::Rgb(0x86, 0xAA, 0xF5));
    for token in Token::ALL {
        let is_diff = token.as_str().starts_with("diff_") || token.as_str().starts_with("sign_");
        assert_eq!(
            safe.get(token) != standard.get(token),
            is_diff,
            "{}",
            token.as_str()
        );
    }
}

#[test]
fn luminance_reads_every_reply_form() {
    let full = background_luminance("\x1b]11;rgb:ffff/ffff/ffff\x07").unwrap();
    assert!((full - 1.0).abs() < 1e-9);
    let short = background_luminance("\x1b]11;rgb:f/f/f\x1b\\").unwrap();
    assert!((short - 1.0).abs() < 1e-9);
    let black = background_luminance("\x1b]11;rgba:0000/0000/0000/ffff\x07").unwrap();
    assert!(black.abs() < 1e-9);
    // Unterminated, malformed or absent answers are no answer.
    assert_eq!(background_luminance("\x1b]11;rgb:ffff/ffff/ffff"), None);
    assert_eq!(background_luminance("\x1b]11;rgb:zz/00/00\x07"), None);
    assert_eq!(background_luminance("\x1b]11;rgb:00000/0/0\x07"), None);
    assert_eq!(background_luminance("\x1b[?62c"), None);
}

#[cfg(unix)]
#[test]
fn the_da1_answer_ends_the_read() {
    assert!(answered_device_attributes(
        b"\x1b]11;rgb:0/0/0\x07\x1b[?62;22c"
    ));
    assert!(!answered_device_attributes(
        b"\x1b]11;rgb:0/0/0\x07\x1b[?62;2"
    ));
    assert!(!answered_device_attributes(b""));
}

/// The exchange itself, against a socket pair standing in for the tty
/// (and, on macOS, a device poll cannot wait on).
#[cfg(unix)]
mod exchange {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use super::super::query_background;
    use super::LIGHT_REPLY;

    const QUERY: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";

    /// A terminal that reads the query, waits `delay`, answers, hangs up
    /// and hands back the query it read.
    fn terminal(delay: Duration) -> (UnixStream, JoinHandle<Vec<u8>>) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let answering = std::thread::spawn(move || {
            let mut query = [0_u8; 64];
            let read = theirs.read(&mut query).unwrap();
            std::thread::sleep(delay);
            theirs.write_all(LIGHT_REPLY.as_bytes()).unwrap();
            query[..read].to_vec()
        });
        (ours, answering)
    }

    #[test]
    fn a_prompt_answer_is_read_up_to_the_da1_reply() {
        let (mut tty, answering) = terminal(Duration::ZERO);
        let reply = query_background(&mut tty, Duration::from_secs(1), Duration::from_secs(2));
        assert_eq!(reply.as_deref(), Some(LIGHT_REPLY));
        assert_eq!(answering.join().unwrap(), QUERY);
    }

    #[test]
    fn a_late_answer_is_swallowed_and_does_not_count() {
        let (mut tty, answering) = terminal(Duration::from_millis(150));
        let reply = query_background(&mut tty, Duration::from_millis(20), Duration::from_secs(2));
        answering.join().unwrap();
        assert_eq!(reply.as_deref(), Some(""), "past the timeout is no reply");
        // Nothing of the answer is left for the input to read as keys:
        // the end closed (0) or, if the close has not landed yet under
        // load, nothing to read (`WouldBlock`); never a byte.
        tty.set_nonblocking(true).unwrap();
        match tty.read(&mut [0_u8; 64]) {
            Ok(0) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            left => panic!("the answer was left to read: {left:?}"),
        }
    }

    #[test]
    fn a_silent_terminal_costs_the_drain_limit_and_is_no_reply() {
        let (mut tty, _silent) = UnixStream::pair().unwrap();
        let start = Instant::now();
        let reply = query_background(
            &mut tty,
            Duration::from_millis(20),
            Duration::from_millis(200),
        );
        assert_eq!(reply.as_deref(), Some(""));
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(200), "{waited:?}");
        assert!(waited < Duration::from_secs(2), "{waited:?}");
    }

    /// macOS cannot poll most devices (the `/dev/tty` alias among them):
    /// poll answers `NVAL` at once, and a read there must not happen.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_device_poll_cannot_wait_on_is_no_reply_at_once() {
        let mut device = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/zero")
            .unwrap();
        let start = Instant::now();
        let reply = query_background(
            &mut device,
            Duration::from_millis(200),
            Duration::from_secs(2),
        );
        assert_eq!(reply, None);
        let waited = start.elapsed();
        assert!(waited < Duration::from_millis(200), "{waited:?}");
    }
}

/// The exchange on a real pseudo-terminal: lulu holds the slave, in raw
/// mode, and the test answers from the master, as a terminal would.
#[cfg(unix)]
mod pty_exchange {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    use rustix::fs::{open, Mode, OFlags};
    use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
    use rustix::termios::{tcgetattr, tcsetattr, OptionalActions};

    use super::super::query_background;
    use super::LIGHT_REPLY;

    const QUERY: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";

    /// A pseudo-terminal: its master, and its slave in raw mode.
    fn pty() -> (File, File) {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let name = ptsname(&master, Vec::new()).unwrap();
        let slave = open(
            name.as_c_str(),
            OFlags::RDWR | OFlags::NOCTTY,
            Mode::empty(),
        )
        .unwrap();
        let mut termios = tcgetattr(&slave).unwrap();
        termios.make_raw();
        tcsetattr(&slave, OptionalActions::Now, &termios).unwrap();
        (File::from(master), File::from(slave))
    }

    /// A terminal on `master` that reads the query, waits `delay` and
    /// answers. It hands back the query and the master, which stays open
    /// until joined (a closed master is a hang-up, not silence).
    fn terminal(mut master: File, delay: Duration) -> JoinHandle<(Vec<u8>, File)> {
        std::thread::spawn(move || {
            let mut query = vec![0_u8; QUERY.len()];
            master.read_exact(&mut query).unwrap();
            std::thread::sleep(delay);
            master.write_all(LIGHT_REPLY.as_bytes()).unwrap();
            (query, master)
        })
    }

    /// Whether `tty` has input waiting.
    fn pending(tty: &File) -> bool {
        let mut fds = [PollFd::new(tty, PollFlags::IN)];
        poll(&mut fds, Some(&Timespec::default())).unwrap() > 0
    }

    #[test]
    fn a_prompt_answer_is_read_up_to_the_da1_reply() {
        let (master, mut tty) = pty();
        let answering = terminal(master, Duration::ZERO);
        let reply = query_background(&mut tty, Duration::from_secs(1), Duration::from_secs(2));
        assert_eq!(reply.as_deref(), Some(LIGHT_REPLY));
        let (query, _master) = answering.join().unwrap();
        assert_eq!(query, QUERY);
        assert!(!pending(&tty));
    }

    #[test]
    fn a_late_answer_is_swallowed_and_does_not_count() {
        let (master, mut tty) = pty();
        let answering = terminal(master, Duration::from_millis(150));
        let start = Instant::now();
        let reply = query_background(&mut tty, Duration::from_millis(20), Duration::from_secs(2));
        let waited = start.elapsed();
        let (query, _master) = answering.join().unwrap();
        assert_eq!(query, QUERY);
        assert_eq!(reply.as_deref(), Some(""), "past the timeout is no reply");
        assert!(waited >= Duration::from_millis(150), "{waited:?}");
        // Nothing of the answer is left for the input to read as keys.
        assert!(!pending(&tty));
    }

    #[test]
    fn a_silent_terminal_costs_the_drain_limit_and_is_no_reply() {
        let (_master, mut tty) = pty();
        let start = Instant::now();
        let reply = query_background(
            &mut tty,
            Duration::from_millis(20),
            Duration::from_millis(200),
        );
        assert_eq!(reply.as_deref(), Some(""));
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(200), "{waited:?}");
        assert!(waited < Duration::from_secs(2), "{waited:?}");
    }
}
