//! What a session list says about a log: its summary, the one fold both the
//! index and a listing without it run, so the two never disagree.
//!
//! A summary keeps one character a message (`u` a user message, `-` any
//! other) and the title of the first user message, never the messages: so a
//! `messages` record from `from` drops what it replaces and the first-line
//! title and the turn count still come out right.

use std::path::Path;

use capabilities_core::{tidy_title, SessionMeta};
use chrono::DateTime;
use serde::Deserialize;

use super::log::{self, Fold, Messages};

/// A log summarized: what a listing reads of it.
pub(super) type Summary = Fold<Roles>;

/// The fields of a message a listing reads: its role and the text of its
/// parts. Serde skips the rest of every message object.
#[derive(Deserialize)]
pub(super) struct RoleTag {
    #[serde(default)]
    role: String,
    #[serde(default)]
    parts: Vec<PartHead>,
}

/// The one field of a part a listing needs: the text of a text part.
#[derive(Deserialize)]
struct PartHead {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    content: Option<String>,
}

/// The messages of a log as a listing keeps them: one character each, and
/// the title of the first user message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Roles {
    /// `u` for a user message, `-` for any other, in order.
    pub(super) roles: String,
    /// What the first user message says ([`title_of`]); `None` when there is
    /// none, or it has no text.
    pub(super) first_title: Option<String>,
}

/// The character a message is kept as.
const USER: char = 'u';
const OTHER: char = '-';

impl Messages for Roles {
    type Item = RoleTag;

    fn len(&self) -> usize {
        self.roles.len()
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn splice(&mut self, from: usize, items: Vec<RoleTag>) {
        self.roles.truncate(from);
        // The first user message was cut (or there was none): the first of
        // the new ones is.
        if !self.roles.contains(USER) {
            self.first_title = items.iter().find(|m| m.role == "user").and_then(title_of);
        }
        self.roles.extend(
            items
                .iter()
                .map(|m| if m.role == "user" { USER } else { OTHER }),
        );
    }
}

impl Roles {
    /// How many user turns the log holds.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn turns(&self) -> usize {
        self.roles.chars().filter(|c| *c == USER).count()
    }
}

/// What a session is about, from its first user message: the first line of
/// its first text part, without the context lulu appends to a prompt, cut to
/// fit a list row. What a session was named wins over it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn title_of(message: &RoleTag) -> Option<String> {
    const MAX_CHARS: usize = capabilities_core::TITLE_MAX_CHARS;
    let text = message
        .parts
        .iter()
        .find(|p| p.kind == "text")?
        .content
        .as_deref()?;
    // The context lulu appends to a prompt is a labelled block
    // (`<lulu_notice kind="context">`); a log saved before the label has the
    // plain header.
    let label = format!("\n\n<{}", capabilities_core::NOTICE_TAG);
    let text = text
        .split(label.as_str())
        .next()
        .and_then(|text| text.split("\n\nContext for this request:").next())
        .unwrap_or(text);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut title: String = line.chars().take(MAX_CHARS).collect();
    if line.chars().count() > MAX_CHARS {
        title.push('…');
    }
    Some(title)
}

/// The log `content` summarized whole (`session` names it in warnings).
pub(super) fn summarize(session: &str, content: &str) -> Summary {
    let mut out = Summary::default();
    for line in content.split('\n') {
        out.feed(session, line);
    }
    out
}

/// The log at `path` summarized, reading it whole; `None` when it cannot be
/// read.
pub(super) fn summarize_path(path: &Path) -> Option<Summary> {
    let content = log::read(path)?;
    let stem = path.file_stem().and_then(|stem| stem.to_str())?;
    Some(summarize(stem, &content))
}

/// What a list row says about the session, or `None` when its log holds no
/// `session` record that reads.
pub(super) fn meta_of(summary: &Summary) -> Option<SessionMeta> {
    let head = summary.head.as_ref()?;
    Some(SessionMeta {
        id: head.id.clone(),
        timestamp: summary.saved_at.clone().unwrap_or_default(),
        model: summary.model.clone(),
        cwd: summary.cwd.clone(),
        turns: summary.messages.turns(),
        title: summary
            .title
            .as_deref()
            .and_then(tidy_title)
            .or_else(|| summary.messages.first_title.clone()),
        archived: summary.archived,
        pinned: summary.pinned_now(),
    })
}

/// When the conversation was last saved, in nanoseconds since the epoch, for
/// ordering: `None` when the time does not read (or is out of range), and
/// such a session goes last.
pub(super) fn saved_ns(saved_at: Option<&str>) -> Option<i64> {
    DateTime::parse_from_rfc3339(saved_at?)
        .ok()?
        .timestamp_nanos_opt()
}

/// The order of the list, and of the prune (oldest last): the last save,
/// newest first, a save whose time does not read last; a tie by the id the
/// log names, then by the id it is stored under. The index's `ORDER BY` is
/// the same.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn list_order(
    a: (Option<i64>, &str, &str),
    b: (Option<i64>, &str, &str),
) -> std::cmp::Ordering {
    let rank = |saved: Option<i64>| (saved.is_none(), std::cmp::Reverse(saved));
    rank(a.0)
        .cmp(&rank(b.0))
        .then_with(|| a.1.cmp(b.1))
        .then_with(|| a.2.cmp(b.2))
}

/// The id a summary's log names, `""` when it has no `session` record.
pub(super) fn head_id(summary: &Summary) -> &str {
    summary.head.as_ref().map_or("", |head| head.id.as_str())
}
