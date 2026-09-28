use super::*;

#[test]
fn a_task_list_keeps_its_markdown_boxes_not_status_glyphs() {
    let lines = render_markdown_block("- [x] done\n- [ ] open\n", 40);
    let text: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    assert!(text.iter().any(|row| row.contains("[x] done")), "{text:?}");
    assert!(text.iter().any(|row| row.contains("[ ] open")), "{text:?}");
}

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
