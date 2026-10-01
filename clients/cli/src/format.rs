//! The one formatter for each kind of value the TUI prints (design spec §8):
//! durations, token counts, paths and empty setting values. Every surface
//! calls these, so a time or a count reads the same wherever it appears.

use std::path::Path;

/// The content column's margin (§7): content starts this far in, and
/// right-aligned meta ends this far before the edge. Its width is
/// `GUTTER.len()`.
pub(crate) const GUTTER: &str = "  ";

/// Between facts on one row: `5.4s · 1.8k in · 312 out`.
pub(crate) const FACT_SEPARATOR: &str = " · ";

/// Between key hints on a hint row: `↑↓ move  ·  esc close`.
pub(crate) const HINT_SEPARATOR: &str = "  ·  ";

/// A secret's stored value, never shown.
pub(crate) const SECRET_MASK: &str = "••••••••";

/// A duration given in milliseconds: `12ms` under a second, `1.2s` under a
/// minute (a whole second drops its `.0`: `14s`), `2m 05s` after. Rounds
/// down, so a value never reads as the next unit early.
pub(crate) fn duration(ms: u64) -> String {
    if ms < 1_000 {
        return format!("{ms}ms");
    }
    if ms < 60_000 {
        let tenths = ms / 100;
        return match tenths % 10 {
            0 => format!("{}s", tenths / 10),
            tenth => format!("{}.{tenth}s", tenths / 10),
        };
    }
    let secs = ms / 1_000;
    format!("{}m {:02}s", secs / 60, secs % 60)
}

/// A counter that ticks once a second, such as the live line's: `0s`, `14s`,
/// `2m 05s`. It never drops to milliseconds, so the first second reads `0s`.
pub(crate) fn whole_seconds(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_string();
    }
    duration(secs.saturating_mul(1_000))
}

/// A token count: `312`, `1.8k`, `38k`, `1.2M`. One decimal below ten of a
/// unit, none above; rounds down, and a whole value drops its `.0`.
pub(crate) fn tokens(n: u64) -> String {
    fn scaled(n: u64, unit: u64, suffix: char) -> String {
        if n < 10 * unit {
            let tenths = n / (unit / 10);
            match tenths % 10 {
                0 => format!("{}{suffix}", tenths / 10),
                tenth => format!("{}.{tenth}{suffix}", tenths / 10),
            }
        } else {
            format!("{}{suffix}", n / unit)
        }
    }
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => scaled(n, 1_000, 'k'),
        _ => scaled(n, 1_000_000, 'M'),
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
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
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
}

impl Unset<'_> {
    /// `default` or `60 seconds  default`, `not set`, `••••••••  set`, `no
    /// key needed`.
    pub(crate) fn render(self) -> String {
        match self {
            Unset::Default(None) => "default".to_string(),
            Unset::Default(Some(value)) => format!("{value}  default"),
            Unset::NotSet => "not set".to_string(),
            Unset::Secret => format!("{SECRET_MASK}  set"),
            Unset::NoKeyNeeded => "no key needed".to_string(),
        }
    }
}

#[cfg(test)]
mod tests;
