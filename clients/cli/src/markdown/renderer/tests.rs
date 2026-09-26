use super::*;

#[test]
fn strip_tldr_removes_all_case_variants() {
    let input = "## TL;DR — what and why\n\nThe TLDR is: use tl:dr blocks.\n";
    let out = strip_tldr_sections(input);
    assert!(
        !out.to_ascii_lowercase().contains("tl;dr")
            && !out.to_ascii_lowercase().contains("tldr")
            && !out.to_ascii_lowercase().contains("tl:dr"),
        "TL;DR token still present:\n{out}",
    );
}
