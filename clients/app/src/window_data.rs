//! What the window lists and keeps, apart from the views that draw it: the
//! sessions and workspaces the sidebar lists, the history of the sessions
//! that were in front, what is kept between launches, the project dialog's
//! state, and the entries of the palette, Help and Settings' navigation.
//! None of it is a GPUI view.

pub mod catalog;
pub mod directory;
pub mod help_sections;
pub mod history;
pub mod nav_sections;
pub mod palette_entries;
pub mod project_dialog;
pub mod sessions;
pub mod window_state;
