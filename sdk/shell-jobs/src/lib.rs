//! Shell jobs, below `capabilities-core`: `shell_program`, the program a
//! command line is run with; `process`, which runs a command as its own process
//! group and reads its output within a bound; `jobs`, the session's
//! `JobBoard` of commands that outlive their call; and `program_path`, how a
//! program is started by its name. `capabilities-core` re-exports them: a
//! caller names them there.

use session_state::{RecoverPoisonedLock, SessionState};

pub mod jobs;
pub mod process;
pub mod program_path;
pub mod shell_program;
