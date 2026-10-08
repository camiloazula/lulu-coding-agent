use super::*;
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
