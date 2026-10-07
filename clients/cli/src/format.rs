//! The one formatter for each kind of value the TUI prints (design spec §8):
//! durations, token counts, paths and empty setting values. Every surface
//! calls these, so a time or a count reads the same wherever it appears.
//! The words ACP says too (durations, token counts, the fact separator,
//! the turn footer) live in `agent::present` and are re-exported here.

use std::path::Path;

pub(crate) use agent::present::{duration, footer, tokens, FACT_SEPARATOR};

/// The content column's margin (§7): content starts this far in, and
/// right-aligned meta ends this far before the edge. Its width is
/// `GUTTER.len()`.
pub(crate) const GUTTER: &str = "  ";

/// Between key hints on a hint row: `↑↓ move  ·  esc close`.
pub(crate) const HINT_SEPARATOR: &str = "  ·  ";

/// A secret's stored value, never shown.
pub(crate) const SECRET_MASK: &str = "••••••••";

/// A counter that ticks once a second, such as the live line's: `0s`, `14s`,
/// `2m 05s`. It never drops to milliseconds, so the first second reads `0s`.
pub(crate) fn whole_seconds(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_string();
    }
    duration(secs.saturating_mul(1_000))
}

/// A count of models, as the connection test says what a server offers:
/// `1 model`, `12 models`.
pub(crate) fn models(count: usize) -> String {
    match count {
        1 => "1 model".to_string(),
        n => format!("{n} models"),
    }
}

/// A path as a row shows it: relative to `workspace` when inside it, then
/// shortened from the left to `max_width` cells, keeping whole trailing
/// components behind `…/` (`…/slash/status.rs`). A last component too long
/// for the budget keeps its tail behind `…`.
pub(crate) fn path(path: &str, workspace: Option<&Path>, max_width: usize) -> String {
    let relative = relative(path, workspace);
    if crate::ui_text::display_width(&relative) <= max_width {
        return relative;
    }
    let parts: Vec<&str> = relative.split('/').collect();
    let mut kept = String::new();
    for part in parts.iter().rev() {
        let candidate = if kept.is_empty() {
            (*part).to_string()
        } else {
            format!("{part}/{kept}")
        };
        if crate::ui_text::display_width(&candidate) + 2 > max_width {
            break;
        }
        kept = candidate;
    }
    if kept.is_empty() {
        return crate::ui_text::truncate_start_to_width(&relative, max_width);
    }
    format!("…/{kept}")
}

/// A path as a row of a narrower tier shows it (§7: 60–99 columns and
/// under): at most its folder and name behind `…/` (`…/slash/status.rs`),
/// shorter still, as [`path`] shortens it, when `max_width` asks.
pub(crate) fn short_path(path: &str, workspace: Option<&Path>, max_width: usize) -> String {
    let relative = relative(path, workspace);
    let parts: Vec<&str> = relative.split('/').collect();
    let budget = match parts.as_slice() {
        [.., folder, name] if parts.len() > 2 => max_width.min(
            crate::ui_text::display_width("…/")
                + crate::ui_text::display_width(folder)
                + 1
                + crate::ui_text::display_width(name),
        ),
        _ => max_width,
    };
    self::path(&relative, None, budget)
}

/// `path` relative to `workspace` when inside it, without a leading `./`.
fn relative(path: &str, workspace: Option<&Path>) -> String {
    let relative = workspace
        .and_then(|root| Path::new(path).strip_prefix(root).ok())
        .map(|rest| rest.to_string_lossy().into_owned())
        .filter(|rest| !rest.is_empty())
        .unwrap_or_else(|| path.to_string());
    relative.strip_prefix("./").unwrap_or(&relative).to_string()
}

/// A folder as a title row names it: under `home` it starts with `~`
/// (`~/Development/lulu-coding-agent`), elsewhere it is whole.
pub(crate) fn home(path: &Path, home: Option<&Path>) -> String {
    agent::present::folder(path, home)
}

/// The Lulu home as the UI names it in scope words and descriptions
/// (`~/.lulu`, or wherever `--home` / `LULU_HOME` put it, shortened with `~`
/// under the real home). A unit test always reads `~/.lulu`: it must neither
/// depend on the machine's home nor on the process-wide choice.
pub(crate) fn lulu_home_label() -> String {
    #[cfg(test)]
    {
        "~/.lulu".to_string()
    }
    #[cfg(not(test))]
    {
        home(
            agent::StorageDirs::lulu_home().root(),
            std::env::home_dir().as_deref(),
        )
    }
}

/// What a list has past its last shown row: `… 6 more` (the queue's
/// overflow row, §7; a scrolled sheet list's last row, §9.12). Drawn in
/// `hint`, as `… N more lines` is (§9.4).
pub(crate) fn more(hidden: usize) -> String {
    format!("… {hidden} more")
}

/// What a scrolled list has above its first shown row: `… 15 above`
/// (§9.12). Drawn in `hint`.
pub(crate) fn above(hidden: usize) -> String {
    format!("… {hidden} above")
}

/// How long ago something happened, `secs` seconds back: `just now`, `5m
/// ago`, `2h ago`, `yesterday`, `3 days ago`. Rounds down.
pub(crate) fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "just now".to_string(),
        60..=3_599 => format!("{}m ago", secs / 60),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        86_400..=172_799 => "yesterday".to_string(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// [`ago`] for an RFC 3339 `timestamp` (a saved session's) seen at `now`;
/// `None` when it does not parse. A time ahead of `now` is `just now`.
pub(crate) fn since(timestamp: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(timestamp).ok()?;
    let secs = now.signed_duration_since(then).num_seconds().max(0);
    Some(ago(u64::try_from(secs).unwrap_or_default()))
}

/// A label in the one style §8 allows: sentence case, words apart, no
/// trailing colon. `context_window` and `Max results:` become `Context
/// window` and `Max results`; an acronym keeps its capitals (`MCP server`).
pub(crate) fn label(text: &str) -> String {
    let words = text.trim().trim_end_matches(':').replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Whether `text` already is a label in the §8 style: [`label`] leaves it
/// alone, and no later word is title-cased (`Capture Payloads`). Acronyms
/// (`ID`) and names with inner capitals (`DuckDuckGo`) are words, not case.
#[cfg(test)]
pub(crate) fn is_label(text: &str) -> bool {
    let title_cased = |word: &str| {
        let mut chars = word.chars();
        chars.next().is_some_and(char::is_uppercase)
            && chars.clone().next().is_some()
            && chars.all(|ch| !ch.is_uppercase())
    };
    label(text) == text && !text.contains("  ") && !text.split(' ').skip(1).any(title_cased)
}

/// A setting with no value of its own, in exactly one of the words §8 allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unset<'a> {
    /// Unset, so the default applies; with the default's value when known.
    Default(Option<&'a str>),
    /// Unset, with no default.
    NotSet,
    /// A secret that is set: its mask, then `set`.
    Secret,
    /// A key a provider does without (a web search provider's).
    NoKeyNeeded,
    /// A key that cannot be kept: the OS keyring is unavailable.
    KeyringUnavailable,
    /// A key being written to the OS keyring right now (the write is off the
    /// event loop, so the row says so until the keyring answers).
    Saving,
}

impl Unset<'_> {
    /// `default` or `60 seconds  default`, `not set`, `••••••••  set`, `no
    /// key needed`, `keyring unavailable`, `saving…`.
    pub(crate) fn render(self) -> String {
        match self {
            Unset::Default(None) => "default".to_string(),
            Unset::Default(Some(value)) => format!("{value}  default"),
            Unset::NotSet => "not set".to_string(),
            Unset::Secret => format!("{SECRET_MASK}  set"),
            Unset::NoKeyNeeded => "no key needed".to_string(),
            Unset::KeyringUnavailable => "keyring unavailable".to_string(),
            Unset::Saving => "saving…".to_string(),
        }
    }
}

#[cfg(test)]
mod tests;
