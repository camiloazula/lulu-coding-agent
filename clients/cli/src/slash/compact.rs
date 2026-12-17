//! `/compact` slash command.

use crate::app::App;
use crate::events::pending_reply::{self};
use crate::events::senders::LoopSenders;

pub(crate) async fn compact(app: &mut App, senders: &LoopSenders) {
    pending_reply::start_compact(app, senders).await;
}
