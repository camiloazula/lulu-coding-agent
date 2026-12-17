//! What one session holds and offers, apart from the view that draws it: its
//! conversation, the facts its tray shows, its draft and what a request is
//! made of, the rows of its popovers, its slash commands and starters, and
//! the review of its changes. None of it is a GPUI view.

pub mod composer_draft;
pub mod conversation;
pub mod facts;
pub mod pictures;
pub mod popover_rows;
pub mod request_parts;
pub mod review;
pub mod slash;
pub mod starters;
pub mod tray_popovers;
