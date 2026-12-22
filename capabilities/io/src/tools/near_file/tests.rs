//! The files near a missing one: ranking names, escaping, the Lulu folder, fitting the list.

use super::*;
use capabilities_core::workspace_fs::slash_spelled;

#[test]
fn edit_distance_counts_single_character_changes() {
    assert_eq!(edit_distance("", ""), 0);
    assert_eq!(edit_distance("abc", "abc"), 0);
    assert_eq!(edit_distance("abc", ""), 3);
    assert_eq!(edit_distance("kitten", "sitting"), 3);
    assert_eq!(edit_distance("turn.rs", "turns.rs"), 1);
    assert_eq!(edit_distance("flaw", "lawn"), 2);
}

#[test]
fn a_name_ranks_by_case_then_extension_then_edits() {
    assert_eq!(rank("readme.md", "readme.md"), Some((0, 0)));
    assert_eq!(rank("runtime.rs", "runtime.md"), Some((1, 0)));
    assert_eq!(rank("runtime.rs", "runtime"), Some((1, 0)));
    assert_eq!(rank("turn_loop.rs", "turn_loops.rs"), Some((2, 1)));
    // A quarter of 14 characters is 3 edits; a fourth is too many.
    assert_eq!(rank("tool_result.rs", "tool_resolve.rs"), Some((2, 3)));
    assert_eq!(rank("tool_result.rs", "tool_rexxxx.rs"), None);
}

#[test]
fn a_short_name_is_compared_by_stem_and_never_by_edits() {
    // Four characters: one edit would turn a name into another word.
    assert_eq!(rank("a.rs", "b.rs"), None);
    assert_eq!(rank("main", "mail"), None);
    assert_eq!(rank("mod.rs", "mod.md"), Some((1, 0)));
    // Five characters allow one edit.
    assert_eq!(rank("lib.rs", "libs.rs"), Some((2, 1)));
    assert_eq!(rank("lib.rs", "lab.rs"), Some((2, 1)));
    assert_eq!(rank("lib.rs", "xyz.rs"), None);
}

#[test]
fn a_module_has_its_other_spelling() {
    assert_eq!(
        module_twin(Path::new("/w/src/runtime/mod.rs")),
        Some(PathBuf::from("/w/src/runtime.rs"))
    );
    assert_eq!(
        module_twin(Path::new("/w/src/runtime.rs")),
        Some(PathBuf::from("/w/src/runtime/mod.rs"))
    );
    assert_eq!(module_twin(Path::new("/w/src/runtime.py")), None);
    assert_eq!(module_twin(Path::new("/w/.rs")), None);
}

#[test]
fn a_name_with_a_quote_is_escaped_and_an_ordinary_one_is_not() {
    let say = |names: &str| format!("Similar: {names}.");
    let names = vec![
        "src/plain_name.rs".to_string(),
        "src/a\"b\\c.rs".to_string(),
    ];
    assert_eq!(
        fit(&names, say),
        Some("Similar: \"src/plain_name.rs\", \"src/a\\\"b\\\\c.rs\".".to_string())
    );
}

#[test]
fn candidates_of_one_name_in_two_cases_have_a_stable_order() {
    let mut ranked = vec![
        ((1, 0), "foo.rs".to_string(), "foo.rs".to_string(), 'b'),
        ((2, 1), "aoo.rs".to_string(), "aoo.rs".to_string(), 'z'),
        ((1, 0), "foo.rs".to_string(), "Foo.rs".to_string(), 'a'),
    ];
    order(&mut ranked);
    assert_eq!(ranked.iter().map(|row| row.3).collect::<String>(), "abz");
    ranked.reverse();
    order(&mut ranked);
    assert_eq!(ranked.iter().map(|row| row.3).collect::<String>(), "abz");
}

#[test]
fn the_lulu_folder_counts_below_a_root_and_not_above_it() {
    let root = PathBuf::from("/repo/.lulu/worktrees/x");
    let roots = [root];
    // The workspace sits under `.lulu`: its own files are helped.
    assert!(!in_lulu(
        &roots,
        Path::new("/repo/.lulu/worktrees/x/src/a.rs")
    ));
    // A `.lulu` folder of the workspace is not.
    assert!(in_lulu(
        &roots,
        Path::new("/repo/.lulu/worktrees/x/.lulu/sessions/s1/a.txt")
    ));
    // Outside every root is no `.lulu` of the workspace's (the look fails later).
    assert!(!in_lulu(&roots, Path::new("/elsewhere/.lulu/a.txt")));
}

#[test]
fn names_are_dropped_from_the_end_until_the_error_fits() {
    let say = |names: &str| format!("Similar: {names}.");
    let long = "x".repeat(300);
    let names = vec!["a.rs".to_string(), long.clone()];
    assert_eq!(
        fit(&names, say),
        Some(format!("Similar: \"a.rs\", \"{long}\"."))
    );
    let names = vec!["a.rs".to_string(), "x".repeat(450)];
    assert_eq!(fit(&names, say), Some("Similar: \"a.rs\".".to_string()));
    let names = vec!["x".repeat(450)];
    assert_eq!(fit(&names, say), None);
}

/// The slow way, which the forward pass must agree with: the most names
/// whose whole text fits.
fn fit_list_by_trying_each_count(lead: &str, names: &[String]) -> Option<String> {
    (1..=names.len()).rev().find_map(|count| {
        let quoted = names[..count]
            .iter()
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let more = names.len() - count;
        let text = if more == 0 {
            format!("{lead} {quoted}.")
        } else {
            format!("{lead} {quoted} and {more} more.")
        };
        (text.len() <= capabilities_core::MAX_ERROR_BYTES).then_some(text)
    })
}

#[test]
fn a_list_is_cut_where_the_error_ends_and_counts_the_rest() {
    let lead = "\"src\" holds:";
    let few = vec!["a.rs".to_string(), "b/".to_string()];
    assert_eq!(
        fit_list(lead, &few),
        Some("\"src\" holds: \"a.rs\", \"b/\".".to_string())
    );
    let many: Vec<String> = (0..120).map(|n| format!("file_{n:03}.txt")).collect();
    let said = fit_list(lead, &many).expect("the first names fit");
    assert!(said.len() <= capabilities_core::MAX_ERROR_BYTES, "{said}");
    let shown = said.matches("file_").count();
    assert!(
        said.ends_with(&format!(" and {} more.", 120 - shown)),
        "{said}"
    );
    // Not even one name fits.
    assert_eq!(fit_list(lead, &["x".repeat(450)]), None);
    assert_eq!(fit_list(lead, &[]), None);
}

#[test]
fn the_forward_pass_agrees_with_trying_every_count() {
    // Every length of lead and of name around the error size, and totals
    // that change the digits of the count left out, including the case
    // where all of the names fit but one fewer would not.
    for total in [1, 2, 3, 9, 10, 11, 99, 100, 101, 400] {
        for name_len in [1, 3, 7, 20, 60, 395, 450] {
            for lead_len in [0, 12, 70, 300, 390] {
                let lead = "l".repeat(lead_len);
                let names: Vec<String> = (0..total).map(|n| format!("{n:0>name_len$}")).collect();
                assert_eq!(
                    fit_list(&lead, &names),
                    fit_list_by_trying_each_count(&lead, &names),
                    "{total} names of {name_len}, a lead of {lead_len}"
                );
            }
        }
    }
    // Names of every size from one near the whole error down.
    let lead = "No file at that path, and no close name. \"src\" holds:";
    for edge in 330..=360 {
        let names = vec!["a".repeat(edge), "b".to_string(), "c".to_string()];
        assert_eq!(
            fit_list(lead, &names),
            fit_list_by_trying_each_count(lead, &names),
            "{edge}"
        );
    }
}

#[test]
fn a_hidden_part_below_the_root_is_hidden_and_one_of_the_root_is_not() {
    let roots = [PathBuf::from("/home/me/.cache/work")];
    let hidden = |place: &str| hidden_below_root(&roots, Path::new(place));
    assert!(!hidden("/home/me/.cache/work/src/runtime.rs"));
    assert!(hidden("/home/me/.cache/work/.config/runtime.rs"));
    assert!(hidden("/home/me/.cache/work/src/.hidden/mod.rs"));
    assert!(hidden("/home/me/.cache/work/src/.runtime.rs"));
    // Under no root, it is not one to read unasked.
    assert!(hidden("/elsewhere/src/runtime.rs"));
}

/// A read of a path that is only in another folder of the project names
/// that file by its absolute path; close names are looked for in the other
/// folders too; a project of one folder says what it did.
#[test]
fn the_hints_cover_every_folder_of_the_project() {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (root, file) in [
        (&primary, "src/main.rs"),
        (&source, "src/parser.rs"),
        (&source, "docs/overview_guide.md"),
    ] {
        let path = root.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }
    let project = vec![primary.path().to_path_buf(), source.path().to_path_buf()];

    // The same relative path, a file only in the source.
    let asked = primary.path().join("src/parser.rs");
    let Some(Near::Said(said)) = near(&project, &asked) else {
        panic!("a hint");
    };
    let there = source.path().join("src/parser.rs");
    assert!(
        said.contains(&format!("{:?}", slash_spelled(&there))),
        "{said}"
    );
    assert!(said.contains("another folder of this project"), "{said}");

    // A near miss of a name that is in the source's folder.
    let asked = primary.path().join("docs/overview_guides.md");
    let Some(Near::Said(said)) = near(&project, &asked) else {
        panic!("a hint");
    };
    let near_name = source.path().join("docs/overview_guide.md");
    assert!(said.contains(&slash_spelled(&near_name)), "{said}");
    // It says which folder the name is in, not "that folder".
    assert!(!said.contains("in that folder"), "{said}");
    assert!(
        said.contains(&slash_spelled(&source.path().join("docs"))),
        "{said}"
    );

    // A project of one folder is as it was: the folder's own listing.
    let alone = vec![primary.path().to_path_buf()];
    let asked = primary.path().join("src/parser.rs");
    let Some(Near::Said(said)) = near(&alone, &asked) else {
        panic!("a hint");
    };
    assert!(!said.contains("another folder"), "{said}");
    assert!(said.contains("main.rs"), "{said}");

    // A near miss in the asked path's own folder keeps its words.
    let asked = primary.path().join("src/mainn.rs");
    let Some(Near::Said(said)) = near(&project, &asked) else {
        panic!("a hint");
    };
    assert!(said.contains("Similar names in that folder"), "{said}");
}
