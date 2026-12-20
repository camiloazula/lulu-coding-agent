//! Thoughts that are not loops, and must never be cut: what the engine
//! fixtures hold of real thoughts, what a model writes that only looks like a
//! loop (a list, a quote, a walk), and the repository's own text.

use super::shapes::{prose, Jitter};
use super::*;
use crate::run::stream::stale_meter::StalePolicy;

/// The share of stale grams above which a thought is never expected to stay.
pub(super) const WORST_NEGATIVE_PERCENT: usize = 60;

/// Every thought the engine fixtures hold (`sdk/providers/tests/fixtures/engines`):
/// text under a `reasoning_content`, `thinking` or `reasoning` key, over 200
/// bytes, each different thought once. The path of the file is returned with it.
pub(super) fn fixture_thoughts() -> Vec<(String, String)> {
    fn walk(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map {
                    if let ("reasoning_content" | "thinking" | "reasoning", Some(text)) =
                        (key.as_str(), inner.as_str())
                    {
                        if text.len() > 200 && !found.iter().any(|seen| seen == text) {
                            found.push(text.to_string());
                        }
                    }
                    walk(inner, found);
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    fn files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                files(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "json") {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../providers/tests/fixtures/engines");
    let mut paths = Vec::new();
    files(&root, &mut paths);
    let mut thoughts: Vec<(String, String)> = Vec::new();
    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut found = Vec::new();
        walk(&value, &mut found);
        for thought in found {
            if !thoughts.iter().any(|(_, seen)| *seen == thought) {
                let name = path.strip_prefix(&root).unwrap_or(&path).display();
                thoughts.push((name.to_string(), thought));
            }
        }
    }
    thoughts
}

/// The repository's files with the extension `ext`, outside `target` and
/// `.git`, in a fixed order.
pub(super) fn repo_files(ext: &str) -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, ext: &str, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                let name = path.file_name().and_then(|name| name.to_str());
                if !matches!(name, Some("target" | ".git")) {
                    walk(&path, ext, found);
                }
            } else if path.extension().is_some_and(|found| found == ext) {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    walk(&root, ext, &mut found);
    found
}

/// Thoughts that quote, list and walk, built to the shapes a model really
/// writes: each is a name and its text.
pub(super) fn constructed() -> Vec<(&'static str, String)> {
    let names = |from: usize, count: usize| -> Vec<String> {
        (0..count)
            .map(|at| prose(from + at, 1).trim().to_string())
            .collect()
    };
    let mut jitter = Jitter::new();
    let mut shapes = Vec::new();
    // A draft, then its revision: every fourth sentence is new.
    let draft = prose(0, 260);
    let sentences: Vec<&str> = draft.split(". ").collect();
    let revision: Vec<String> = sentences
        .iter()
        .enumerate()
        .map(|(at, sentence)| {
            if at % 4 == 3 {
                prose(3000 + at * 12, 12).trim().to_string()
            } else {
                (*sentence).to_string()
            }
        })
        .collect();
    shapes.push((
        "a draft then its revision",
        format!("{draft}\n\nLet me revise it:\n\n{}", revision.join(". ")),
    ));
    // One tool result quoted twice, with a remark between.
    let result: String = names(100, 40)
        .iter()
        .enumerate()
        .map(|(line, name)| {
            format!("sdk/agent/src/run/stream/{name}.rs:{}:    pub(super) fn {name}(&self) -> usize {{\n", 10 + line * 7)
        })
        .collect::<Vec<String>>().concat();
    shapes.push((
        "a tool result quoted twice",
        format!(
            "{}\n{result}\nSo the result says:\n{result}",
            prose(500, 80)
        ),
    ));
    // A plan, restated once before acting.
    let plan: String = (0..12)
        .map(|step| format!("{}. {}\n", step + 1, prose(700 + step * 10, 9).trim()))
        .collect::<Vec<String>>()
        .concat();
    shapes.push((
        "a plan restated once",
        format!(
            "{}\nThe plan:\n{plan}\nNow, to act on the plan:\n{plan}",
            prose(600, 60)
        ),
    ));
    // A checklist of 20 different files.
    let checklist: String = names(900, 20)
        .iter()
        .map(|name| format!("- [ ] Check `sdk/agent/src/run/{name}.rs`\n"))
        .collect::<Vec<String>>()
        .concat();
    shapes.push((
        "a checklist of 20 files",
        format!("{}\n{checklist}", prose(800, 50)),
    ));
    // A list of deep absolute paths.
    let paths: String = names(1200, 40)
        .iter()
        .map(|name| format!("/home/user/lulu-coding-agent/sdk/agent/src/run/stream/{name}.rs\n"))
        .collect::<Vec<String>>()
        .concat();
    shapes.push((
        "a list of deep paths",
        format!("{}\n{paths}", prose(1100, 50)),
    ));
    // Numbered files.
    let numbered: String = names(1500, 40)
        .iter()
        .enumerate()
        .map(|(at, name)| format!("{}. sdk/agent/src/run/{name}.rs\n", at + 1))
        .collect::<Vec<String>>()
        .concat();
    shapes.push(("numbered files", format!("{}\n{numbered}", prose(1400, 50))));
    // Grep output with line numbers.
    let grep: String = names(1800, 60)
        .iter()
        .map(|name| {
            let line = 1 + jitter.below(900);
            format!("sdk/agent/src/run/{name}.rs:{line}:    let {name} = self.{name}.clone();\n")
        })
        .collect::<Vec<String>>()
        .concat();
    shapes.push((
        "grep output with line numbers",
        format!("{}\n{grep}", prose(1700, 50)),
    ));
    // A walk over files with a template: "Let me check X: it has Y."
    let descriptions = [
        "a struct",
        "two functions",
        "a test module",
        "a constant",
        "an enum",
        "a trait",
    ];
    let walk: String = names(2100, 40)
        .iter()
        .map(|name| {
            format!(
                "Let me check {name}.rs: it has {}.\n",
                jitter.pick(&descriptions)
            )
        })
        .collect::<Vec<String>>()
        .concat();
    shapes.push(("a template walk", format!("{}\n{walk}", prose(2000, 50))));
    // A long fenced code quote.
    let code: String = names(2400, 50)
        .iter()
        .map(|name| format!("    if self.{name}.is_empty() {{\n        return Err(Error::Missing(\"{name}\"));\n    }}\n"))
        .collect::<Vec<String>>().concat();
    shapes.push((
        "a long fenced code quote",
        format!(
            "{}\n```rust\nfn check(&self) -> Result<(), Error> {{\n{code}    Ok(())\n}}\n```\n",
            prose(2300, 50)
        ),
    ));
    shapes
}

/// Whether `text` is cut by the watch, in pieces of 61 characters.
fn is_cut(text: &str) -> bool {
    cut_in_pieces(text, 61).is_some()
}

/// The real thoughts of the engine fixtures (58 when this was written, 73 KB,
/// none over 5 KB) are never cut, and none is as stale as 60%.
#[test]
fn the_engine_fixtures_thoughts_are_never_cut() {
    let thoughts = fixture_thoughts();
    assert!(
        thoughts.len() >= 50,
        "found the fixtures: {}",
        thoughts.len()
    );
    for (name, text) in thoughts {
        assert!(!is_cut(&text), "{name}");
        let peak = peak_of(&text);
        assert!(peak <= WORST_NEGATIVE_PERCENT, "{name}: {peak}%");
        // Nor without the second condition: the margin is the meter's own.
        let plain = StalePolicy {
            needs_nothing_new: false,
            ..StalePolicy::THINKING
        };
        assert!(
            peak_under(plain, &text) <= WORST_NEGATIVE_PERCENT,
            "{name}: {}% without the second condition",
            peak_under(plain, &text)
        );
    }
}

/// What a model writes that is made of the same words and says something
/// each time: a draft and its revision, a result quoted twice, a plan
/// restated once, a checklist, deep paths, numbered files, grep output, a
/// walk with a template, a long code quote.
#[test]
fn lists_quotes_and_walks_are_never_cut() {
    for (name, text) in constructed() {
        assert!(!is_cut(&text), "{name}");
        let peak = peak_of(&text);
        assert!(peak <= WORST_NEGATIVE_PERCENT, "{name}: {peak}%");
    }
}

/// Distinct names under a shared prefix are runs the thought has said before
/// at every line: a list of deep paths is 68% stale. It is a list because it
/// holds a word the thought never said, in every window; that is what the
/// meter's second condition reads.
#[test]
fn a_list_of_deep_paths_is_spared_by_its_new_names() {
    let (_, paths) = constructed()
        .into_iter()
        .find(|(name, _)| *name == "a list of deep paths")
        .expect("the list");
    let plain = StalePolicy {
        needs_nothing_new: false,
        ..StalePolicy::THINKING
    };
    assert!(peak_under(plain, &paths) > WORST_NEGATIVE_PERCENT);
    assert_eq!(peak_of(&paths), 0, "no window is judged");
}

/// A draft said once and then said again, as the revision it is, is nothing
/// like a loop; said a third time it begins to look like one, and said many
/// times it is.
#[test]
fn a_draft_said_three_times_is_not_yet_a_loop_and_many_times_is() {
    let draft = prose(0, 260);
    let twice = format!("{draft}\n\n{draft}");
    assert_eq!(peak_of(&twice), 0);
    assert!(!is_cut(&twice));
    let thrice = format!("{twice}\n\n{draft}");
    assert!(peak_of(&thrice) > 40, "{}", peak_of(&thrice));
    assert!(!is_cut(&format!("{}\n\n{draft}", prose(900, 200))));
    assert!(is_cut(&draft.repeat(6)), "six copies of it are a loop");
}

/// The repository's markdown is never cut and never as stale as 60% (the
/// notices files, which hold one licence text under each crate that carries
/// it, are generated lists and not prose a model writes).
#[test]
fn the_repositorys_markdown_is_never_cut() {
    let files: Vec<_> = repo_files("md")
        .into_iter()
        .filter(|path| {
            !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("THIRD-PARTY-NOTICES"))
        })
        .collect();
    assert!(files.len() > 40, "found the repository's markdown");
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(!is_cut(&text), "{}", path.display());
        let peak = peak_of(&text);
        assert!(
            peak <= WORST_NEGATIVE_PERCENT,
            "{}: {peak}%",
            path.display()
        );
    }
}

/// The repository's Rust is cut only where it is a table of cases that say
/// the same thing at every row (a test that pins a wire format, one for each
/// event): none of its production code is, and no more than one test file in
/// a hundred.
#[test]
fn the_repositorys_rust_is_cut_only_in_its_tables_of_cases() {
    let mut tests = 0;
    let mut cut_tests = Vec::new();
    let mut worst = (0, String::new());
    for path in repo_files("rs") {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let test_code = path.to_string_lossy().contains("test");
        tests += usize::from(test_code);
        if test_code {
            if is_cut(&text) {
                cut_tests.push(path.display().to_string());
            }
        } else {
            let peak = peak_of(&text);
            assert!(!is_cut(&text), "{}", path.display());
            if peak > worst.0 {
                worst = (peak, path.display().to_string());
            }
        }
    }
    assert!(tests > 500, "found the repository's tests: {tests}");
    assert!(
        cut_tests.len() * 100 <= tests,
        "{} of {tests} test files are cut: {cut_tests:?}",
        cut_tests.len()
    );
    assert!(worst.0 < 80, "{worst:?}");
}
