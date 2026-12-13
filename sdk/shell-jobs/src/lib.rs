//! Shell jobs, below `capabilities-core`: `process`, which runs a command as its
//! own process group and reads its output within a bound, and `jobs`, the
//! session's `JobBoard` of commands that outlive their call. `capabilities-core`
//! re-exports both modules: a caller names them there.

use session_state::{RecoverPoisonedLock, SessionState};

pub mod jobs;
pub mod process;
