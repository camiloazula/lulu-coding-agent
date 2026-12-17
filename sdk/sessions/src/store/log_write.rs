//! The append of a save: what the log already holds is not written again,
//! and a log grown well past its compact size is rewritten compactly.

use serde::de::IgnoredAny;

use super::log::{self, LogTip};
use super::{now, SessionError};

/// What a save knows of the log before it takes the append lock.
pub(super) enum Learned {
    /// Kept from the holder's last save.
    Kept(LogTip),
    /// Read just now, from a log of this many bytes.
    Read(LogTip, u64),
}

/// An I/O error of a log write, an append lock that stayed busy saying so.
pub(super) fn busy_or_io(error: std::io::Error, session_id: &str) -> SessionError {
    if error.kind() == std::io::ErrorKind::WouldBlock {
        SessionError::Busy(session_id.to_string())
    } else {
        SessionError::Io(error)
    }
}

/// A log is rewritten compactly only once it is past this many bytes (and
/// past twice its compact size): small logs are never rewritten.
pub const REWRITE_FLOOR: u64 = 256 * 1024;

/// The append of a save, the log's lock held: the `session` record when the
/// log has none that reads, then only what the log does not hold. A log grown
/// past twice its compact size and past [`REWRITE_FLOOR`] is rewritten
/// compactly instead, in one atomic rename.
pub(super) fn write_conversation(
    log: &mut log::Locked<'_>,
    id: &str,
    model: &str,
    cwd: &str,
    messages: &[String],
    learned: Learned,
) -> std::io::Result<(String, LogTip)> {
    let tip = match learned {
        _ if log.len == 0 => LogTip::default(),
        Learned::Kept(tip) => tip,
        Learned::Read(tip, len) if len == log.len => tip,
        // It grew between the read and the lock: read again.
        Learned::Read(..) => log::tip_of(id, &log.read()?),
    };
    let digests: Vec<u64> = messages
        .iter()
        .map(|message| log::digest(message))
        .collect();
    let common = tip
        .digests
        .iter()
        .zip(&digests)
        .take_while(|(held, new)| held == new)
        .count();
    let at = now();
    let mut text = String::new();
    if !tip.has_head {
        text.push_str(&head_line(id, &at, cwd, model)?);
    }
    let unchanged = common == tip.digests.len() && common == digests.len();
    if !unchanged {
        // Not even the first message matches what the log holds: the whole
        // conversation; else what follows the messages both share.
        let from = (common > 0 || tip.digests.is_empty()).then_some(common);
        text.push_str(&log::conversation_line(&log::ConversationWrite {
            at: &at,
            model,
            cwd,
            from,
            messages: &messages[from.unwrap_or(0)..],
        })?);
    }
    let after = LogTip {
        has_head: true,
        digests,
    };
    let grown = log.len + text.len() as u64;
    // What a compact log of this conversation weighs, near enough to decide
    // whether reading the log to rewrite it is worth it.
    let conversation: u64 = messages
        .iter()
        .map(|message| message.len() as u64 + 1)
        .sum();
    // Only on unix: elsewhere a log is not compacted.
    if cfg!(unix) && grown > REWRITE_FLOOR && grown > 2 * (conversation + 1024) {
        let compact = compact_log(id, &log.read()?, &at, model, cwd, messages)?;
        if grown > 2 * compact.len() as u64 {
            log.rewrite(&compact)?;
            return Ok((String::new(), after));
        }
    }
    Ok((text, after))
}

/// A `session` record for a log that has none.
fn head_line(id: &str, at: &str, cwd: &str, model: &str) -> Result<String, serde_json::Error> {
    log::Mark::Session {
        version: log::LOG_VERSION,
        id,
        at,
        cwd,
        model,
    }
    .line()
}

/// The log `content` written compactly: its `session` record, the marks it
/// holds now (name, archive, pin), and `messages` as one `history` record.
fn compact_log(
    id: &str,
    content: &str,
    at: &str,
    model: &str,
    cwd: &str,
    messages: &[String],
) -> std::io::Result<String> {
    let replayed = log::replay::<IgnoredAny>(id, content);
    let mut out = match &replayed.head {
        Some(head) => head_line(&head.id, &head.at, &head.cwd, &head.model)?,
        None => head_line(id, at, cwd, model)?,
    };
    if let Some(title) = replayed.title.as_deref() {
        out.push_str(
            &log::Mark::Title {
                at,
                title: Some(title),
            }
            .line()?,
        );
    }
    if replayed.archived {
        out.push_str(&log::Mark::Archived { at, archived: true }.line()?);
    }
    if let Some(pinned) = replayed.pinned {
        out.push_str(
            &log::Mark::Pinned {
                at,
                pinned: Some(pinned),
            }
            .line()?,
        );
    }
    out.push_str(&log::conversation_line(&log::ConversationWrite {
        at,
        model,
        cwd,
        from: None,
        messages,
    })?);
    Ok(out)
}
