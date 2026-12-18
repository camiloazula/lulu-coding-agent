//! What a session's view is made of, apart from what it draws: what it asks
//! of your attention, its commands, its run's folders, its place in the
//! window, the palette it hosts and its tick.

pub(super) mod attention;
pub(super) mod commands;
pub(super) mod folders;
pub(super) mod in_window;
pub(super) mod palette_host;
pub(super) mod ticker;
