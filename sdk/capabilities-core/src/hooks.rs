//! Where a capability acts on a run and on a session: the hook traits
//! ([`Hooks`](crate::Hooks) and the traits it names, and
//! [`Lifecycle`](crate::Lifecycle)), the values they answer with, and the
//! status line a slow hook shows. `slash` is not a hook and stays beside them.

mod hook_status;
mod hook_traits;
mod hook_values;
mod lifecycle;

pub use hook_status::{HookStatus, HookStatusGuard, SHOW_AFTER};
pub use hook_traits::{
    FinishHooks, Hooks, RequestHooks, ToolGates, ToolResultHooks, TurnAbort, TurnHooks,
};
pub use hook_values::{
    DeferredApproval, DeniedApproval, OutputVerdict, RequestEdit, ToolGate, TAIL_CONTEXT_CLOSE,
    TAIL_CONTEXT_OPEN,
};
pub use lifecycle::{Lifecycle, SessionEndReason, SessionSource};
