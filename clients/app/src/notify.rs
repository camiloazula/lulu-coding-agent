//! Notifications (`app.md` §6, §13): a question waiting, or a turn finished,
//! in a session that is not in front.
//!
//! What is said ([`Notification`]) is separate from where it is shown. With the
//! window in front it is a card in the window (the Approval board); with the
//! window behind, the system's notification centre; either way the same three
//! answers come back ([`Action`]), and the window decides what they do:
//! nothing is answered for you except by one of them. [`Poster`] is the seam
//! the system sits behind, so a test can see what was posted and press its
//! buttons; [`System`] is gpui's notification centre and the dock badge.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use agent::question::{Preview, Prompt};
use gpui_kit::{App, SharedString};

use crate::platform::{self, Platform};

/// What a notification can be answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Allow the call this once, there.
    AllowOnce,
    /// Deny it there.
    Deny,
    /// Switch to the session (the notification's body does this too).
    Open,
}

impl Action {
    /// The id the system hands back when its button is pressed.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow-once",
            Self::Deny => "deny",
            Self::Open => "open",
        }
    }

    /// The button's words.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AllowOnce => agent::present::ALLOW_ONCE,
            Self::Deny => "Deny",
            Self::Open => "Open session",
        }
    }

    /// The action a system response names: its button, else the body (open).
    #[must_use]
    pub fn of_response(action_id: Option<&str>) -> Option<Self> {
        match action_id {
            None => Some(Self::Open),
            Some(id) => [Self::AllowOnce, Self::Deny, Self::Open]
                .into_iter()
                .find(|action| action.id() == id),
        }
    }
}

/// Why it is posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeReason {
    /// A question waits on you: the approval's id, so an answer reaches that
    /// question and never a later one.
    Question { approval_id: u64 },
    /// A turn finished.
    Finished,
}

/// One notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// Which open session it is about (`views::Shell` numbers them; the
    /// number stays with a session as the others come and go).
    pub session: u64,
    pub kind: NoticeReason,
    /// The workspace and the session's name.
    pub title: String,
    /// What it asks, or that the turn is done.
    pub body: String,
}

impl Notification {
    /// Its identity: a newer one with the same tag replaces it.
    #[must_use]
    pub fn tag(&self) -> String {
        tag(self.session, self.kind)
    }

    /// The buttons it offers, in order.
    #[must_use]
    pub fn actions(&self) -> Vec<Action> {
        match self.kind {
            NoticeReason::Question { .. } => vec![Action::AllowOnce, Action::Deny, Action::Open],
            NoticeReason::Finished => vec![Action::Open],
        }
    }
}

/// This launch's mark. A notification outlives the process that posted it
/// (Notification Center keeps it after the app quits), while session numbers
/// and approval ids start again at 1 in the next launch: without a mark, a
/// banner left by an earlier launch would answer a different question. The
/// start time and the process id make it, so two launches differ.
fn launch() -> u64 {
    static LAUNCH: OnceLock<u64> = OnceLock::new();
    *LAUNCH.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64);
        nanos ^ (u64::from(std::process::id()) << 40)
    })
}

/// The tag of a notification about `session`, in this launch.
#[must_use]
pub fn tag(session: u64, kind: NoticeReason) -> String {
    tag_in(launch(), session, kind)
}

fn tag_in(launch: u64, session: u64, kind: NoticeReason) -> String {
    match kind {
        NoticeReason::Question { approval_id } => format!("{launch:x}-s{session}-q{approval_id}"),
        NoticeReason::Finished => format!("{launch:x}-s{session}-done"),
    }
}

/// The session and kind a tag names, if it is one of this launch's: a tag
/// from an earlier launch, or none of ours, names nothing.
#[must_use]
pub fn parse_tag(tag: &str) -> Option<(u64, NoticeReason)> {
    parse_tag_in(launch(), tag)
}

fn parse_tag_in(launch: u64, tag: &str) -> Option<(u64, NoticeReason)> {
    let (mark, rest) = tag.split_once('-')?;
    if u64::from_str_radix(mark, 16).ok()? != launch {
        return None;
    }
    let rest = rest.strip_prefix('s')?;
    let (session, what) = rest.split_once('-')?;
    let session = session.parse().ok()?;
    if what == "done" {
        return Some((session, NoticeReason::Finished));
    }
    let approval_id = what.strip_prefix('q')?.parse().ok()?;
    Some((session, NoticeReason::Question { approval_id }))
}

/// What a question says in a notification: its title and what it is about
/// (`Run a command? cargo test -p coco-mcp in ~/Development/coco-mcp`).
#[must_use]
pub fn asks(prompt: &Prompt) -> String {
    let about = match &prompt.preview {
        Preview::Command { lines, dir } => {
            let command = lines.first().map_or("", String::as_str);
            if dir.is_empty() {
                command.to_string()
            } else {
                format!("{command} in {dir}")
            }
        }
        Preview::File { path, .. } => path.clone(),
        Preview::Summary(line) => line.clone(),
    };
    format!("{} {about}", prompt.title()).trim().to_string()
}

/// Where a notification is shown.
pub trait Poster {
    /// Show `notice`.
    fn post(&mut self, notice: &Notification, cx: &mut App);
    /// Take back the one tagged `tag`, if it is still up.
    fn dismiss(&mut self, tag: &str, cx: &mut App);
    /// The dock icon's badge: how many sessions wait on you (none: no badge).
    fn badge(&mut self, count: usize);
    /// A short sound, for a notice when `app.sound` is on. Off is the
    /// default and silent.
    fn chime(&mut self);
}

/// The system's: gpui's notification centre, and the dock tile. Outside an
/// app bundle (a build run with `cargo run`) the system declines to deliver,
/// and gpui says so once in the log.
#[derive(Debug, Default)]
pub struct System;

impl Poster for System {
    fn post(&mut self, notice: &Notification, cx: &mut App) {
        cx.show_system_notification(gpui_kit::SystemNotification {
            tag: SharedString::from(notice.tag()),
            title: SharedString::from(notice.title.clone()),
            body: SharedString::from(notice.body.clone()),
            // The body is Open; the buttons are the others.
            actions: notice
                .actions()
                .into_iter()
                .filter(|action| *action != Action::Open)
                .map(|action| gpui_kit::SystemNotificationAction {
                    id: SharedString::from(action.id()),
                    label: SharedString::from(action.label()),
                })
                .collect(),
        });
    }

    fn dismiss(&mut self, tag: &str, cx: &mut App) {
        cx.dismiss_system_notification(tag);
    }

    fn badge(&mut self, count: usize) {
        if Platform::current().has_badge() {
            set_dock_badge(count);
        }
    }

    fn chime(&mut self) {
        platform::play("the notification sound", Platform::current().chime());
    }
}

/// Put `count` on the dock icon, or take the badge away at 0.
#[cfg(target_os = "macos")]
fn set_dock_badge(count: usize) {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSString};

    let Some(thread) = MainThreadMarker::new() else {
        return;
    };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(thread)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

/// There is no dock badge outside macOS ([`Platform::has_badge`] says so, and
/// [`System::badge`] does not call this there): it exists for the build.
#[cfg(not(target_os = "macos"))]
fn set_dock_badge(_count: usize) {}

/// What a [`Recorder`] saw.
#[derive(Debug, Default)]
pub struct Record {
    /// Every notification posted and not taken back, in order.
    pub up: Vec<Notification>,
    /// Every notification ever posted.
    pub posted: Vec<Notification>,
    /// The badge as last set.
    pub badge: usize,
    /// How many times the sound was asked for.
    pub chimes: usize,
}

/// A [`Poster`] that shows nothing and keeps what it was told: a test's.
#[derive(Debug, Clone, Default)]
pub struct Recorder(pub Rc<RefCell<Record>>);

impl Poster for Recorder {
    fn post(&mut self, notice: &Notification, _cx: &mut App) {
        let mut record = self.0.borrow_mut();
        record.up.retain(|up| up.tag() != notice.tag());
        record.up.push(notice.clone());
        record.posted.push(notice.clone());
    }

    fn dismiss(&mut self, tag: &str, _cx: &mut App) {
        self.0.borrow_mut().up.retain(|up| up.tag() != tag);
    }

    fn badge(&mut self, count: usize) {
        self.0.borrow_mut().badge = count;
    }

    fn chime(&mut self) {
        self.0.borrow_mut().chimes += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_names_the_session_and_the_question_it_is_about() {
        for kind in [
            NoticeReason::Finished,
            NoticeReason::Question { approval_id: 41 },
        ] {
            let tag = tag(7, kind);
            assert_eq!(parse_tag(&tag), Some((7, kind)), "{tag}");
        }
        assert_eq!(parse_tag("elsewhere"), None);
        assert_eq!(parse_tag(&format!("{:x}-s7-q", launch())), None);
        assert_eq!(parse_tag(&format!("{:x}-sx-done", launch())), None);
        assert_eq!(parse_tag("s7-q3"), None, "the tag of no launch");
    }

    #[test]
    fn a_tag_from_an_earlier_launch_names_nothing() {
        // The banner a quit left behind, pressed in the next launch, in
        // which session 1 asks its own first question.
        let left = tag_in(0xaaaa, 1, NoticeReason::Question { approval_id: 1 });
        assert_eq!(
            parse_tag_in(0xaaaa, &left),
            Some((1, NoticeReason::Question { approval_id: 1 }))
        );
        assert_eq!(parse_tag_in(0xbbbb, &left), None);
        assert_eq!(parse_tag(&left), None);
        assert_ne!(left, tag(1, NoticeReason::Question { approval_id: 1 }));
    }

    #[test]
    fn a_response_is_a_button_or_the_body_and_nothing_else() {
        assert_eq!(Action::of_response(None), Some(Action::Open));
        assert_eq!(
            Action::of_response(Some("allow-once")),
            Some(Action::AllowOnce)
        );
        assert_eq!(Action::of_response(Some("deny")), Some(Action::Deny));
        assert_eq!(Action::of_response(Some("allow-always")), None);
    }

    #[test]
    fn a_question_offers_the_answers_and_a_finished_turn_only_the_way_there() {
        let question = Notification {
            session: 1,
            kind: NoticeReason::Question { approval_id: 3 },
            title: "coco · Refactor".to_string(),
            body: String::new(),
        };
        assert_eq!(
            question.actions(),
            [Action::AllowOnce, Action::Deny, Action::Open]
        );
        let done = Notification {
            kind: NoticeReason::Finished,
            ..question
        };
        assert_eq!(done.actions(), [Action::Open]);
    }

    #[test]
    fn a_command_is_asked_about_with_the_folder_it_runs_in() {
        let prompt = Prompt::new(
            1,
            "bash".to_string(),
            serde_json::json!({"command": "cargo test -p coco-mcp"}),
            None,
            std::path::Path::new("/tmp"),
        );
        assert!(asks(&prompt).starts_with("Run a command? cargo test -p coco-mcp"));
    }
}
