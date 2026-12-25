//! Which Lulu home a test window reads: a scratch one, so that nothing
//! installed on the developer's machine draws in it.

use agent::StorageDirs;
use gpui::TestAppContext;

use super::{session_of, Time};
use crate::views::shell::tests::window_of;

/// The Lulu home in force is not `~/.lulu`.
fn assert_scratch() {
    assert_ne!(
        StorageDirs::lulu_home().root(),
        StorageDirs::default_lulu_home().root()
    );
}

#[gpui::test]
fn a_sessions_test_window_reads_a_scratch_lulu_home(cx: &mut TestAppContext) {
    let _session = session_of(cx, Time::Held, false);
    assert_scratch();
}

#[gpui::test]
fn a_shells_test_window_reads_a_scratch_lulu_home(cx: &mut TestAppContext) {
    let _window = window_of(cx, &[&[]], &[]);
    assert_scratch();
}
