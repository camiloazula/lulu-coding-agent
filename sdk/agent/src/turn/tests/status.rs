use crate::turn::{status_of, ToolStatus};

#[test]
fn tool_status_flags_both_error_envelope_shapes() {
    // Canonical ToolResponse failure.
    assert_eq!(
        status_of(r#"{"code":"error","error":"boom"}"#),
        ToolStatus::Error,
    );
    // Bare {"error":...} envelope (handler Err / arg-decode) — NO code.
    assert_eq!(
        status_of(r#"{"error":"tool argument decode failed: missing field `path`"}"#),
        ToolStatus::Error,
        "a bare error envelope with no `code` must render as failed",
    );
    // Permission denial arrives as a bare error envelope too.
    assert_eq!(
        status_of(r#"{"error":"denied: not allowed"}"#),
        ToolStatus::Error,
    );
    // A legacy/explicit denied code still counts.
    assert_eq!(status_of(r#"{"code":"denied"}"#), ToolStatus::Error,);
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
    let whole = r#"{"code":"ok","summary":"exit=0: row 1","data":{"exit":0,"output":"row 1\nrow 2","truncated":false,"total_bytes":10,"key_lines":[]}}"#;
    let clamped = r#"{"code":"truncated","summary":"exit=0: row 1","data":{"exit":0,"output":"row 1\n…[90000 chars omitted]…\nrow 6000","truncated":true,"total_bytes":90000,"key_lines":[]}}"#;
    let failed = r#"{"code":"error","summary":"exit=1: boom","error":"command exited with code 1","data":{"exit":1,"output":"…[90000 chars omitted]…\nboom","truncated":true,"total_bytes":90000,"key_lines":["error: boom"]}}"#;
    assert_eq!(status_of(clamped), ToolStatus::Done);
    assert_eq!(status_of(clamped), status_of(whole),);
    assert_eq!(status_of(failed), ToolStatus::Error);
}
