//! A session's place in the window: the window it is one of, the width
//! beside it, how many times it was drawn, where the running line's mark
//! is, and what the sidebar lists of it.

use std::rc::Rc;

use gpui_kit::{Context, Entity, WeakEntity, Window};

use crate::keymap::Act;
use crate::sessions::SessionRow;
use crate::views::{live_mark, sidebar, SessionView, Shell};

/// What the sidebar lists of a session: how many times it was saved, and the
/// rows a scripted window gives it.
///
/// The scripted rows are a test's: they live here because, like the save
/// count, they are what the sidebar over the session reads to list it.
#[derive(Default)]
pub(in crate::views) struct Listed {
    /// How many times the session was saved: the sidebar lists it again each
    /// time (a title, a time).
    saves: u32,
    /// The saved sessions a scripted window's sidebar lists; the [`Shell`]
    /// over it reads them.
    scripted_rows: Vec<SessionRow>,
}

impl Listed {
    /// How many times the session was saved.
    pub(in crate::views) const fn saves(&self) -> u32 {
        self.saves
    }

    /// The session was saved again, or named.
    pub(in crate::views) const fn saved_again(&mut self) {
        self.saves = self.saves.wrapping_add(1);
    }

    /// The saved sessions a scripted window's sidebar lists.
    pub(in crate::views) fn scripted_rows(&self) -> &[SessionRow] {
        &self.scripted_rows
    }

    /// A scripted window's sidebar lists `rows`.
    pub(in crate::views) fn set_scripted_rows(&mut self, rows: Vec<SessionRow>) {
        self.scripted_rows = rows;
    }
}

/// The window a session is one of, and what the session is there: the width
/// left of it, how many times it was drawn, and where the running line's
/// mark is.
pub(in crate::views) struct InWindow {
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
    pub(in crate::views) fn new() -> Self {
        Self {
            shell: None,
            sidebar: sidebar::WIDTH,
            renders: 0,
            live_slot: Rc::default(),
        }
    }

    /// The window this session is one of.
    pub(in crate::views) fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.as_ref().and_then(WeakEntity::upgrade)
    }

    /// The window this session is one of, as it is held.
    pub(in crate::views) fn weak_shell(&self) -> Option<WeakEntity<Shell>> {
        self.shell.clone()
    }

    /// The session is one of the window `shell`.
    pub(in crate::views) fn set_shell(&mut self, shell: WeakEntity<Shell>) {
        self.shell = Some(shell);
    }

    /// The width of what sits left of the centre column.
    pub(in crate::views) const fn sidebar_width(&self) -> f32 {
        self.sidebar
    }

    /// Take `width` as what sits left of the centre column; whether it
    /// changed.
    pub(in crate::views) fn set_sidebar_width(&mut self, width: f32) -> bool {
        if (self.sidebar - width).abs() > f32::EPSILON {
            self.sidebar = width;
            return true;
        }
        false
    }

    /// How many times the session has been drawn.
    pub(in crate::views) const fn renders(&self) -> u64 {
        self.renders
    }

    /// The session is drawn once more.
    pub(in crate::views) const fn mark_drawn(&mut self) {
        self.renders += 1;
    }

    /// Where the running line's mark is in the window.
    pub(in crate::views) fn live_slot(&self) -> Rc<live_mark::MarkBox> {
        self.live_slot.clone()
    }

    /// The session is drawn again: the running line says where its mark is
    /// once it is laid out.
    pub(in crate::views) fn clear_slot(&self) {
        self.live_slot.clear();
    }
}

impl SessionView {
    /// Where the running line's mark is in the window (its scene's box), set
    /// as the line is laid out and empty while the line is not drawn. The
    /// view that paints the mark holds it too and reads it as it paints.
    #[must_use]
    pub fn live_slot(&self) -> Rc<live_mark::MarkBox> {
        self.in_window.live_slot()
    }

    /// The rows [`Self::set_sessions`] was given.
    pub(crate) fn scripted_rows(&self) -> &[SessionRow] {
        self.listed.scripted_rows()
    }

    /// How many times the session was saved: the sidebar lists it again each
    /// time.
    pub(crate) const fn saves(&self) -> u32 {
        self.listed.saves()
    }

    /// The window this session is one of.
    #[must_use]
    pub fn shell(&self) -> Option<Entity<Shell>> {
        self.in_window.shell()
    }

    /// The width of what sits left of the centre column.
    #[must_use]
    pub fn sidebar_width(&self) -> f32 {
        self.in_window.sidebar_width()
    }

    /// How many times the session has been drawn.
    #[must_use]
    pub fn renders(&self) -> u64 {
        self.in_window.renders()
    }

    /// Whether the window is asking whether to close a session or a workspace.
    pub(super) fn shell_asks(&self, cx: &Context<Self>) -> bool {
        self.shell()
            .is_some_and(|shell| shell.read(cx).closing().is_up())
    }

    /// Ask the window this session is one of to do `act`, once this update is
    /// over (it updates the sessions, this one among them).
    pub(in crate::views) fn ask_shell(
        &mut self,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell() else {
            self.unavailable(&act.name(), cx);
            return;
        };
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| shell.run(act, window, cx));
        });
    }

    /// Open the saved session `id` in the window, in front.
    pub(in crate::views) fn open_in_shell(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell() else {
            self.unavailable("Sessions", cx);
            return;
        };
        let id = id.to_string();
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| shell.open_session(&id, None, window, cx));
        });
    }
}
