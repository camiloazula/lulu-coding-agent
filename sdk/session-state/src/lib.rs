//! What one session keeps, below `capabilities-core`: its typed state store
//! (`SessionState`), the live settings it chose (`LiveSetting`), its convention
//! profile, and `RecoverPoisonedLock`, which takes a poisoned lock back
//! (`poisoned-lock`'s, re-exported here). `capabilities-core` re-exports all
//! of it: a caller names it there.

mod live_setting;
mod profile;
mod session_state;

pub use live_setting::LiveSetting;
pub use poisoned_lock::RecoverPoisonedLock;
pub use profile::{profile_setting, PROFILE_SETTING};
pub use session_state::SessionState;
