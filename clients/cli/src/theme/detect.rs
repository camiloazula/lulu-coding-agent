//! Picking the theme at start-up: `ui.theme`, the terminal's background
//! (an OSC 11 query), its colour depth (`COLORTERM`) and `NO_COLOR`.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::time::Duration;

use agent::config::{ThemeChoice, UiSettings};

use super::{Background, Depth, Theme};

/// How long `auto` waits for the terminal to say what its background is.
pub(crate) const BACKGROUND_TIMEOUT: Duration = Duration::from_millis(100);

/// What start-up knows about the terminal it draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TerminalFacts {
    /// `NO_COLOR` is set (and not empty): paint nothing.
    pub(crate) no_color: bool,
    /// `COLORTERM` is `truecolor` or `24bit`.
    pub(crate) truecolor: bool,
    /// Stdout is a terminal, so it can be asked about its background.
    pub(crate) is_terminal: bool,
}

impl TerminalFacts {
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
    terminal: TerminalFacts,
    ask_background: impl FnOnce(Duration) -> Option<String>,
) -> Theme {
    let depth = terminal.depth();
    let mode = match ui.theme() {
        ThemeChoice::Dark => Background::Dark,
        ThemeChoice::Light => Background::Light,
        ThemeChoice::Auto if depth == Depth::None || !terminal.is_terminal => Background::Dark,
        ThemeChoice::Auto => ask_background(BACKGROUND_TIMEOUT)
            .as_deref()
            .and_then(background_luminance)
            .map_or(Background::Dark, |luminance| {
                if luminance > 0.5 {
                    Background::Light
                } else {
                    Background::Dark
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
mod tests;
