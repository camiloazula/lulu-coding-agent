//! Shell jobs, below `capabilities-core`: `shell_program`, the program a
//! command line is run with; `process`, which runs a command in a process group
//! of its own and reads its output within a bound; `jobs`, the session's
//! `JobBoard` of commands that outlive their call; and `program_path`, how a
//! program is started by its name. `capabilities-core` re-exports them: a
//! caller names them there. With `test-support`, `witness` tells a test that a
//! command's processes are gone.

use session_state::{RecoverPoisonedLock, SessionState};

pub mod jobs;
pub mod process;
pub mod program_path;
pub mod shell_program;
#[cfg(any(test, feature = "test-support"))]
pub mod witness;
