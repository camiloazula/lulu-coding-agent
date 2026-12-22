//! Citations: read from a text, quoted calls, test lines, and the file a path resolves to.

use super::*;

fn cited(text: &str) -> Vec<(String, Vec<(usize, usize)>)> {
    citations(text)
        .into_iter()
        .map(|citation| (citation.path, citation.ranges))
        .collect()
}

/// The citations of session 1ead766d's report, as it wrote them.
#[test]
fn the_citations_of_a_text_are_read() {
    assert_eq!(
        cited("Windows has no backend. (`sandbox.rs:20-21, 1174-1208`)"),
        [("sandbox.rs".to_string(), vec![(20, 21), (1174, 1208)])]
    );
    assert_eq!(
        cited("`capabilities/plugins/src/hooks.rs:69-73` compiles it (`pattern.is_match(tool)` at line 87)."),
        [("capabilities/plugins/src/hooks.rs".to_string(), vec![(69, 73)])]
    );
    assert_eq!(
        cited("in **test files** (`key_variable_tests.rs:13`, `tests.rs:110`); I did not"),
        [
            ("key_variable_tests.rs".to_string(), vec![(13, 13)]),
            ("tests.rs".to_string(), vec![(110, 110)])
        ]
    );
    assert_eq!(
        cited("re-reads it. (`secure-storage.rs:66-93`)"),
        [("secure-storage.rs".to_string(), vec![(66, 93)])]
    );
    // No citation: an address, a time, a ratio, a bare name.
    for text in [
        "http://example.com:8080/x",
        "at 12:30 the build ran",
        "a ratio of 3:1",
        "`sandbox.rs` has no Windows backend",
        "see Cargo.toml:abc",
    ] {
        assert!(citations(text).is_empty(), "{text}");
    }
}

#[test]
fn a_quoted_call_is_its_last_name() {
    assert_eq!(
        quoted_calls("`unwrap()` on parse results (e.g. `withheld_key.rs:80`, `ProviderName::new(...).unwrap()`)"),
        [
            ("unwrap()".to_string(), "unwrap".to_string()),
            ("ProviderName::new(...).unwrap()".to_string(), "unwrap".to_string())
        ]
    );
    assert_eq!(
        quoted_calls("(`pattern.is_match(tool)` at line 87)"),
        [("pattern.is_match(tool)".to_string(), "is_match".to_string())]
    );
    assert!(quoted_calls("`sandbox.rs:1-20` and `Plan`").is_empty());
    // Line 80 of withheld_key.rs holds `unwrap_or_else`, not `unwrap`.
    let line = "            .unwrap_or_else(|| PathBuf::from(\".lulu/config.yaml\"));";
    assert!(!calls(line, "unwrap"));
    assert!(calls(line, "unwrap_or_else"));
    assert!(calls("x.unwrap();", "unwrap"));
    assert_eq!(
        named_lines("(`pattern.is_match(tool)` at line 87)"),
        [(87, 87)]
    );
    assert_eq!(named_lines("lines 12-14 and outline 3"), [(12, 14)]);
}

#[test]
fn a_test_line_is_told_by_its_path_or_its_cfg_test() {
    let lines: Vec<String> = ["fn a() {}", "#[cfg(test)]", "mod tests {", "}"]
        .iter()
        .map(|line| (*line).to_string())
        .collect();
    assert!(!is_test_line("src/a.rs", &lines, 1));
    assert!(is_test_line("src/a.rs", &lines, 3));
    assert!(is_test_line("sdk/config/src/schema/tests.rs", &lines, 1));
    assert!(!is_test_line("docs/a.md", &lines, 3));
    assert!(claims_non_test("appears in a few non-test paths"));
    assert!(!claims_non_test("only in tests"));
}

#[test]
fn a_path_resolves_to_a_shown_file_a_file_on_disk_or_a_near_name() {
    let dir = tempfile::tempdir().expect("temp workspace");
    let root = dir.path().to_path_buf();
    for file in [
        "sdk/secure-storage/src/lib.rs",
        "sdk/keyed-http/src/lib.rs",
        "src/other.rs",
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "fn a() {}\n").unwrap();
    }
    let mut shown = Shown::default();
    let lib = root
        .join("sdk/secure-storage/src/lib.rs")
        .to_string_lossy()
        .into_owned();
    shown.add(&lib, 1, 100);
    let roots = [root];
    let mut resolver = Resolver::new(&shown, &roots);
    assert_eq!(
        resolver.resolve("secure-storage/src/lib.rs"),
        Resolved::Shown(vec![lib.clone()])
    );
    assert!(matches!(resolver.resolve("other.rs"), Resolved::Unshown(found) if found.len() == 1));
    assert_eq!(
        resolver.resolve("secure-storage.rs"),
        Resolved::Missing(Some("sdk/secure-storage/src/lib.rs".to_string()))
    );
    assert_eq!(
        resolver.resolve("nothing-like-it.rs"),
        Resolved::Missing(None)
    );
}

/// A built workspace: `target/` and `node_modules/` hold more entries
/// than the walk's cap. The walk without ignore rules leaves them out, so
/// a made-up path is still called missing; a walk that reaches its cap
/// says nothing.
#[test]
fn a_build_folder_does_not_stop_a_missing_file_from_being_named() {
    let dir = tempfile::tempdir().expect("temp workspace");
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".gitignore"), "target/\nnode_modules/\n").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    for folder in ["target/debug/deps", "node_modules/left-pad"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        for n in 0..60 {
            std::fs::write(root.join(folder).join(format!("f{n}.rs")), "").unwrap();
        }
    }
    let shown = Shown::default();
    let roots = [root.clone()];
    let mut resolver = Resolver::new(&shown, &roots).with_max_walk(40);
    assert_eq!(resolver.resolve("made_up.rs"), Resolved::Missing(None));
    // A path into a folder the walk leaves out is not called missing.
    assert_eq!(
        resolver.resolve("left-pad/node_modules/gone.js"),
        Resolved::Unknown
    );
    // Files the walk sees past its cap: it did not finish, so no verdict.
    for n in 0..60 {
        std::fs::write(root.join("src").join(format!("m{n}.rs")), "").unwrap();
    }
    let mut resolver = Resolver::new(&shown, &roots).with_max_walk(40);
    assert_eq!(resolver.resolve("made_up.rs"), Resolved::Unknown);
}

/// A Windows drive stays with the path it starts, and no other `x:` does.
#[test]
fn a_drive_is_taken_with_its_path() {
    for (before, path, start) in [
        ("see C:", "/ws/a.rs:3", "see ".len()),
        ("c:", "/ws/a.rs:3", 0),
        ("ab:", "/ws/a.rs:3", "ab:".len()),
        ("see C:", "a.rs:3", "see C:".len()),
        ("see ", "/ws/a.rs:3", "see ".len()),
    ] {
        let text = format!("{before}{path}");
        assert_eq!(with_drive(&text, before.len()), start, "{text}");
    }
}
