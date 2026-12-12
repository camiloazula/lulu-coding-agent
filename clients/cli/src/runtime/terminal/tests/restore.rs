//! Terminal tests of what a terminal puts back: the progress bar, and the panic hook's restore.

use super::*;

const BAR_OFF: &str = "\x1b]9;4;0;\x1b\\";

const BAR_WORKING: &str = "\x1b]9;4;3;\x1b\\";

const BAR_WAITING: &str = "\x1b]9;4;4;100\x1b\\";

/// A prompt at the bottom of the screen on a terminal known to draw the bar.
fn bar_terminal() -> Terminal<CaptureBackend> {
    let mut term = idle_terminal().with_progress_flag(own_progress_flag());
    term.enable_progress_bar();
    term
}

/// The bar rides the frame: a state reported before a draw leaves in the
/// same write, and sends nothing for the cursor, so a keep-alive every
/// second never restarts its blink.
#[test]
fn the_progress_bar_leaves_with_the_frame_and_leaves_the_cursor_alone() {
    let mut term = bar_terminal();
    draw_with(&mut term, "> hi", Some((2, 7)));
    let idle = draw_with(&mut term, "> hi", Some((2, 7)));
    assert!(idle.is_empty(), "{idle:?}");

    let start = Instant::now();
    let writes = term.backend().writes();
    term.report_activity(Activity::Working, start);
    let calls = draw_with(&mut term, "> hi", Some((2, 7)));
    assert!(calls.is_empty(), "the cursor was not touched: {calls:?}");
    assert_eq!(term.backend().writes(), writes + 1, "one write");
    assert!(term.backend().written().ends_with(BAR_WORKING));

    // Nothing again until the keep-alive, then the same bytes, and still
    // nothing for the cursor.
    let written = term.backend().written().len();
    term.report_activity(Activity::Working, start + Duration::from_millis(500));
    assert!(draw_with(&mut term, "> hi", Some((2, 7))).is_empty());
    assert_eq!(term.backend().written().len(), written);
    term.report_activity(Activity::Working, start + progress_bar::KEEP_ALIVE);
    assert!(draw_with(&mut term, "> hi", Some((2, 7))).is_empty());
    assert_eq!(term.backend().written()[written..], *BAR_WORKING);
}

/// The states the bar shows, in the bytes a terminal reads.
#[test]
fn the_progress_bar_shows_what_the_conversation_does() {
    let mut term = bar_terminal();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    term.report_activity(Activity::Working, at(0));
    term.report_activity(Activity::Waiting, at(10));
    term.report_activity(Activity::Stopped(Stop::Failed), at(20));
    term.report_activity(Activity::Idle, at(30));
    term.draw(|_| {}).unwrap();
    let written = term.backend().written();
    assert!(
        written.contains(&format!(
            "{BAR_WORKING}{BAR_WAITING}\x1b]9;4;2;100\x1b\\{BAR_OFF}"
        )),
        "{written:?}"
    );
}

/// A terminal not known to draw the bar, and a pipe, are sent nothing.
#[test]
fn an_unsupported_terminal_is_sent_no_progress_bar() {
    let mut term = idle_terminal();
    let start = Instant::now();
    term.report_activity(Activity::Working, start);
    term.report_activity(Activity::Working, start + Duration::from_secs(5));
    term.report_activity(Activity::Waiting, start + Duration::from_secs(6));
    draw_with(&mut term, "> hi", Some((2, 7)));
    teardown(&mut term).unwrap();
    term.clear_progress_bar().unwrap();
    assert!(!term.backend().written().contains("\x1b]9;4"));
}

/// A quit (`teardown`) takes the bar down exactly once: what a `Drop` after
/// it does adds nothing, and a terminal that never showed one sends nothing.
#[test]
fn a_quit_takes_the_progress_bar_down_once_and_only_when_it_was_up() {
    let mut term = bar_terminal();
    term.report_activity(Activity::Working, Instant::now());
    draw_with(&mut term, "> hi", Some((2, 7)));
    let mark = term.backend().written().len();
    teardown(&mut term).unwrap();
    let after = term.backend().written()[mark..].to_string();
    assert_eq!(after.matches(BAR_OFF).count(), 1, "{after:?}");

    // What `Drop` does after a quit: nothing more.
    let mark = term.backend().written().len();
    term.clear_progress_bar().unwrap();
    assert_eq!(term.backend().written().len(), mark);

    let mut never = bar_terminal();
    draw_with(&mut never, "> hi", Some((2, 7)));
    teardown(&mut never).unwrap();
    never.clear_progress_bar().unwrap();
    assert!(!never.backend().written().contains("\x1b]9;4"));
}

/// A terminal dropped with a bar up (a way out that never reached
/// `teardown`) takes the bar down, once; dropped with none, it sends none.
#[test]
fn dropping_a_terminal_takes_its_progress_bar_down() {
    let sink = Rc::new(RefCell::new(Vec::new()));
    let mut term = Terminal::with_options(CaptureBackend::new(40, 10).with_sink(sink.clone()))
        .unwrap()
        .with_progress_flag(own_progress_flag());
    term.set_viewport_area(Rect::new(0, 7, 40, 3));
    term.enable_progress_bar();
    term.report_activity(Activity::Working, Instant::now());
    draw_with(&mut term, "> hi", Some((2, 7)));
    let mark = sink.borrow().len();
    drop(term);
    let after = String::from_utf8_lossy(&sink.borrow()[mark..]).into_owned();
    assert_eq!(after.matches(BAR_OFF).count(), 1, "{after:?}");

    let sink = Rc::new(RefCell::new(Vec::new()));
    let mut never = Terminal::with_options(CaptureBackend::new(40, 10).with_sink(sink.clone()))
        .unwrap()
        .with_progress_flag(own_progress_flag());
    never.enable_progress_bar();
    drop(never);
    assert!(!String::from_utf8_lossy(&sink.borrow()).contains("\x1b]9;4"));
}

/// What the ways out that hold no `Terminal` read: the flag is up while a bar
/// may be showing and down once it is taken down.
#[test]
fn the_flag_follows_the_progress_bar() {
    let flag = own_progress_flag();
    let mut term = idle_terminal().with_progress_flag(flag);
    term.enable_progress_bar();
    let start = Instant::now();
    assert!(!flag.load(Ordering::Relaxed));

    term.report_activity(Activity::Working, start);
    assert!(flag.load(Ordering::Relaxed), "a bar was queued");
    term.report_activity(Activity::Idle, start + Duration::from_millis(10));
    assert!(!flag.load(Ordering::Relaxed), "taken down by Off");

    term.report_activity(Activity::Waiting, start + Duration::from_millis(20));
    assert!(flag.load(Ordering::Relaxed));
    term.clear_progress_bar().unwrap();
    assert!(!flag.load(Ordering::Relaxed), "taken down by the way out");
}

/// The signal path and the panic hook have no `Terminal`: they take the bar
/// down when the flag says one may be showing, once, and send nothing
/// otherwise.
#[test]
fn the_handle_free_restore_takes_the_progress_bar_down_once() {
    let flag = own_progress_flag();
    let mut term = idle_terminal().with_progress_flag(flag);
    term.enable_progress_bar();
    term.report_activity(Activity::Working, Instant::now());
    assert!(flag.load(Ordering::Relaxed));

    let mut first = Vec::new();
    lifecycle::restore_from(&mut first, false, flag).unwrap();
    assert!(String::from_utf8_lossy(&first).contains(BAR_OFF));
    assert!(!flag.load(Ordering::Relaxed), "taken");

    let mut second = Vec::new();
    lifecycle::restore_from(&mut second, false, flag).unwrap();
    assert!(!String::from_utf8_lossy(&second).contains("\x1b]9;4"));
}

/// The threads the panic hook under test restored the terminal for.
static RESTORED_FOR: std::sync::Mutex<Vec<std::thread::ThreadId>> =
    std::sync::Mutex::new(Vec::new());

/// The panic hook is the process's: a test that swaps it holds this for as long
/// as it does, so no two swaps overlap and lose each other's panics.
static HOOK_IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `body` with [`lifecycle::panic_hook`] installed (recording the threads it
/// restored the terminal for, forwarding every panic to the hook in place).
fn with_the_panic_hook(body: impl FnOnce()) {
    let _held = HOOK_IN_USE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    hooked(body);
}

/// [`with_the_panic_hook`] for a caller that holds [`HOOK_IN_USE`] already.
fn hooked(body: impl FnOnce()) {
    let original: std::sync::Arc<lifecycle::PanicHook> =
        std::sync::Arc::new(std::panic::take_hook());
    let forward = std::sync::Arc::clone(&original);
    std::panic::set_hook(lifecycle::panic_hook(
        || {
            RESTORED_FOR
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(std::thread::current().id());
        },
        Box::new(move |info| forward(info)),
    ));
    // The hook goes back whatever `body` does, a failed assertion included (the
    // next test would otherwise run under this one's), and the failure goes on.
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    std::panic::set_hook(Box::new(move |info| original(info)));
    if let Err(failure) = outcome {
        std::panic::resume_unwind(failure);
    }
}

/// How many times the hook restored the terminal for this thread.
fn restores_here() -> usize {
    let me = std::thread::current().id();
    RESTORED_FOR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|id| **id == me)
        .count()
}

/// A panic nothing catches puts the terminal back; one a `catch_unwind`
/// handles (a keyring that blows up) leaves raw mode on, as the program goes on.
#[test]
fn the_panic_hook_restores_the_terminal_only_for_a_panic_nobody_catches() {
    with_the_panic_hook(|| {
        let handled = agent::panics::catch(|| panic!("a keyring that panics"));
        assert!(handled.is_err());
        assert_eq!(
            restores_here(),
            0,
            "a handled panic leaves the terminal alone"
        );
        let unhandled = std::panic::catch_unwind(|| panic!("a bug nothing catches"));
        assert!(unhandled.is_err());
        assert_eq!(restores_here(), 1, "an unhandled one restores it");
    });
}

/// A handled panic that turns fatal (a destructor panics while it unwinds, which
/// aborts the process once the hook has run) is not left without a trace: the
/// second hook call restores the terminal and runs the previous hook.
#[test]
fn a_second_panic_in_the_unwind_of_a_handled_one_restores_the_terminal() {
    struct Second;
    impl Drop for Second {
        fn drop(&mut self) {
            // Caught by a plain catch: the hook still runs for it.
            let _ = std::panic::catch_unwind(|| panic!("a destructor that panics"));
        }
    }
    with_the_panic_hook(|| {
        let handled = agent::panics::catch(|| {
            let _second = Second;
            panic!("the first panic, handled");
        });
        assert!(handled.is_err());
        assert_eq!(
            restores_here(),
            1,
            "the second call restored, the first did not"
        );
    });
}

/// A body that fails an assertion still gives the hook back: the test after it
/// does not run under this one's.
#[test]
fn the_panic_hook_is_put_back_when_the_body_fails() {
    let _held = HOOK_IN_USE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let failed = std::panic::catch_unwind(|| hooked(|| panic!("a failing assertion")));
    assert!(failed.is_err(), "the failure goes on");
    let before = restores_here();
    let after = std::panic::catch_unwind(|| panic!("a panic under the hook put back"));
    assert!(after.is_err());
    assert_eq!(
        restores_here(),
        before,
        "this test's hook is no longer in place"
    );
}
