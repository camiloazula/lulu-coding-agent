//! A server error is retried a bounded number of times and nothing else is
//! (#387): the servers here are loopback listeners, the keys are fakes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::loopback::{answer, json_ok, serve};
use super::{post_json, post_json_within, ApiError, Auth, MAX_ATTEMPTS, RETRY_BASE};

async fn ask(port: u16) -> Result<serde_json::Value, ApiError> {
    post_json(
        "Test",
        &format!("http://127.0.0.1:{port}/search"),
        Auth::Bearer("fake-key-for-the-retry-test"),
        &serde_json::json!({"query": "q"}),
    )
    .await
}

#[tokio::test]
async fn a_server_error_then_a_success_is_a_success() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (port, seen) = serve(move |_| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            answer("503 Service Unavailable", r#"{"msg":"busy"}"#)
        } else {
            json_ok()
        }
    })
    .await;
    let value = ask(port).await.expect("the retry succeeds");
    assert_eq!(value["ok"], true);
    assert_eq!(seen.lock().expect("seen").len(), 2);
}

#[tokio::test]
async fn a_server_error_that_persists_gives_up_after_the_bound() {
    for status in [
        "500 Internal Server Error",
        "502 Bad Gateway",
        "504 Gateway Timeout",
    ] {
        let (port, seen) = serve(move |_| answer(status, r#"{"msg":"down"}"#)).await;
        let error = ask(port).await.expect_err("it keeps failing");
        let code: u16 = status[..3].parse().expect("a status code");
        assert_eq!(error.status, Some(code));
        assert!(
            error
                .message
                .contains(&format!("after {MAX_ATTEMPTS} attempts")),
            "{error}"
        );
        assert!(error.message.contains("down"), "the body is kept: {error}");
        let sent = seen.lock().expect("seen").len();
        assert_eq!(sent, usize::try_from(MAX_ATTEMPTS).expect("small"));
    }
}

#[tokio::test]
async fn a_client_error_is_sent_once() {
    for status in [
        "400 Bad Request",
        "401 Unauthorized",
        "429 Too Many Requests",
    ] {
        let (port, seen) = serve(move |_| answer(status, r#"{"msg":"no"}"#)).await;
        let error = ask(port).await.expect_err("a client error");
        assert_eq!(error.status, Some(status[..3].parse().expect("a code")));
        assert!(!error.message.contains("attempts"), "{error}");
        assert_eq!(seen.lock().expect("seen").len(), 1, "{status} was retried");
    }
}

#[test]
fn the_backoff_doubles_and_stays_bounded() {
    for _ in 0..50 {
        let base = RETRY_BASE.as_millis();
        let first = super::retry_delay(1).as_millis();
        let second = super::retry_delay(2).as_millis();
        assert!((base..base * 3 / 2).contains(&first), "{first}");
        assert!((base * 2..base * 3).contains(&second), "{second}");
    }
}

/// Retries share the request's one time budget: with less than an attempt's
/// worth of it left, a server error is final, so a slow gateway is not asked
/// three times over.
#[tokio::test]
async fn a_server_error_with_too_little_budget_left_is_not_retried() {
    let (port, seen) = serve(|_| answer("504 Gateway Timeout", r#"{"msg":"slow"}"#)).await;
    let error = post_json_within::<_, serde_json::Value>(
        "Test",
        &format!("http://127.0.0.1:{port}/search"),
        Auth::Bearer("fake-key-for-the-retry-test"),
        &serde_json::json!({"query": "q"}),
        std::time::Duration::from_secs(1),
    )
    .await
    .expect_err("a gateway timeout");
    assert_eq!(error.status, Some(504));
    assert_eq!(seen.lock().expect("seen").len(), 1, "it was retried");
}
