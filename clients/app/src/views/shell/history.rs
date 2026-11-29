//! Back and Forward (`app.md` §7): the keys, the title row's buttons and the
//! mouse's buttons walk the sessions that were in front, one after the other,
//! as a browser walks its pages.
//!
//! The walk is the shell's [`History`](crate::history::History) of slot keys.
//! It is written by [`Shell::switch_to`] (every way a session comes to the
//! front goes through it), by the end of a `ctrl-tab` cycle (which records
//! only where it ends) and by closing, which forgets the sessions that went.
//! Going moves the cursor first, so the `switch_to` that follows records
//! nothing: the session is already the one in front of the history.

use gpui_kit::{Context, Window};

use super::Shell;
use crate::history::Way;

impl Shell {
    /// Whether Back (or Forward) has a session to go to.
    #[must_use]
    pub fn can_go(&self, way: Way) -> bool {
        self.history.can_go(way)
    }

    /// Back or Forward: the session one step `way` along the history comes to
    /// the front. Nowhere to go does nothing.
    pub fn go(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        self.end_cycle(cx);
        self.close_menu(cx);
        // Every close goes through `take_slots`, which tells the history, so an
        // entry that is not open any more cannot be reached today. The walk is
        // defensive all the same: it steps over such entries on a copy, so the
        // cursor stays on the session in front when none is left to reach, and
        // drops them whatever happens.
        let mut walk = self.history.clone();
        let mut stale = Vec::new();
        let reached = loop {
            let Some(key) = walk.go(way) else {
                break None;
            };
            match self.slot_of_key(key) {
                Some(at) => break Some(at),
                None => stale.push(key),
            }
        };
        if reached.is_some() {
            self.history = walk;
        }
        self.history.forget(&stale);
        match reached {
            Some(at) => self.switch_to(at, window, cx),
            None => cx.notify(),
        }
    }
}
