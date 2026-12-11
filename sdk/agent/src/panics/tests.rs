use super::*;

#[test]
fn a_catch_marks_the_thread_while_its_code_runs() {
    assert!(!is_handled());
    let seen = catch(is_handled).expect("no panic");
    assert!(seen);
    assert!(!is_handled(), "the mark ends with the catch");
}

#[test]
fn a_panic_ends_the_mark_too() {
    let caught = catch(|| -> () { panic::resume_unwind(Box::new("boom")) });
    assert!(caught.is_err());
    assert!(!is_handled(), "an unwinding catch leaves no mark behind");
}

#[test]
fn catches_nest() {
    let inner_then_outer = catch(|| {
        let inner = catch(is_handled).expect("no panic");
        (inner, is_handled())
    })
    .expect("no panic");
    assert_eq!(inner_then_outer, (true, true));
    assert!(!is_handled());
}

#[test]
fn a_mark_is_the_threads_own() {
    let other = catch(|| {
        std::thread::spawn(is_handled)
            .join()
            .expect("the thread ends")
    })
    .expect("no panic");
    assert!(!other, "a panic on another thread is nobody's catch");
}

#[tokio::test]
async fn an_awaited_catch_marks_each_poll_and_not_the_gaps() {
    let polled = catch_async(async {
        let before = is_handled();
        tokio::task::yield_now().await;
        (before, is_handled())
    })
    .await
    .expect("no panic");
    assert_eq!(polled, (true, true));
    assert!(!is_handled(), "the mark is not kept between polls");
}

#[tokio::test]
async fn an_awaited_panic_is_caught_and_marked_when_it_is_raised() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SEEN: AtomicBool = AtomicBool::new(false);
    let caught = catch_async(async {
        SEEN.store(is_handled(), Ordering::SeqCst);
        panic::resume_unwind(Box::new("boom"));
    })
    .await;
    assert!(caught.is_err());
    assert!(SEEN.load(Ordering::SeqCst));
}

#[test]
fn only_the_first_hook_call_of_an_unwind_is_handled() {
    assert!(!begin_handled(), "no catch, nothing handled");
    let calls = catch(|| (begin_handled(), begin_handled())).expect("no panic");
    assert_eq!(calls, (true, false), "a second panic in the unwind is not");
    let again = catch(begin_handled).expect("no panic");
    assert!(again, "the mark ended with the catch");
}

#[test]
fn a_message_is_read_from_a_str_payload() {
    let payload = catch(|| -> () { panic::resume_unwind(Box::new("boom")) }).expect_err("a panic");
    assert_eq!(message(payload.as_ref()).as_deref(), Some("boom"));
}

#[test]
fn a_message_is_read_from_a_string_payload() {
    let payload = catch(|| -> () { panic::resume_unwind(Box::new(String::from("boom 7"))) })
        .expect_err("a panic");
    assert_eq!(message(payload.as_ref()).as_deref(), Some("boom 7"));
}

#[test]
fn a_payload_of_another_type_has_no_message() {
    let payload = catch(|| -> () { panic::resume_unwind(Box::new(7_u32)) }).expect_err("a panic");
    assert_eq!(message(payload.as_ref()), None);
}
