//! Panics a caller catches.
//!
//! A frontend's panic hook exists for the panic nobody catches: it puts the
//! terminal back before the process dies. A panic that a `catch_unwind` handles
//! (a tool, a capability hook, a key store that blows up) is no such panic, but
//! the hook runs for it first, before the unwinding the catch then stops, so a
//! hook that cannot tell the two apart takes the terminal out of raw mode while
//! the program goes on.
//!
//! Everything that catches a panic here goes through [`catch`] or
//! [`catch_async`], which mark the thread as inside a catch for as long as the
//! caught code runs; a hook asks [`is_handled`]. The mark is per thread and per
//! poll: a future that moves between threads is marked only on the thread that
//! is polling it, which is the thread a panic in it would run the hook on, and a
//! panic on any other thread (a spawned task, the UI's own) is never taken for a
//! handled one.
//!
//! What a caught panic said is read with [`message`]; each caller words the
//! panic that said nothing.

use std::any::Any;
use std::cell::Cell;
use std::future::Future;
use std::panic::{self, AssertUnwindSafe};

use futures::FutureExt;

/// What a caught panic carried.
pub type Payload = Box<dyn Any + Send>;

thread_local! {
    /// How many catches are running code on this thread (catches nest).
    static CATCHING: Cell<u32> = const { Cell::new(0) };
    /// A hook has seen a handled panic on this thread and its catch has not
    /// returned yet: the panic is unwinding.
    static UNWINDING: Cell<bool> = const { Cell::new(false) };
}

/// The thread is inside a catch until this drops, unwinding included.
struct Scope;

impl Scope {
    fn enter() -> Self {
        let _ = CATCHING.try_with(|depth| depth.set(depth.get().saturating_add(1)));
        Self
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let _ = CATCHING.try_with(|depth| depth.set(depth.get().saturating_sub(1)));
        let _ = UNWINDING.try_with(|unwinding| unwinding.set(false));
    }
}

/// Whether a panic raised on this thread now would be caught: a panic hook
/// leaves the terminal alone for it.
#[must_use]
pub fn is_handled() -> bool {
    CATCHING.try_with(|depth| depth.get() > 0).unwrap_or(false)
}

/// For a panic hook: whether the panic it runs for is a handled one, and the
/// first of its unwind. A second panic raised while that one unwinds (a
/// destructor that panics) is not handled whatever catch is outside: it aborts
/// the process once the hook has run, so the hook must restore the terminal for
/// it. The mark ends when the catch returns.
#[must_use]
pub fn begin_handled() -> bool {
    is_handled()
        && UNWINDING
            .try_with(|unwinding| !unwinding.replace(true))
            .unwrap_or(false)
}

/// Run `work`, catching its panic, with the thread marked as inside the catch.
///
/// # Errors
/// The panic's payload.
pub fn catch<R>(work: impl FnOnce() -> R) -> Result<R, Payload> {
    let _scope = Scope::enter();
    panic::catch_unwind(AssertUnwindSafe(work))
}

/// Await `work`, catching its panic, with the thread marked as inside the
/// catch for each poll of it.
///
/// # Errors
/// The panic's payload.
pub async fn catch_async<F: Future>(work: F) -> Result<F::Output, Payload> {
    let mut caught = std::pin::pin!(AssertUnwindSafe(work).catch_unwind());
    std::future::poll_fn(|cx| {
        let _scope = Scope::enter();
        caught.as_mut().poll(cx)
    })
    .await
}

/// The text a panic carried: the `&str` of `panic!("…")` with no arguments,
/// or the `String` of a formatted `panic!`, `unwrap` or `assert!`. `None` for
/// any other payload (`panic_any` of another type). Pass the payload itself
/// (`payload.as_ref()`), not `&payload`: a `&Box<dyn Any>` is an `Any` too,
/// and would always give `None`.
#[must_use]
pub fn message(payload: &(dyn Any + Send)) -> Option<String> {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
}

#[cfg(test)]
mod tests;
