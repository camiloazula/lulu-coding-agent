//! Text search: literal and regex matches, case and words, context, globs, the cap, binaries.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use std::io::Write;
use tempfile::tempdir;

fn write(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::File::create(&path)
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
}

#[test]
fn literal_match_counts_all_occurrences() {
    let tmp = tempdir().unwrap();
    write(
        tmp.path(),
        "src/a.rs",
        "fn parse_window() {}\nlet x = parse_window();\n// parse_window again\n",
    );
    let out = text_search("parse_window", tmp.path(), &TextSearchOptions::default()).unwrap();
    assert_eq!(out.hits.len(), 3, "got {:?}", out.hits);
    assert_eq!(out.hits[0].line, 1);
    assert_eq!(out.files_scanned, 1, "the one text file was scanned");
}

#[test]
fn literal_does_not_treat_pattern_as_regex() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.txt", "a.b\naxb\n");
    // In literal mode `a.b` matches only the literal "a.b", not "axb".
    let hits = text_search("a.b", tmp.path(), &TextSearchOptions::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 1);
}

#[test]
fn single_file_root_reports_filename() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "only.rs", "needle here\n");
    let file = tmp.path().join("only.rs");
    let hits = text_search("needle", &file, &TextSearchOptions::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0].file, "only.rs",
        "single-file root must keep the name"
    );
}

#[test]
fn case_insensitive_literal() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.txt", "Hello World\n");
    let options = TextSearchOptions {
        case_insensitive: true,
        ..TextSearchOptions::default()
    };
    assert_eq!(
        text_search("hello", tmp.path(), &options)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert_eq!(
        text_search("hello", tmp.path(), &TextSearchOptions::default())
            .unwrap()
            .hits
            .len(),
        0
    );
}

#[test]
fn regex_mode() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.rs", "fn foo() {}\nfn bar() {}\n");
    let options = TextSearchOptions {
        regex: true,
        ..TextSearchOptions::default()
    };
    assert_eq!(
        text_search(r"fn \w+\(\)", tmp.path(), &options)
            .unwrap()
            .hits
            .len(),
        2
    );
}

#[test]
fn invalid_regex_errors() {
    let tmp = tempdir().unwrap();
    let options = TextSearchOptions {
        regex: true,
        ..TextSearchOptions::default()
    };
    assert!(text_search("(unclosed", tmp.path(), &options).is_err());
}

#[test]
fn whole_word_excludes_substring_matches() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.rs", "let id = 1;\nlet width = 2;\n");
    let options = TextSearchOptions {
        whole_word: true,
        ..TextSearchOptions::default()
    };
    // `id` as a whole word hits line 1 only, not `width`.
    let hits = text_search("id", tmp.path(), &options).unwrap().hits;
    assert_eq!(hits.len(), 1, "got {hits:?}");
    assert_eq!(hits[0].line, 1);
    // Without whole_word the substring inside `width` matches too.
    assert_eq!(
        text_search("id", tmp.path(), &TextSearchOptions::default())
            .unwrap()
            .hits
            .len(),
        2
    );
}

#[test]
fn context_captures_before_and_after() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.rs", "one\ntwo\nTARGET\nfour\nfive\n");
    let options = TextSearchOptions {
        context: 1,
        ..TextSearchOptions::default()
    };
    let hits = text_search("TARGET", tmp.path(), &options).unwrap().hits;
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.line, 3);
    assert_eq!(hit.before.len(), 1);
    assert_eq!(hit.before[0].text, "two");
    assert_eq!(hit.before[0].line, 2);
    assert_eq!(hit.after.len(), 1);
    assert_eq!(hit.after[0].text, "four");
    assert_eq!(hit.after[0].line, 4);
}

#[test]
fn include_glob_restricts_to_matching_files() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.rs", "needle\n");
    write(tmp.path(), "b.txt", "needle\n");
    let options = TextSearchOptions {
        include_globs: vec!["*.rs".to_string()],
        ..TextSearchOptions::default()
    };
    let out = text_search("needle", tmp.path(), &options).unwrap();
    assert_eq!(out.hits.len(), 1);
    assert_eq!(out.hits[0].file, "a.rs");
    // The glob narrowed the walk to the single .rs file.
    assert_eq!(out.files_scanned, 1, "only a.rs survived the include glob");
}

#[test]
fn exclude_glob_drops_matching_files() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.rs", "needle\n");
    write(tmp.path(), "b.txt", "needle\n");
    let options = TextSearchOptions {
        exclude_globs: vec!["*.txt".to_string()],
        ..TextSearchOptions::default()
    };
    let hits = text_search("needle", tmp.path(), &options).unwrap().hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].file, "a.rs");
}

#[test]
fn limit_caps_total_hits() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a.rs", "x\nx\nx\nx\nx\n");
    let options = TextSearchOptions {
        limit: Some(2),
        ..TextSearchOptions::default()
    };
    assert_eq!(
        text_search("x", tmp.path(), &options).unwrap().hits.len(),
        2
    );
}

/// Past the limit the search keeps counting and keeps no line: the
/// outcome knows every matching line and the files they are in, in files
/// the limit was already spent before reaching too.
#[test]
fn a_capped_search_counts_every_match_and_where_it_is() {
    let tmp = tempdir().unwrap();
    write(tmp.path(), "a/one.rs", "x\nx\nx\n");
    write(tmp.path(), "b/two.rs", "x\nnothing\nx\n");
    write(tmp.path(), "b/none.rs", "nothing\n");
    let options = TextSearchOptions {
        limit: Some(2),
        ..TextSearchOptions::default()
    };
    let out = text_search("x", tmp.path(), &options).unwrap();
    assert_eq!(out.hits.len(), 2);
    assert_eq!(out.matches, 5);
    let mut by_file = out.by_file.clone();
    by_file.sort();
    assert_eq!(
        by_file,
        [("a/one.rs".to_string(), 3), ("b/two.rs".to_string(), 2)]
    );
    assert_eq!(out.files_scanned, 3);

    // A search under its limit counts the same lines it keeps.
    let whole = text_search("x", tmp.path(), &TextSearchOptions::default()).unwrap();
    assert_eq!(whole.matches, whole.hits.len());
}

/// A match that is only counted takes no context: the lines after the
/// last kept hit stop where the next match begins.
#[test]
fn a_counted_match_adds_no_context_to_a_kept_hit() {
    let tmp = tempdir().unwrap();
    write(
        tmp.path(),
        "a.rs",
        "x one\nbetween\nx two\nafter two\nx three\n",
    );
    let options = TextSearchOptions {
        limit: Some(1),
        context: 1,
        ..TextSearchOptions::default()
    };
    let out = text_search("x", tmp.path(), &options).unwrap();
    assert_eq!(out.matches, 3);
    assert_eq!(out.hits.len(), 1);
    let after: Vec<&str> = out.hits[0].after.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(after, ["between"]);
}

#[test]
fn skips_binary_files() {
    let tmp = tempdir().unwrap();
    // A NUL byte marks the file as binary; ripgrep stops searching it.
    write(tmp.path(), "blob.bin", "needle\0needle\n");
    write(tmp.path(), "text.txt", "needle\n");
    let hits = text_search("needle", tmp.path(), &TextSearchOptions::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1, "got {hits:?}");
    assert_eq!(hits[0].file, "text.txt");
}
