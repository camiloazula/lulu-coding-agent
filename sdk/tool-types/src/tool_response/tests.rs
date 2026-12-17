//! The result envelope: summaries, failures, refusals, the model's and spill bodies.

use super::{
    error_envelope, error_essentials, is_error_result, is_unchanged_result, model_body,
    result_summary_line, spill_body, trim, unchanged_summary, ToolResponse, MAX_ERROR_BYTES,
    MAX_NEXT_BYTES, MAX_SUMMARY_BYTES,
};

/// The summary of a write that changed nothing is read back as one.
#[test]
fn an_unchanged_write_is_known_by_its_summary() {
    let summary = unchanged_summary("a.rs");
    assert_eq!(
        summary,
        "UNCHANGED a.rs: it already has exactly this content"
    );
    let unchanged = serde_json::json!({"code": "ok", "summary": summary}).to_string();
    assert!(is_unchanged_result(&unchanged));
    // An error never is, nor a result that merely mentions it.
    let error = serde_json::json!({"code": "error", "summary": summary}).to_string();
    assert!(!is_unchanged_result(&error));
    assert!(!is_unchanged_result(
        r#"{"code":"ok","summary":"UPDATED a.rs"}"#
    ));
    assert!(!is_unchanged_result("UNCHANGED a.rs"));
}

/// One line, at most the bytes asked for, cut on a character with the
/// ellipsis counted; the summary first, a bare error's first line else.
#[test]
fn a_result_summary_is_one_bounded_line() {
    let line = |result: &str, max| result_summary_line(result, max);
    assert_eq!(
        line(r#"{"code":"ok","summary":"exit=0: built"}"#, 200).as_deref(),
        Some("exit=0: built")
    );
    assert_eq!(
        line(r#"{"code":"error","error":"denied: no\nmore"}"#, 200).as_deref(),
        Some("denied: no")
    );
    assert_eq!(line(r#"{"code":"ok"}"#, 200), None);
    assert_eq!(line("plain text", 200), None);
    assert_eq!(line("[1]", 200), None);
    let long = serde_json::json!({"summary": format!("é{}", "x".repeat(300))}).to_string();
    let cut = line(&long, 200).expect("a summary");
    assert!(
        cut.len() <= 200 && cut.ends_with('…'),
        "{} bytes",
        cut.len()
    );
    let multibyte = serde_json::json!({"summary": "é".repeat(150)}).to_string();
    let cut = line(&multibyte, 200).expect("a summary");
    assert!(
        cut.len() <= 200 && cut.ends_with('…'),
        "{} bytes",
        cut.len()
    );
    assert_eq!(
        line(
            &serde_json::json!({"summary": "  \nfirst\nsecond"}).to_string(),
            200
        )
        .as_deref(),
        Some("first")
    );
}

/// A failure cuts to its code and summary, a bare error to its first line,
/// a cut result to itself; a success or plain text is not cut.
#[test]
fn a_failure_cuts_to_its_code_and_summary() {
    let failed = r#"{"code":"error","summary":"pattern not found","error":"old_str not found in a.rs; nearest lines: 3: fn a()","data":{"n":1}}"#;
    let cut = error_essentials(failed).expect("a failure");
    assert_eq!(cut, r#"{"code":"error","summary":"pattern not found"}"#);
    assert_eq!(error_essentials(&cut).as_deref(), Some(cut.as_str()));

    let refusal =
        error_essentials(&error_envelope("repeated tool call: stop.\nmore")).expect("a refusal");
    assert_eq!(
        refusal,
        r#"{"code":"error","summary":"repeated tool call: stop."}"#
    );

    assert_eq!(
        error_essentials(r#"{"code":"ok","summary":"3 hits"}"#),
        None
    );
    assert_eq!(error_essentials("plain text"), None);
}

/// A refusal is `code` then `error` and nothing else, and its error is
/// whole: a `ToolResponse` cuts its own, a refusal does not.
#[test]
fn a_refusal_is_one_envelope_and_its_error_is_whole() {
    assert_eq!(
        error_envelope("denied: no"),
        r#"{"code":"error","error":"denied: no"}"#
    );
    assert!(is_error_result(&error_envelope("denied: no")));
    let reason = format!("é{}", "x".repeat(1_998));
    assert_eq!(reason.len(), 2_000);
    let long = error_envelope(&reason);
    let value: serde_json::Value = serde_json::from_str(&long).expect("JSON");
    assert_eq!(value["error"].as_str(), Some(reason.as_str()));
    let own = ToolResponse::<()>::error("s", reason.clone());
    assert!(own.error.expect("an error").len() < reason.len());
}

/// The declared keys go from `data` and nothing else moves, on one
/// line; a result with none of them or no `data` is only made compact,
/// and a body that is not JSON is left as it was.
#[test]
fn the_model_body_is_compact_and_without_display_only_keys() {
    let result = "{\n  \"code\": \"ok\",\n  \"summary\": \"EDITED a.rs\",\n  \"data\": {\"path\": \"a.rs\", \"before\": \"x\", \"after\": \"y\", \"bytes\": 1}\n}";
    assert_eq!(
        model_body(result, &["before", "after"]),
        r#"{"code":"ok","summary":"EDITED a.rs","data":{"path":"a.rs","bytes":1}}"#,
        "keys keep their order and the line is one"
    );
    assert_eq!(
        model_body(result, &[]),
        r#"{"code":"ok","summary":"EDITED a.rs","data":{"path":"a.rs","before":"x","after":"y","bytes":1}}"#
    );
    assert_eq!(
        model_body("{\"code\": \"error\", \"error\": \"no\"}", &["before"]),
        r#"{"code":"error","error":"no"}"#
    );
    assert_eq!(model_body("plain text", &["before"]), "plain text");
}

/// A spill keeps JSON pretty, one key a line, and any other text as it is.
#[test]
fn a_spill_body_is_pretty_json_or_the_text_itself() {
    assert_eq!(
        spill_body(r#"{"code":"ok","data":{"n":1}}"#),
        "{\n  \"code\": \"ok\",\n  \"data\": {\n    \"n\": 1\n  }\n}"
    );
    assert_eq!(spill_body("line 1\nline 2"), "line 1\nline 2");
}

/// A text value of several lines is one line as a JSON string, which
/// `read` cannot page. The spill keeps it as its own lines under the
/// body, in order, and the body points at each; a text of one line stays
/// where it is.
#[test]
fn a_spill_body_keeps_a_text_of_several_lines_as_lines() {
    let result = serde_json::json!({
        "code": "truncated",
        "summary": "the first 2 of 9 hit(s)",
        "next": "narrow `path`",
        "data": {
            "hits": "a.rs:1: one\nb.rs:2: \"two\"",
            "count": 2,
            "result": { "content": [{ "text": "x\ny" }, { "text": "one line" }] }
        }
    })
    .to_string();
    let spilled = spill_body(&result);
    let (body, texts) = spilled
        .split_once("\n\n--- ")
        .expect("texts under the body");
    // The body is still JSON, one key a line, and says where each text is.
    let body: serde_json::Value = serde_json::from_str(body).expect("a JSON body");
    assert_eq!(body["next"], "narrow `path`");
    assert_eq!(body["data"]["count"], 2);
    assert_eq!(
        body["data"]["hits"],
        "[the lines below `--- data.hits ---`]"
    );
    assert_eq!(body["data"]["result"]["content"][1]["text"], "one line");
    // The texts are the lines themselves, unescaped, each under its name.
    assert_eq!(
        texts,
        "data.hits ---\na.rs:1: one\nb.rs:2: \"two\"\n\n\
         --- data.result.content[0].text ---\nx\ny"
    );
    let hit = spilled
        .lines()
        .position(|line| line == "b.rs:2: \"two\"")
        .expect("a hit is a line of the file");
    assert!(hit > 0);
}

#[test]
fn classifies_both_error_envelope_shapes() {
    // Canonical ToolResponse failure (code present).
    assert!(is_error_result(r#"{"code":"error","error":"boom"}"#));
    // A refusal by the run loop (handler Err / arg-decode / denial).
    assert!(is_error_result(&error_envelope(
        "tool argument decode failed: missing field `path`"
    )));
    assert!(is_error_result(&error_envelope("denied: not allowed")));
    // An external tool's `{"error":…}` object, no code.
    assert!(is_error_result(r#"{"error":"boom"}"#));
}

#[test]
fn successes_and_non_json_are_not_errors() {
    assert!(!is_error_result(r#"{"code":"ok","summary":"3 hits"}"#));
    assert!(!is_error_result(r#"{"code":"truncated","data":{"n":1}}"#));
    assert!(!is_error_result(r#"{"code":"ok","error":null}"#));
    // A nested data.error is not a top-level failure.
    assert!(!is_error_result(
        r#"{"code":"ok","data":{"error":"inner"}}"#
    ));
    assert!(!is_error_result("just some text"));
}

/// The byte lengths `cut` leaves of `count` `a`s, a character and eight
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: somewhere in the range the character goes across the
/// cut, and somewhere it ends at it.
fn kept(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("{}{character}bbbbbbbb", "a".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A trimmed text is cut before a character across the cut, its `…` inside
/// `max`.
#[test]
fn a_trimmed_text_is_cut_before_a_character_across_the_cut() {
    assert_eq!(
        kept(|text| trim(text, 8).len(), 1, 5),
        "é 8 8 8 7 8, € 8 8 6 7 8, 😀 8 5 6 7 8"
    );
    assert_eq!(trim(&"a".repeat(300), 200).len(), 200);
}

/// Every field an envelope cuts is within its cap, the `…` included.
#[test]
fn a_cut_field_is_within_its_cap() {
    let long = "a".repeat(1_000);
    let failed = ToolResponse::<()>::error(long.clone(), long.clone());
    assert_eq!(failed.summary.len(), MAX_SUMMARY_BYTES);
    assert_eq!(failed.error.expect("an error").len(), MAX_ERROR_BYTES);
    let capped = ToolResponse::truncated(long.clone(), (), long);
    assert_eq!(capped.next.expect("a next").len(), MAX_NEXT_BYTES);
}

/// A summary line is cut before a character across the cut, its `…` inside
/// the bytes asked for.
#[test]
fn a_summary_line_is_cut_before_a_character_across_the_cut() {
    let line = |text: &str| {
        let result = serde_json::json!({ "summary": text }).to_string();
        result_summary_line(&result, 8).map_or(0, |line| line.len())
    };
    assert_eq!(kept(line, 1, 5), "é 8 8 8 7 8, € 8 8 6 7 8, 😀 8 5 6 7 8");
}
