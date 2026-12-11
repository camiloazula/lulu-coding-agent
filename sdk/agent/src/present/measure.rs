//! Durations, times ago, token counts and how much of the context is used.

/// A duration given in milliseconds: `12ms` under a second, `1.2s` under a
/// minute (a whole second drops its `.0`: `14s`), `2m 05s` after. Rounds
/// down, so a value never reads as the next unit early.
#[must_use]
pub fn duration(ms: u64) -> String {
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
#[must_use]
pub fn whole_seconds(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_string();
    }
    duration(secs.saturating_mul(1_000))
}

/// How long ago something happened, `secs` seconds back: `just now`, `5m
/// ago`, `2h ago`, `yesterday`, `3 days ago`. Rounds down.
#[must_use]
pub fn ago(secs: u64) -> String {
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
#[must_use]
pub fn since(timestamp: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(timestamp).ok()?;
    let secs = now.signed_duration_since(then).num_seconds().max(0);
    Some(ago(u64::try_from(secs).unwrap_or_default()))
}

/// A token count: `312`, `1.8k`, `38k`, `1.2M`. One decimal below ten of a
/// unit, none above; rounds down, and a whole value drops its `.0`.
#[must_use]
pub fn tokens(n: u64) -> String {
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

/// A count as the context meter's card writes it: `840`, `1.4K`, `39.1K`,
/// `262K`, `1.2M`. One decimal below a hundred of a unit, none above;
/// rounds down, and a whole value drops its `.0`.
pub(super) fn meter_tokens(n: usize) -> String {
    fn scaled(n: usize, unit: usize, suffix: char) -> String {
        if n < 100 * unit {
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
        1_000..=999_999 => scaled(n, 1_000, 'K'),
        _ => scaled(n, 1_000_000, 'M'),
    }
}

/// The words after the context meter's percent in its card.
pub const OF_CONTEXT_USED: &str = "of context used";

/// An estimated count, as the context meter's card lists a part: `~1.4K`.
#[must_use]
pub fn approx_tokens(n: usize) -> String {
    format!("~{}", meter_tokens(n))
}

/// What the context meter's card says is used of the window: `~39.1K /
/// 262K`, the used count alone when the window is unknown (`0`).
#[must_use]
pub fn context_used(used: usize, window: usize) -> String {
    if window == 0 {
        approx_tokens(used)
    } else {
        format!("{} / {}", approx_tokens(used), meter_tokens(window))
    }
}

pub(super) fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
