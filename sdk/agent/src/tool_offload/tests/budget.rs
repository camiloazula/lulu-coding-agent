use super::*;
use std::fmt::Write as _;
use tempfile::TempDir;

#[test]
fn offload_budget_scales_with_window_and_clamps() {
    // Large window → capped at the default.
    assert_eq!(offload_budget(200_000), OFFLOAD_THRESHOLD);
    // Small local window (4096 tokens × 3 bytes / 8 = 1536) → scaled below the
    // cap. Tool output is measured at the request rate, not the prose one.
    assert_eq!(offload_budget(4096), 1536);
    // Unknown window → use the normal fixed cap, not the tiny-window floor.
    assert_eq!(offload_budget(0), OFFLOAD_THRESHOLD);
}

#[tokio::test]
async fn small_output_passes_through_unchanged() {
    let dir = TempDir::new().unwrap();
    let small = "fn main() {}";
    let out = offload_if_large_to(
        dir.path(),
        "call-1",
        "bash",
        small.to_string(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_eq!(out, small);
    // No file written.
    assert!(!dir
        .path()
        .join(test_layout("test-session").tool_cache)
        .join(spill_filename("test-run", "call-1"))
        .exists());
}

#[tokio::test]
async fn at_threshold_passes_through() {
    let dir = TempDir::new().unwrap();
    let exactly = "a".repeat(OFFLOAD_THRESHOLD);
    let out = offload_if_large_to(
        dir.path(),
        "call-2",
        "bash",
        exactly.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_eq!(out, exactly);
}

#[tokio::test]
async fn large_output_is_truncated_and_spilled() {
    let dir = TempDir::new().unwrap();
    let huge: String = (0..10_000)
        .map(|i| (b'A' + (i % 26) as u8) as char)
        .collect();
    let out = offload_if_large_to(
        dir.path(),
        "call-3",
        "bash",
        huge.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;

    // Spill file exists and has the original content.
    let spill = dir
        .path()
        .join(test_layout("test-session").tool_cache)
        .join(spill_filename("test-run", "call-3"));
    assert!(spill.exists(), "spill file must be written");
    let written = std::fs::read_to_string(&spill).unwrap();
    assert_eq!(written, huge);

    // Returned view is smaller than the original.
    assert!(out.chars().count() < huge.chars().count());

    // Returned view contains head + marker + tail signals.
    assert!(out.starts_with("ABCDEFG"), "head must lead the view");
    assert!(out.contains("truncated"));
    assert!(out.contains("read"));
    assert!(out.contains(".lulu/sessions/test-session/tool-cache/test-run-call-3.txt"));
}

#[tokio::test]
async fn truncated_view_preserves_tail() {
    // Tail is the last TAIL_CHARS of the original; we verify by
    // building a string whose last bytes are recognisable.
    let dir = TempDir::new().unwrap();
    let mut input = "x".repeat(8000);
    input.push_str("HEADER_END_OF_RESULT");
    let out = offload_if_large_to(dir.path(), "call-4", "bash", input, OFFLOAD_THRESHOLD).await;
    assert!(out.ends_with("HEADER_END_OF_RESULT"));
}

#[test]
fn build_truncated_view_omitted_count_is_accurate() {
    let input: String = "z".repeat(7000);
    let view = build_truncated_view(
        &input,
        ".lulu/sessions/test-session/tool-cache/x.txt",
        OFFLOAD_THRESHOLD,
    );
    let omitted = 7000 - HEAD_CHARS - TAIL_CHARS;
    assert!(view.contains(&format!("{omitted} chars truncated")));
}

#[test]
fn sanitize_call_id_replaces_unsafe_chars() {
    assert_eq!(sanitize_call_id("call/01"), "call_01");
    assert_eq!(sanitize_call_id("a b c"), "a_b_c");
    assert_eq!(sanitize_call_id("../etc/passwd"), "___etc_passwd");
}

#[test]
fn sanitize_call_id_preserves_safe_chars() {
    assert_eq!(
        sanitize_call_id("toolu_01abc-xyz_123"),
        "toolu_01abc-xyz_123"
    );
}

#[test]
fn sanitize_call_id_handles_empty() {
    assert_eq!(sanitize_call_id(""), "unknown");
}

#[test]
fn sanitize_call_id_caps_length() {
    let long = "a".repeat(200);
    let out = sanitize_call_id(&long);
    assert!(out.len() <= 80);
}

/// The unit of `WindowPlan::offload_chars` is characters: a result of exactly
/// that many multi-byte characters is over it in bytes and still under it in
/// characters, so it passes through; one more character spills.
#[tokio::test]
async fn threshold_counts_characters_not_bytes() {
    let dir = TempDir::new().unwrap();
    let exactly = "é".repeat(OFFLOAD_THRESHOLD);
    assert!(exactly.len() > OFFLOAD_THRESHOLD);
    let out = offload_if_large_to(
        dir.path(),
        "call-chars-1",
        "bash",
        exactly.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_eq!(out, exactly);

    let over = "é".repeat(OFFLOAD_THRESHOLD + 1);
    let out = offload_if_large_to(
        dir.path(),
        "call-chars-2",
        "bash",
        over.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_ne!(out, over);
}

/// A pretty envelope of a command whose output is `lines` lines long, as a
/// tool hands it to `spill_body`.
fn bash_envelope(code: &str, lines: usize) -> String {
    let output: String = (0..lines).fold(String::new(), |mut out, n| {
        let _ = writeln!(out, "line number {n}");
        out
    });
    serde_json::to_string_pretty(&serde_json::json!({
        "code": code,
        "summary": "ran it",
        "data": { "exit": 0, "output": output, "truncated": false },
    }))
    .unwrap()
}

/// The system prompt says `ok` means `data` is the whole result. A result cut
/// to its head and tail is not, so the view says `truncated`, says what to do
/// next, and no longer says that nothing was cut; the spill file keeps the
/// result as the tool made it.
#[tokio::test]
async fn a_spilled_envelope_says_it_is_partial_and_the_file_stays_whole() {
    let dir = TempDir::new().unwrap();
    let envelope = bash_envelope("ok", 600);
    let view = offload_if_large_to(
        dir.path(),
        "call-5",
        "bash",
        envelope.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;

    assert!(view.contains("\"code\": \"truncated\""), "{view}");
    assert!(!view.contains("\"code\": \"ok\""), "{view}");
    assert!(
        view.contains("\"next\": \"only the head and the tail"),
        "{view}"
    );
    assert!(view.contains("\"truncated\": true"), "{view}");
    assert!(!view.contains("\"truncated\": false"), "{view}");
    // The elided size and the spill path are still in the marker.
    assert!(view.contains("chars truncated. Full output: .lulu/sessions/test-session/tool-cache/test-run-call-5.txt"), "{view}");

    let spill = dir
        .path()
        .join(test_layout("test-session").tool_cache)
        .join(spill_filename("test-run", "call-5"));
    let file = std::fs::read_to_string(spill).unwrap();
    assert!(
        file.contains("\"code\": \"ok\""),
        "the file is the whole result"
    );
    assert!(file.contains("\"truncated\": false"));
}

/// The first characters of the view are the file's own (what the manifest
/// records as seen), apart from the words the marking changes.
#[tokio::test]
async fn the_marked_view_keeps_the_files_head_and_tail() {
    let dir = TempDir::new().unwrap();
    let envelope = bash_envelope("ok", 600);
    let view = offload_if_large_to(
        dir.path(),
        "call-6",
        "bash",
        envelope.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    let body = capabilities_core::spill_body(&envelope);
    let tail: String = body
        .chars()
        .skip(body.chars().count() - TAIL_CHARS)
        .collect();
    assert!(
        view.ends_with(&tail),
        "the tail is the file's last characters"
    );
    assert!(view.contains("line number 0\n"), "{view}");
}

/// An error keeps its code; only the flag that claims nothing was cut moves.
#[test]
fn an_excerpt_of_an_error_keeps_its_code() {
    let body = capabilities_core::spill_body(&bash_envelope("error", 600));
    let view = build_partial_view(&body, ".lulu/x.txt", OFFLOAD_THRESHOLD);
    assert!(view.contains("\"code\": \"error\""), "{view}");
    assert!(!view.contains("\"next\""), "{view}");
    assert!(view.contains("\"truncated\": true"), "{view}");
}

/// Only the envelope's own flag (or its `data`'s) says nothing was cut: a flag
/// of a nested entry is that entry's, and an envelope that has a `next` of its
/// own does not get a second one.
#[test]
fn only_the_top_level_flag_moves_and_an_own_next_is_kept() {
    let output = "line of output\n".repeat(600);
    let body = capabilities_core::spill_body(
        &serde_json::to_string_pretty(&serde_json::json!({
            "code": "ok",
            "summary": "listed",
            "next": "call again with offset 40",
            "data": {
                "truncated": false,
                "entries": [{ "name": "a", "truncated": false }],
                "output": output,
            },
        }))
        .unwrap(),
    );
    let view = build_partial_view(&body, ".lulu/x.txt", OFFLOAD_THRESHOLD);
    assert!(view.contains("\"code\": \"truncated\""), "{view}");
    assert_eq!(view.matches("\"next\":").count(), 1, "{view}");
    assert!(view.contains("call again with offset 40"), "{view}");
    assert!(view.contains("    \"truncated\": true"), "{view}");
    assert!(
        view.contains("\"truncated\": false"),
        "the entry's own flag stays: {view}"
    );
}

/// A key-looking line inside a text a tool returned is the tool's own words:
/// the lifted text under its heading is not marked.
#[test]
fn a_text_the_tool_returned_is_never_marked() {
    let output = format!(
        "  \"code\": \"ok\",\n    \"truncated\": false\n{}",
        "x\n".repeat(3000)
    );
    let envelope = serde_json::json!({
        "code": "ok",
        "data": { "output": output },
    })
    .to_string();
    let body = capabilities_core::spill_body(&envelope);
    let view = build_partial_view(&body, ".lulu/x.txt", OFFLOAD_THRESHOLD);
    assert!(view.contains("\"code\": \"truncated\""), "{view}");
    assert!(
        view.contains("  \"code\": \"ok\",\n    \"truncated\": false\n"),
        "{view}"
    );
}

/// A body that is not an envelope is cut as it is.
#[test]
fn a_plain_text_body_is_cut_without_marking() {
    let body = format!("  \"code\": \"ok\",\n{}", "y\n".repeat(5000));
    assert_eq!(
        build_partial_view(&body, ".lulu/x.txt", OFFLOAD_THRESHOLD),
        build_truncated_view(&body, ".lulu/x.txt", OFFLOAD_THRESHOLD)
    );
}
