//! Which pipelines stopped at their own `head`: one alone, banners, several searches.

use super::*;

fn hits(n: usize, prefix: &str) -> String {
    (1..=n)
        .map(|i| format!("{prefix}/a.rs:{i}:    x"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn limits(command: &str, stdout: &str) -> Vec<usize> {
    head_cuts(command, stdout)
        .into_iter()
        .map(|cut| cut.limit)
        .collect()
}

#[test]
fn a_lone_pipeline_at_its_limit_is_cut() {
    let thirty = hits(30, "src");
    let cuts = head_cuts("grep -rn x . | head -30", &format!("{thirty}\n"));
    assert_eq!(cuts.len(), 1);
    assert_eq!(cuts[0].limit, 30);
    assert!(cuts[0].alone && cuts[0].after.is_none());
    assert_eq!(cuts[0].commands[0][0], "grep");
    for form in ["head -n 30", "head -n30", "head --lines=30", "head -n 30 -"] {
        let want: &[usize] = if form.ends_with('-') { &[] } else { &[30] };
        assert_eq!(
            limits(&format!("grep -rn x . 2>&1 | {form}"), &thirty),
            want,
            "{form}"
        );
    }
    // Under the limit, or no head, or a head of its own file.
    assert!(head_cuts("grep -rn x . | head -30", &hits(29, "src")).is_empty());
    assert!(head_cuts("grep -rn x .", &thirty).is_empty());
    assert!(head_cuts("head -30 notes.txt", &thirty).is_empty());
    assert!(head_cuts("grep x . | head -c 30", &thirty).is_empty());
    assert!(head_cuts("grep x . | tail -30", &thirty).is_empty());
    // No number is head's 10.
    assert_eq!(limits("grep -rn x . | head", &hits(10, "src")), [10]);
}

/// Turn 2 of session 1ead766d: a banner, then a search cut at 60. The
/// banner made the output 61 lines, and the old count found no cut.
#[test]
fn a_banner_before_the_search_is_not_counted() {
    let command = "cd /Users/camilo/Development/lulu-coding-agent\n\
         echo \"===== SHELL / COMMAND EXEC =====\"\n\
         grep -rn --include=*.rs -E \"Command::new|\\.args\\(|\\.spawn|\\.output\\(|\\.status\\(|process::Command|Command::new\" . | grep -v '/target/' | grep -v '/tests/' | grep -v '\\.rs:.*//' | head -60";
    let stdout = format!(
        "===== SHELL / COMMAND EXEC =====\n{}\n",
        hits(60, "./clients/app/src")
    );
    let cuts = head_cuts(command, &stdout);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0].limit, 60);
    assert_eq!(
        cuts[0].after.as_deref(),
        Some("===== SHELL / COMMAND EXEC =====")
    );
    assert!(!cuts[0].alone);
    // 59 lines and the banner: not cut.
    let short = format!(
        "===== SHELL / COMMAND EXEC =====\n{}\n",
        hits(59, "./clients/app/src")
    );
    assert!(head_cuts(command, &short).is_empty());
}

/// The YAML scan of the same turn: two searches, each behind its banner
/// and each with its own `head -20`. The first was cut (the loader was in
/// what it left out); the second was not.
#[test]
fn each_pipeline_of_a_multi_search_line_is_judged_alone() {
    let command = "cd /Users/camilo/Development/lulu-coding-agent\n\
         echo \"===== CONFIG SDK =====\"\n\
         grep -rn --include=*.rs -E \"from_str|from_slice|from_reader|serde_json|toml::|yaml|from_value|\\.parse\\(|regex::\" sdk/config/src/ 2>/dev/null | grep -v '/tests/' | head -20\n\
         echo \"===== GIT SOURCE (plugins) =====\"\n\
         grep -rn --include=*.rs -E \"Command::new|\\.args|\\.env\\(|git|protocol|GIT_\" capabilities/plugins/src/source.rs | head -20";
    let stdout = format!(
        "===== CONFIG SDK =====\n{}\n===== GIT SOURCE (plugins) =====\n{}\n",
        hits(20, "sdk/config/src/schema"),
        hits(12, "capabilities/plugins/src")
    );
    let cuts = head_cuts(command, &stdout);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0].after.as_deref(), Some("===== CONFIG SDK ====="));
    assert_eq!(cuts[0].commands[0][0], "grep");
    // Both cut.
    let both = format!(
        "===== CONFIG SDK =====\n{}\n===== GIT SOURCE (plugins) =====\n{}\n",
        hits(20, "sdk/config/src/schema"),
        hits(20, "capabilities/plugins/src")
    );
    assert_eq!(limits(command, &both), [20, 20]);
    // Two searches with no banner between them print into one part.
    assert!(head_cuts("grep a . | head -5; grep b . | head -5", &hits(10, "src")).is_empty());
    // A list after the head is read too.
    assert_eq!(
        limits(
            "grep x . | head -5; echo done",
            &format!("{}\ndone\n", hits(5, "src"))
        ),
        [5]
    );
}

/// A part next to an empty banner (`echo ""`) could end at any empty line,
/// and is not judged; a banner that is not in the output, or not in the
/// order of the line, stops the reading.
#[test]
fn what_cannot_be_told_apart_is_not_judged() {
    let five = hits(5, "src");
    assert!(head_cuts(
        "grep a . | head -5; echo \"\"; echo '== b =='",
        &format!("{five}\n\n== b ==\n")
    )
    .is_empty());
    // After a plain banner that follows the empty one it is judged.
    assert_eq!(
        limits(
            "grep a .; echo \"\"; echo '== b =='; grep b . | head -5",
            &format!("x\n\n== b ==\n{five}\n")
        ),
        [5]
    );
    assert!(head_cuts("echo '== a =='; grep a . | head -5", &format!("{five}\n")).is_empty());
    for command in [
        "echo -n x; grep a . | head -5",
        "echo \"$HOME\"; grep a . | head -5",
        "(grep a . | head -5)",
        "for f in *; do grep a $f | head -5; done",
        "grep $(cat p) . | head -5",
    ] {
        assert!(head_cuts(command, &five).is_empty(), "{command}");
    }
}
