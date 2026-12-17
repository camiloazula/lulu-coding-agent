//! The words the clients say live in `agent::present` (design spec §8,
//! §9.10, §9.11): no production code in `clients/cli`, `clients/acp` or
//! `clients/app` keeps its own copy of a problem title, an approval choice,
//! the compaction notice or the turn footer's format, and ACP writes no
//! status glyph of its own. A copy would drift, and an editor, the terminal
//! and the app would read a turn in different words. The scan reads the
//! app's source by path; the CLI does not depend on the app.

#![expect(
    clippy::expect_used,
    reason = "test harness: an unreadable source file should fail the test loudly"
)]

use std::fs;
use std::path::{Path, PathBuf};

use agent::present::{self, TurnProblem};

#[path = "../src/source_scan.rs"]
mod source_scan;
use source_scan::{is_test_file, production_lines, rust_files};

/// The literal that holds a shared word and is no copy of it, by the file
/// it is in and its exact text: the app's help line for the `y a n` keys.
/// It names the three approval choices in one sentence about those keys,
/// not as a choice's label, and rewording it would change words on a help
/// screen for the scan's sake.
const KEY_HELP_NAMES_THE_CHOICES: (&str, &str) = (
    "app/src/keymap/table.rs",
    "Allow once, allow for this session, deny; ↑↓ and enter work too",
);

/// The clients' source folders.
fn client_roots() -> Vec<PathBuf> {
    let clients = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("clients/")
        .to_path_buf();
    vec![
        clients.join("cli/src"),
        clients.join("acp/src"),
        clients.join("app/src"),
    ]
}

/// The string literals on a line of code, escapes kept as written.
fn literals(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = code.chars();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut literal = String::new();
        let mut escaped = false;
        for ch in chars.by_ref() {
            if escaped {
                literal.push(ch);
                escaped = false;
            } else if ch == '\\' {
                literal.push(ch);
                escaped = true;
            } else if ch == '"' {
                break;
            } else {
                literal.push(ch);
            }
        }
        found.push(literal);
    }
    found
}

/// Why a literal is a copy of a shared word: it holds a problem title
/// (`✗ The turn failed` too) or an approval choice, or it is the footer's
/// `… in` / `… out` facts.
fn copied_word(literal: &str) -> Option<&'static str> {
    if TurnProblem::ALL
        .iter()
        .any(|problem| literal.contains(problem.title()))
    {
        return Some("a problem title (agent::present::TurnProblem)");
    }
    if [present::ALLOW_ONCE, present::DENY_AND_SAY_WHY]
        .iter()
        .any(|choice| literal.contains(choice))
    {
        return Some("an approval choice (agent::present)");
    }
    if literal.contains(" messages → ") {
        return Some("the compaction notice (agent::present::compacted)");
    }
    if literal.contains(present::COMPACTING) {
        return Some("the in-turn compaction notice (agent::present::COMPACTING)");
    }
    if [present::COMPACTION_TRIED, present::COMPACTED_STILL_FULL]
        .iter()
        .any(|words| literal.contains(words))
    {
        return Some("what a refusal says of the in-turn compaction (agent::present)");
    }
    if literal.contains(". Use one of: ") {
        return Some("an unknown setting's words (agent::present::unknown_setting)");
    }
    if [
        present::STEP_DENIED,
        present::STEP_STOPPED,
        present::STEP_NO_RESULT,
    ]
    .iter()
    .any(|why| literal.contains(why))
    {
        return Some("why a step settled (agent::present::unfinished_step)");
    }
    if literal.ends_with("} in") || literal.ends_with("} out") {
        return Some("the turn footer's format (agent::present::footer)");
    }
    None
}

/// ACP's glyphs come from `agent::present::glyph`; the TUI's from its own
/// vocabulary, which its glyph scan guards (and where `→` is also a key's
/// name).
fn copied_glyph(literal: &str) -> Option<&'static str> {
    use agent::present::glyph::{FAILED, INCOMPLETE, NOTICE, RETRIED};
    [FAILED, INCOMPLETE, NOTICE, RETRIED, "⚠"]
        .iter()
        .any(|glyph| literal.contains(glyph))
        .then_some("a status glyph (agent::present::glyph)")
}

fn offenders_in(path: &Path, source: &str) -> Vec<String> {
    let acp = path.components().any(|part| part.as_os_str() == "acp");
    let (exempt_file, exempt_literal) = KEY_HELP_NAMES_THE_CHOICES;
    let exempt_here = path.ends_with(exempt_file);
    production_lines(source)
        .into_iter()
        .flat_map(|(at, code)| {
            literals(code).into_iter().filter_map(move |literal| {
                if exempt_here && literal == exempt_literal {
                    return None;
                }
                copied_word(&literal)
                    .or_else(|| copied_glyph(&literal).filter(|_| acp))
                    .map(|why| format!("{}:{at}: \"{literal}\" is {why}", path.display()))
            })
        })
        .collect()
}

#[test]
fn no_client_keeps_its_own_copy_of_a_shared_word() {
    let mut files = Vec::new();
    for root in client_roots() {
        let mut found = Vec::new();
        rust_files(&root, &mut found);
        files.extend(
            found
                .into_iter()
                .filter(|path| !is_test_file(path.strip_prefix(&root).expect("under its root"))),
        );
    }
    assert!(files.iter().any(|path| path.ends_with("acp/src/turn.rs")));
    assert!(files
        .iter()
        .any(|path| path.ends_with("app/src/keymap/table.rs")));
    assert!(files
        .iter()
        .any(|path| path.ends_with("turn/render/problem.rs")));
    let offenders: Vec<String> = files
        .iter()
        .flat_map(|path| {
            let source = fs::read_to_string(path).expect("a source file");
            offenders_in(path, &source)
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "the words both clients say come from agent::present:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_scan_sees_a_copy_in_a_longer_literal_but_not_a_comment_or_a_test() {
    let source = "let a = \"The turn failed\";\n\
                  // \"Lulu could not run the turn\" in a comment\n\
                  let b = format!(\"{} in\", n);\n\
                  let c = \"The turn failed because\";\n\
                  let d = present::footer(1, 2, 3); // \"The turn failed\"\n\
                  let e = \"say \\\"hi\\\"\";\n\
                  #[cfg(test)]\n\
                  mod tests {\n\
                  let f = \"Stopped before finishing\";\n\
                  }\n";
    let found: Vec<String> = offenders_in(Path::new("x.rs"), source);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found[0].starts_with("x.rs:1: \"The turn failed\""));
    assert!(found[1].starts_with("x.rs:3: \"{} in\""));
    assert!(found[2].starts_with("x.rs:4: \"The turn failed because\""));
    let acp = offenders_in(Path::new("acp/src/turn.rs"), "let a = \"⚠ {message}\";\n");
    assert_eq!(acp.len(), 1, "{acp:?}");
    assert!(offenders_in(Path::new("cli/src/keymap.rs"), "let k = \"←→\";\n").is_empty());
    let (exempt_file, exempt_literal) = KEY_HELP_NAMES_THE_CHOICES;
    let help = format!("let h = \"{exempt_literal}\";\n");
    assert!(offenders_in(Path::new(exempt_file), &help).is_empty());
    let elsewhere = offenders_in(Path::new("app/src/views/approval.rs"), &help);
    assert_eq!(elsewhere.len(), 1, "{elsewhere:?}");
    let longer = format!("let h = \"{exempt_literal}.\";\n");
    assert_eq!(offenders_in(Path::new(exempt_file), &longer).len(), 1);
    assert!(is_test_file(Path::new("src/turn/render/tests.rs")));
    assert!(is_test_file(Path::new(
        "src/panels/render_tests/screens_tests.rs"
    )));
    assert!(!is_test_file(Path::new("src/turn/render.rs")));
}
