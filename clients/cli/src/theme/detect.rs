//! Picking the theme at start-up: `ui.theme`, the terminal's background
//! (an OSC 11 query), its colour depth (`COLORTERM`) and `NO_COLOR`.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::time::Duration;

use agent::config::{ThemeChoice, UiSettings};

use super::{Depth, Mode, Theme};

/// How long `auto` waits for the terminal to say what its background is.
pub(crate) const BACKGROUND_TIMEOUT: Duration = Duration::from_millis(100);

/// What start-up knows about the terminal it draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Terminal {
    /// `NO_COLOR` is set (and not empty): paint nothing.
    pub(crate) no_color: bool,
    /// `COLORTERM` is `truecolor` or `24bit`.
    pub(crate) truecolor: bool,
    /// Stdout is a terminal, so it can be asked about its background.
    pub(crate) is_terminal: bool,
}

impl Terminal {
    pub(crate) fn from_env() -> Self {
        Self::from_vars(
            |name| std::env::var_os(name),
            std::io::stdout().is_terminal(),
        )
    }

    fn from_vars(var: impl Fn(&str) -> Option<OsString>, is_terminal: bool) -> Self {
        Self {
            no_color: var("NO_COLOR").is_some_and(|value| !value.is_empty()),
            truecolor: var("COLORTERM")
                .is_some_and(|value| matches!(value.to_str(), Some("truecolor" | "24bit"))),
            is_terminal,
        }
    }

    fn depth(self) -> Depth {
        if self.no_color {
            Depth::None
        } else if self.truecolor {
            Depth::TrueColor
        } else {
            Depth::Ansi256
        }
    }
}

/// The theme for `ui` on `terminal`. `ask_background` sends the OSC 11 query
/// and returns what the terminal replied within the timeout it is given; it
/// is only called for `ui.theme: auto`, with colour, on a terminal. A light
/// reply picks the light tokens; a dark reply, or none, the dark ones.
pub(crate) fn detect(
    ui: &UiSettings,
    terminal: Terminal,
    ask_background: impl FnOnce(Duration) -> Option<String>,
) -> Theme {
    let depth = terminal.depth();
    let mode = match ui.theme() {
        ThemeChoice::Dark => Mode::Dark,
        ThemeChoice::Light => Mode::Light,
        ThemeChoice::Auto if depth == Depth::None || !terminal.is_terminal => Mode::Dark,
        ThemeChoice::Auto => ask_background(BACKGROUND_TIMEOUT)
            .as_deref()
            .and_then(background_luminance)
            .map_or(Mode::Dark, |luminance| {
                if luminance > 0.5 {
                    Mode::Light
                } else {
                    Mode::Dark
                }
            }),
    };
    Theme::new(mode, depth, ui.diff_palette())
}

/// The luminance (0 to 1) of the background in an OSC 11 reply,
/// `ESC ] 11 ; rgb:RRRR/GGGG/BBBB` ended by `BEL` or `ESC \`, or `None` when
/// `reply` holds no complete one. Channels may have 1 to 4 hex digits.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn background_luminance(reply: &str) -> Option<f64> {
    let (_, answer) = reply.split_once("\x1b]11;")?;
    let end = answer.find(['\x07', '\x1b'])?;
    let answer = &answer[..end];
    let channels = answer
        .strip_prefix("rgb:")
        .or_else(|| answer.strip_prefix("rgba:"))?;
    let mut values = channels.split('/').map(channel);
    let (r, g, b) = (values.next()??, values.next()??, values.next()??);
    Some(0.2126 * r + 0.7152 * g + 0.0722 * b)
}

/// One colour channel scaled to 0..=1: `f` and `ffff` are both full.
fn channel(hex: &str) -> Option<f64> {
    if !(1..=4).contains(&hex.len()) {
        return None;
    }
    let value = u16::from_str_radix(hex, 16).ok()?;
    let max = (1_u32 << (4 * hex.len())) - 1;
    Some(f64::from(value) / f64::from(max))
}

/// Ask the terminal for its background. Needs raw mode (the reply must not
/// wait for a newline, nor be echoed).
///
/// The query is followed by a device-attributes request (DA1), which every
/// terminal answers, after any OSC 11 answer. Only what arrives within
/// `timeout` counts; past it, reading goes on until the DA1 answer (or a
/// second) purely to swallow late replies, so they never reach the input as
/// keystrokes. A terminal that answers neither costs that second.
///
/// It talks to stdin's terminal (the device crossterm reads keys from), and
/// to `/dev/tty` only when stdin is not one. macOS cannot poll the `/dev/tty`
/// alias: that is no reply at once, never a blocking read.
#[cfg(unix)]
pub(crate) fn ask_background(timeout: Duration) -> Option<String> {
    use std::os::fd::AsFd;
    let stdin = std::io::stdin();
    let mut tty = if stdin.is_terminal() {
        std::fs::File::from(stdin.as_fd().try_clone_to_owned().ok()?)
    } else {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .ok()?
    };
    query_background(&mut tty, timeout, Duration::from_secs(1))
}

/// The OSC 11 + DA1 exchange on `tty`: what the terminal answered within
/// `timeout`, after reading until its DA1 answer or `drain_limit`. `None`
/// when `tty` cannot be written, or polled (`POLLNVAL`, `POLLERR`).
#[cfg(unix)]
fn query_background<T>(tty: &mut T, timeout: Duration, drain_limit: Duration) -> Option<String>
where
    T: std::io::Read + std::io::Write + std::os::fd::AsFd,
{
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    use rustix::io::Errno;

    tty.write_all(b"\x1b]11;?\x1b\\\x1b[c").ok()?;
    tty.flush().ok()?;

    let start = std::time::Instant::now();
    let mut reply = Vec::new();
    let mut in_time = None;
    while !answered_device_attributes(&reply) {
        let elapsed = start.elapsed();
        if elapsed >= timeout && in_time.is_none() {
            in_time = Some(reply.len());
        }
        let Some(left) = drain_limit
            .checked_sub(elapsed)
            .filter(|left| !left.is_zero())
        else {
            break;
        };
        let wait = if in_time.is_none() {
            left.min(timeout.saturating_sub(elapsed))
        } else {
            left
        };
        let wait = Timespec::try_from(wait).ok()?;
        let mut fds = [PollFd::new(&*tty, PollFlags::IN)];
        match poll(&mut fds, Some(&wait)) {
            Ok(0) | Err(Errno::INTR) => continue,
            Ok(_) => {}
            Err(_) => break,
        }
        // Read only what poll says is there: a device it cannot wait on
        // answers `NVAL` at once, and a read there would block unbounded.
        let events = fds[0].revents();
        if events.intersects(PollFlags::NVAL | PollFlags::ERR) {
            return None;
        }
        if !events.contains(PollFlags::IN) {
            break;
        }
        let mut chunk = [0_u8; 256];
        match tty.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => reply.extend_from_slice(&chunk[..read]),
        }
    }
    let in_time = in_time.unwrap_or(reply.len());
    Some(String::from_utf8_lossy(&reply[..in_time]).into_owned())
}

/// No background query off Unix: `auto` is dark there.
#[cfg(not(unix))]
pub(crate) fn ask_background(_timeout: Duration) -> Option<String> {
    None
}

/// Whether `reply` ends with the terminal's DA1 answer, `ESC [ ? … c`.
#[cfg(unix)]
fn answered_device_attributes(reply: &[u8]) -> bool {
    reply
        .windows(3)
        .position(|window| window == b"\x1b[?")
        .is_some_and(|start| reply[start..].contains(&b'c'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Token;
    use agent::config::DiffPalette;
    use ratatui::style::Color;

    const DARK_REPLY: &str = "\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b[?62;22c";
    const LIGHT_REPLY: &str = "\x1b]11;rgb:fbfb/fafa/f7f7\x07\x1b[?1;2c";
    const WITH_COLOUR: Terminal = Terminal {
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
            Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard)
        );
        assert_eq!(theme.accent, Color::Rgb(0xB6, 0x3C, 0x0A));
    }

    #[test]
    fn a_dark_reply_picks_the_dark_tokens() {
        let theme = detect(&auto(), WITH_COLOUR, |_| Some(DARK_REPLY.into()));
        assert_eq!(
            theme,
            Theme::new(Mode::Dark, Depth::TrueColor, DiffPalette::Standard)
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
            Terminal::from_vars(vars(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]), true);
        assert!(terminal.no_color);
        let theme = detect(&auto(), terminal, |_| panic!("NO_COLOR must not query"));
        for token in Token::ALL {
            assert_eq!(theme.get(token), Color::Reset, "{}", token.as_str());
        }
        // An empty NO_COLOR does not count (no-color.org).
        assert!(!Terminal::from_vars(vars(&[("NO_COLOR", "")]), true).no_color);
    }

    #[test]
    fn without_truecolor_the_256_colour_values_are_used() {
        for colorterm in [&[][..], &[("COLORTERM", "yes")][..]] {
            let terminal = Terminal::from_vars(vars(colorterm), true);
            let theme = detect(&auto(), terminal, |_| Some(DARK_REPLY.into()));
            assert_eq!(theme.accent, Color::Indexed(202));
            assert_eq!(theme.diff_add_word, Color::Indexed(22));
            // A null 256-colour value leaves that background unpainted.
            assert_eq!(theme.diff_add, Color::Reset);
        }
        assert!(Terminal::from_vars(vars(&[("COLORTERM", "truecolor")]), true).truecolor);
        assert!(Terminal::from_vars(vars(&[("COLORTERM", "24bit")]), true).truecolor);
    }

    #[test]
    fn a_set_theme_or_a_pipe_never_queries() {
        for (choice, mode) in [
            (ThemeChoice::Dark, Mode::Dark),
            (ThemeChoice::Light, Mode::Light),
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
        let piped = Terminal {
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
            let is_diff =
                token.as_str().starts_with("diff_") || token.as_str().starts_with("sign_");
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
            let reply =
                query_background(&mut tty, Duration::from_millis(20), Duration::from_secs(2));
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
            let reply =
                query_background(&mut tty, Duration::from_millis(20), Duration::from_secs(2));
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
}
