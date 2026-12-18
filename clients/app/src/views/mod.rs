//! The app's views (`app.md` §7). `SessionView` is one open session's: its
//! transcript, and the composer with its tray. The window's root,
//! `shell::Shell`, draws the sidebar running to the top with the window
//! controls, beside the session in front. No header, no status line, no hint
//! row.

mod brand;
mod column;
mod composer;
pub use composer::add_menu::Submenu;
pub use composer::TrayFact;
mod empty;
pub mod help;
mod keycap;
mod lightbox;
pub mod neurons;
pub mod palette;
pub mod pane;
pub mod rail;
pub mod run_line;
mod session;
pub mod settings;
mod shell;
mod sidebar;
mod strip;
mod toast;
pub mod trace;
mod transcript;

pub use empty::setup::{Folder, Setup};
pub use empty::Welcome;
pub use pane::{Pane, ShownFile, StepKey, Tab, MOST_BYTES};
pub use run_line::live_mark;
pub use session::attention::Attention;
pub use session::commands::on_app_action;
pub use session::palette_host::PaletteHost;
pub use session::ticker::Ticker;
pub use session::{Link, SessionView};
pub use shell::{
    Announcements, Dock, Env, FrontHistory, FrontViews, GitReads, OpenSessions, PendingClose,
    ProjectDialog, RowMenus, Rows, Selection, SessionLists, Shell, TopRow,
};
pub use trace::{CentreColumn, TraceState};
pub use transcript::{ScrollerState, TranscriptState};

use session::reserve_session_id;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
