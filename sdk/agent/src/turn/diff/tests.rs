//! A step's diff: context rows, hunk headers, changed words, the fold, a new file.

use super::*;

fn numbered(n: usize) -> String {
    (1..=n).fold(String::new(), |all, at| all + &format!("line {at}\n"))
}

fn lines(plan: &DiffPlan) -> Vec<(Sign, usize, &str)> {
    plan.items
        .iter()
        .filter_map(|item| match item {
            Item::Line(line) => Some((line.sign, line.number(), line.text.as_str())),
            Item::Header(_) => None,
        })
        .collect()
}

#[test]
fn a_change_keeps_one_row_of_context_and_a_hunk_at_the_top_has_no_header() {
    let before = numbered(10);
    let after = before.replace("line 2\n", "line two\n");
    let plan = plan(Some(&before), &after, Extent::Step);
    assert_eq!((plan.added, plan.removed, plan.created), (1, 1, false));
    assert_eq!(
        lines(&plan),
        [
            (Sign::Context, 1, "line 1"),
            (Sign::Removed, 2, "line 2"),
            (Sign::Added, 2, "line two"),
            (Sign::Context, 3, "line 3"),
        ]
    );
    assert!(!plan
        .items
        .iter()
        .any(|item| matches!(item, Item::Header(_))));
}

#[test]
fn a_later_hunk_is_headed_by_the_definition_it_sits_in_and_its_lines() {
    let before = "fn one() {\n    a();\n}\n\nfn two() {\n    b();\n    c();\n}\n";
    let after = before.replace("b();", "bee();");
    let plan = plan(Some(before), &after, Extent::Step);
    assert_eq!(
        plan.items[0],
        Item::Header("fn two · lines 5–7".to_string())
    );
    assert_eq!(plan.old_end, 7);
    assert_eq!(plan.new_end, 7);
}

#[test]
fn the_words_that_changed_come_with_the_pair() {
    let plan = plan(
        Some("let a = f(30);\n"),
        "let a = f(cfg.n);\n",
        Extent::Step,
    );
    let words: Vec<Vec<Range<usize>>> = plan
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Line(line) if line.sign != Sign::Context => Some(line.words.clone()),
            _ => None,
        })
        .collect();
    let spans: Vec<(usize, usize)> = words
        .iter()
        .map(|ranges| (ranges[0].start, ranges[0].end))
        .collect();
    assert_eq!(spans, [(10, 12), (10, 15)]);
}

#[test]
fn a_long_diff_folds_after_twelve_rows_and_the_count_is_code_rows() {
    let before = numbered(60);
    let mut after = before.clone();
    for at in [5, 30, 55] {
        after = after.replace(&format!("line {at}\n"), &format!("changed {at}\n"));
    }
    let folded = plan(Some(&before), &after, Extent::Step);
    assert_eq!(folded.items.len(), 12);
    assert!(
        !matches!(folded.items.last(), Some(Item::Header(_))),
        "a fold never ends on a header"
    );
    let all = plan(Some(&before), &after, Extent::Preview(usize::MAX));
    let code = |plan: &DiffPlan| {
        plan.items
            .iter()
            .filter(|item| matches!(item, Item::Line(_)))
            .count()
    };
    assert_eq!(
        code(&folded) + folded.hidden,
        code(&all),
        "what is drawn and what is hidden are every code row"
    );
    assert_eq!(all.hidden, 0);
}

#[test]
fn a_new_file_shows_three_rows_and_no_header() {
    let plan = plan(None, &numbered(30), Extent::Step);
    assert!(plan.created);
    assert_eq!((plan.added, plan.removed), (30, 0));
    assert_eq!(plan.items.len(), 3);
    assert_eq!(plan.hidden, 27);
    assert!(plan.items.iter().all(|item| matches!(item, Item::Line(_))));
    let whole = self::plan(None, &numbered(30), Extent::Whole);
    assert_eq!((whole.items.len(), whole.hidden), (30, 0));
}
