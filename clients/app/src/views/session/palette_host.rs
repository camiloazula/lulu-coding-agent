//! What a session keeps for its palette (`app.md` §9.13): the palette while
//! it is open and what it hears from it, the saved sessions it lists, whether
//! this session is pinned, and the search of transcripts that waits out the
//! typing. Opening, filling and answering the palette is the session's
//! (`commands.rs`).

use agent::capabilities_core::SessionMeta;
use gpui_kit::{Entity, Subscription, Task};

use crate::views::palette::Palette;

/// The palette over a session, and what it lists.
#[derive(Default)]
pub struct PaletteHost {
    /// The palette over the window, while it is open.
    open: Option<Entity<Palette>>,
    /// What the session hears from the open palette.
    events: Option<Subscription>,
    /// The saved sessions of every workspace, for the palette's Sessions
    /// group: read when the palette opens and again when a session is saved.
    all_sessions: Vec<SessionMeta>,
    /// Whether this session is pinned, as the window's lists say (the shell
    /// hands it over, `Shell::share_pins`): `None` until it is saved, when
    /// the palette offers no Pin.
    pinned: Option<bool>,
    /// The search of transcripts for the palette's filter, waiting out the
    /// typing; a newer one replaces it.
    search: Option<Task<()>>,
}

impl PaletteHost {
    /// The palette, while it is open.
    #[must_use]
    pub const fn shown(&self) -> Option<&Entity<Palette>> {
        self.open.as_ref()
    }

    /// Whether the palette is open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The palette `open` is up, and the session hears it through `events`.
    pub(in crate::views) fn opened(&mut self, open: Entity<Palette>, events: Subscription) {
        self.events = Some(events);
        self.open = Some(open);
    }

    /// The palette goes, and what it heard and searched with it.
    pub(in crate::views) fn close(&mut self) {
        self.open = None;
        self.events = None;
        self.search = None;
    }

    /// The saved sessions of every workspace, as last read.
    #[must_use]
    pub fn sessions(&self) -> &[SessionMeta] {
        &self.all_sessions
    }

    /// Take `sessions` as the saved sessions of every workspace.
    pub(in crate::views) fn set_sessions(&mut self, sessions: Vec<SessionMeta>) {
        self.all_sessions = sessions;
    }

    /// Whether this session is pinned, as the window's lists say.
    #[must_use]
    pub const fn pinned(&self) -> Option<bool> {
        self.pinned
    }

    /// Take `pinned` as whether this session is pinned; whether it changed.
    pub(in crate::views) fn set_pinned(&mut self, pinned: Option<bool>) -> bool {
        if self.pinned == pinned {
            return false;
        }
        self.pinned = pinned;
        true
    }

    /// `search` is the search of transcripts that waits now; the one before
    /// it, if any, is dropped.
    pub(in crate::views) fn search(&mut self, search: Option<Task<()>>) {
        self.search = search;
    }
}

#[cfg(test)]
mod tests {
    use super::PaletteHost;

    #[test]
    fn a_pin_changes_once_and_the_sessions_are_kept_as_read() {
        let mut host = PaletteHost::default();
        assert!(!host.is_open() && host.shown().is_none());
        assert_eq!(host.pinned(), None);
        assert!(host.set_pinned(Some(true)));
        assert!(!host.set_pinned(Some(true)), "no change");
        assert_eq!(host.pinned(), Some(true));
        host.set_sessions(Vec::new());
        assert!(host.sessions().is_empty());
        host.close();
        assert!(!host.is_open());
    }
}
