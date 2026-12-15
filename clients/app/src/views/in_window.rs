//! A session's place in the window: the window it is one of, the width
//! beside it, how many times it was drawn, where the running line's mark
//! is, and what the sidebar lists of it.

use std::rc::Rc;

use gpui_kit::{Entity, WeakEntity};

use super::{live_mark, sidebar, Shell};
use crate::sessions::SessionRow;

/// What the sidebar lists of a session: how many times it was saved, and the
/// rows a scripted window gives it.
///
/// The scripted rows are a test's: they live here because, like the save
/// count, they are what the sidebar over the session reads to list it.
#[derive(Default)]
pub(super) struct Listed {
    /// How many times the session was saved: the sidebar lists it again each
    /// time (a title, a time).
    saves: u32,
    /// The saved sessions a scripted window's sidebar lists; the [`Shell`]
    /// over it reads them.
    scripted_rows: Vec<SessionRow>,
}

impl Listed {
    /// How many times the session was saved.
    pub(super) const fn saves(&self) -> u32 {
        self.saves
    }

    /// The session was saved again, or named.
    pub(super) const fn saved_again(&mut self) {
        self.saves = self.saves.wrapping_add(1);
    }

    /// The saved sessions a scripted window's sidebar lists.
    pub(super) fn scripted_rows(&self) -> &[SessionRow] {
        &self.scripted_rows
    }

    /// A scripted window's sidebar lists `rows`.
    pub(super) fn set_scripted_rows(&mut self, rows: Vec<SessionRow>) {
        self.scripted_rows = rows;
    }
}

/// The window a session is one of, and what the session is there: the width
/// left of it, how many times it was drawn, and where the running line's
/// mark is.
pub(super) struct InWindow {
    /// The window this session is one of: the sidebar, the other sessions,
    /// the notifications. Absent in a window of one scripted session.
    shell: Option<WeakEntity<Shell>>,
    /// The width of what sits left of the centre column: the sidebar, the rail
    /// or nothing (`Shell::sidebar_width` tells it). A window of one session
    /// with no shell draws the sidebar's width.
    sidebar: f32,
    /// How many times the session was drawn: a test reads it to see what a
    /// notification elsewhere in the window redraws.
    renders: u64,
    /// Where the running line's mark is, in the window, while the line is
    /// drawn: set as the line is laid out, taken away as the session is
    /// drawn again, and read by the view that paints the mark over it
    /// ([`live_mark::LiveMark`]).
    live_slot: Rc<live_mark::MarkBox>,
}

impl InWindow {
    /// In no window yet, beside a sidebar of the usual width.
    pub(super) fn new() -> Self {
        Self {
            shell: None,
            sidebar: sidebar::WIDTH,
            renders: 0,
            live_slot: Rc::default(),
        }
    }

    /// The window this session is one of.
    pub(super) fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.as_ref().and_then(WeakEntity::upgrade)
    }

    /// The window this session is one of, as it is held.
    pub(super) fn weak_shell(&self) -> Option<WeakEntity<Shell>> {
        self.shell.clone()
    }

    /// The session is one of the window `shell`.
    pub(super) fn set_shell(&mut self, shell: WeakEntity<Shell>) {
        self.shell = Some(shell);
    }

    /// The width of what sits left of the centre column.
    pub(super) const fn sidebar_width(&self) -> f32 {
        self.sidebar
    }

    /// Take `width` as what sits left of the centre column; whether it
    /// changed.
    pub(super) fn set_sidebar_width(&mut self, width: f32) -> bool {
        if (self.sidebar - width).abs() > f32::EPSILON {
            self.sidebar = width;
            return true;
        }
        false
    }

    /// How many times the session has been drawn.
    pub(super) const fn renders(&self) -> u64 {
        self.renders
    }

    /// The session is drawn once more.
    pub(super) const fn mark_drawn(&mut self) {
        self.renders += 1;
    }

    /// Where the running line's mark is in the window.
    pub(super) fn live_slot(&self) -> Rc<live_mark::MarkBox> {
        self.live_slot.clone()
    }

    /// The session is drawn again: the running line says where its mark is
    /// once it is laid out.
    pub(super) fn clear_slot(&self) {
        self.live_slot.clear();
    }
}
