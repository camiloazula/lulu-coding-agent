//! Pinning sessions (`app.md` §7, §13): Pin and Unpin on a row's menu and the
//! strip's, and in the palette for the session in front.
//!
//! The pin is the memory capability's (`SessionMeta::pinned`) and what it says
//! is `agent::sessions::pin`'s, the words every frontend gives. A pin moves no
//! session between the lists: the row stays in its workspace in its place by
//! activity, and the Pinned section mirrors it in pin order. The window marks
//! the row at once, so the section changes with the click, and reads the lists
//! again once the pin is made.

use std::sync::Arc;

use gpui_kit::Context;

use super::Shell;

/// The place a pin made in the window takes until the lists are read again:
/// after every pin there is, as the memory capability puts it.
const NEWEST_PIN: u64 = u64::MAX;

impl Shell {
    /// Pin the saved session `id` (`pinned`), or take its pin off.
    pub fn pin_session(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        for row in self
            .groups
            .iter_mut()
            .flat_map(|group| group.saved.iter_mut())
            .filter(|row| row.id == id)
        {
            // A pin keeps its place: pinning a pinned row moves nothing.
            row.pinned = match (pinned, row.pinned) {
                (true, Some(at)) => Some(at),
                (true, None) => Some(NEWEST_PIN),
                (false, _) => None,
            };
        }
        self.share_pins(cx);
        cx.notify();
        let Some(env) = self.env.clone() else {
            return;
        };
        let (memory, wanted, id) = (Arc::clone(&env.memory), id.to_string(), id.to_string());
        // The session in front may hold an id not saved yet: the SDK says to
        // send a message first.
        let made = env.bridge.run(async move {
            agent::sessions::pin_current(memory.as_ref(), Some(&wanted), pinned).await
        });
        cx.spawn(async move |this, cx| {
            let said = match made.await {
                Ok(outcome) => outcome.words().to_string(),
                Err(failed) => agent::present::session_pin_failed(pinned, &failed.to_string()),
            };
            let _ = this.update(cx, |shell, cx| {
                // A read issued before the pin would bring the row back as it
                // was.
                shell.end_change(&[id]);
                shell.say(&said, cx);
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// The palette's Pin and Unpin: the session in front, or, with nothing
    /// saved yet, the SDK's words to send a message first.
    pub fn pin_front(&mut self, pinned: bool, cx: &mut Context<Self>) {
        let id = self.front().and_then(|ws| ws.read(cx).current.clone());
        match id {
            Some(id) => self.pin_session(&id, pinned, cx),
            None => self.say(agent::present::PIN_NOTHING_SAVED, cx),
        }
    }

    /// Hand each open session whether it is pinned, as the lists say now:
    /// what its palette offers (Pin, Unpin, or nothing before it is saved).
    pub(super) fn share_pins(&self, cx: &mut Context<Self>) {
        for slot in &self.open {
            let id = slot.ws.read(cx).current.clone();
            let pinned = id.and_then(|id| self.pin_state(&id));
            slot.ws.update(cx, |ws, cx| ws.set_pinned(pinned, cx));
        }
    }

    /// Whether the session `id` is pinned, as the lists last read it.
    #[must_use]
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pin_state(id) == Some(true)
    }

    /// Whether the saved session `id` is pinned, as the lists last read it;
    /// `None` for a session they do not list (not saved yet).
    #[must_use]
    pub fn pin_state(&self, id: &str) -> Option<bool> {
        self.groups
            .iter()
            .flat_map(|group| &group.saved)
            .find(|row| row.id == id)
            .map(|row| row.pinned.is_some())
    }
}
