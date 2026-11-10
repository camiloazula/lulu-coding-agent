use crate::turn::{status_of, ToolStatus};

#[test]
fn tool_status_flags_both_error_envelope_shapes() {
    // Canonical ToolResponse failure.
    assert_eq!(
        status_of(r#"{"code":"error","error":"boom"}"#),
        ToolStatus::Error,
    );
    // The run loop's refusal (handler Err / arg-decode): `code` and `error`.
    assert_eq!(
        status_of(&capabilities_core::error_envelope(
            "tool argument decode failed: missing field `path`"
        )),
        ToolStatus::Error,
        "a refusal must render as failed",
    );
    // Permission denial arrives as the same envelope.
    assert_eq!(
        status_of(&capabilities_core::error_envelope("denied: not allowed")),
        ToolStatus::Error,
    );
    // A plain-JSON `{"error": …}` an external tool returns has no `code`.
    assert_eq!(
        status_of(r#"{"error":"boom"}"#),
        ToolStatus::Error,
        "an `error` with no `code` must render as failed",
    );
}

#[test]
fn tool_status_treats_successes_as_done() {
    // Success envelope — no `error` field is serialized.
    assert_eq!(
        status_of(r#"{"code":"ok","summary":"3 hits"}"#),
        ToolStatus::Done,
    );
    // Truncated is a *successful* capped call, not a failure.
    assert_eq!(
        status_of(r#"{"code":"truncated","data":{"n":1}}"#),
        ToolStatus::Done,
    );
    // An explicit null error must not be read as a failure.
    assert_eq!(status_of(r#"{"code":"ok","error":null}"#), ToolStatus::Done,);
    // A nested data.error is not a top-level failure.
    assert_eq!(
        status_of(r#"{"code":"ok","data":{"error":"inner"}}"#),
        ToolStatus::Done,
    );
    // Non-JSON body (external plain-text tool) → done.
    assert_eq!(status_of("just some text"), ToolStatus::Done);
}

#[test]
fn a_clamped_bash_result_settles_like_a_whole_one() {
    // `bash` reports a clamped output as `truncated` (one meaning of the
    // code, see `ToolCode`). The TUI glyph is the same as for the whole
    // output of a command that succeeded, and a failing clamped command
    // still shows as failed.
    let whole = r#"{"code":"ok","summary":"exit=0: row 1","data":{"exit":0,"output":"row 1\nrow 2","truncated":false,"total_bytes":10}}"#;
    let clamped = r#"{"code":"truncated","summary":"exit=0: row 1","data":{"exit":0,"output":"row 1\n…[90000 chars omitted]…\nrow 6000","truncated":true,"total_bytes":90000}}"#;
    let failed = r#"{"code":"error","summary":"exit=1: boom","error":"command exited with code 1","data":{"exit":1,"output":"…[90000 chars omitted]…\nboom","truncated":true,"total_bytes":90000}}"#;
    assert_eq!(status_of(clamped), ToolStatus::Done);
    assert_eq!(status_of(clamped), status_of(whole),);
    assert_eq!(status_of(failed), ToolStatus::Error);
}
