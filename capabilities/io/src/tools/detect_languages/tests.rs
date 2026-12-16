//! The `detect_languages` tool: a bounded walk, the manifests' table, and its summary line.

use super::*;

/// A bounded walk reads at most its entries and its depth: the rows of
/// `repo_map` for another folder of a project cost the same however large
/// the tree is.
#[test]
fn a_bounded_walk_scans_no_more_than_its_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("a/b/c/d");
    std::fs::create_dir_all(&deep).unwrap();
    for n in 0..50 {
        std::fs::write(dir.path().join(format!("f{n}.rs")), "fn x() {}\n").unwrap();
        std::fs::write(deep.join(format!("g{n}.py")), "x = 1\n").unwrap();
    }
    let roots = [dir.path().to_path_buf()];
    let whole = run_detect_languages(&roots, None).data.unwrap();
    assert_eq!(whole.files_scanned, 100);
    let bounded = WalkOptions {
        max_depth: Some(2),
        max_entries: Some(20),
        ..WalkOptions::default()
    };
    let part = run_detect_languages_with(&roots, None, &bounded)
        .data
        .unwrap();
    assert!(part.files_scanned <= 20, "{}", part.files_scanned);
    assert!(
        part.languages
            .iter()
            .all(|found| found.language != "Python"),
        "the deep files are not reached: {:?}",
        part.languages
    );
}

#[test]
fn ecosystem_table_maps_manifests() {
    assert_eq!(ecosystem_for_manifest("Cargo.toml"), Some("Rust (Cargo)"));
    assert_eq!(ecosystem_for_manifest("package.json"), Some("Node (npm)"));
    assert_eq!(ecosystem_for_manifest("App.csproj"), Some("C# (.NET)"));
    assert_eq!(ecosystem_for_manifest("main.rs"), None);
}

#[test]
fn summary_line_reports_multiple_languages_and_ecosystems() {
    let data = LanguagesData {
        root: "/repo".into(),
        languages: vec![
            LanguageStat {
                language: "Rust".into(),
                files: 80,
                percent: 80,
            },
            LanguageStat {
                language: "TypeScript".into(),
                files: 20,
                percent: 20,
            },
        ],
        ecosystems: vec![
            EcosystemMarker {
                ecosystem: "Rust (Cargo)".into(),
                location: ".".into(),
                manifests: 23,
            },
            EcosystemMarker {
                ecosystem: "Node (npm)".into(),
                location: "web".into(),
                manifests: 1,
            },
        ],
        files_scanned: 100,
    };
    let summary = data.summary_line();
    assert!(summary.contains("Rust 80%"), "{summary}");
    assert!(summary.contains("TypeScript 20%"), "{summary}");
    assert!(summary.contains("Rust (Cargo)"), "{summary}");
    assert!(summary.contains("Node (npm) @ web"), "{summary}");
}

fn data_with(locations: &[&str]) -> LanguagesData {
    LanguagesData {
        root: "/repo".into(),
        languages: vec![LanguageStat {
            language: "rust".into(),
            files: 10,
            percent: 100,
        }],
        ecosystems: locations
            .iter()
            .enumerate()
            .map(|(at, location)| EcosystemMarker {
                ecosystem: format!("Ecosystem {at}"),
                location: (*location).into(),
                manifests: 1,
            })
            .collect(),
        files_scanned: 10,
    }
}

/// The summary is cut at `MAX_SUMMARY_BYTES` by the envelope, and a location is a
/// path a model may copy: the summary names as many ecosystems as fit,
/// each with its whole location, and counts the rest. `ecosystems` keeps
/// every one.
#[test]
fn a_long_summary_names_whole_locations_and_counts_the_rest() {
    let locations: Vec<String> = (0..6)
        .map(|at| format!("/Users/someone/Development/a-project/with/a/deep/folder-{at}"))
        .collect();
    let refs: Vec<&str> = locations.iter().map(String::as_str).collect();
    let data = data_with(&refs);
    let summary = data.summary_line();
    assert!(summary.len() <= MAX_SUMMARY_BYTES, "{summary}");
    let response = ToolResponse::ok(summary.clone(), data.clone());
    assert_eq!(response.summary, summary, "the envelope cut it");
    assert!(!summary.contains('…'), "{summary}");
    // Every location it names is whole, and the others are counted.
    let named = locations
        .iter()
        .filter(|location| summary.contains(location.as_str()))
        .count();
    assert!(named > 0 && named < locations.len(), "{summary}");
    assert_eq!(
        summary.matches("/Users/").count(),
        named,
        "a cut location: {summary}"
    );
    assert!(
        summary.ends_with(&format!(", and {} more.", locations.len() - named)),
        "{summary}"
    );
    assert_eq!(data.ecosystems.len(), locations.len());
}

/// A summary that fits is unchanged, and one whose first location does not
/// fit says how many there are and where to read them.
#[test]
fn a_summary_that_fits_is_whole_and_one_that_cannot_name_one_counts() {
    let data = data_with(&[".", "web"]);
    assert_eq!(
        data.summary_line(),
        "Languages: rust 100%. Ecosystems: Ecosystem 0, Ecosystem 1 @ web."
    );
    let huge = format!("/{}", "deep/".repeat(60));
    let data = data_with(&[&huge, &huge]);
    assert_eq!(
        data.summary_line(),
        "Languages: rust 100%. Ecosystems: 2 (listed in `data`)."
    );
}

#[test]
fn detects_languages_on_this_workspace() {
    // The lulu repo itself is a Rust/Cargo workspace — sanity-check the live
    // scan reports Rust as a language and a Cargo ecosystem.
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let response = run_detect_languages(&[workspace], None);
    let data = response.data.expect("data present");
    // Canonical lowercase short name (shared with `repo_map`), not Debug.
    assert!(
        data.languages.iter().any(|found| found.language == "rust"),
        "expected rust; got {:?}",
        data.languages
    );
    assert!(
        data.ecosystems
            .iter()
            .any(|found_ecosystem| found_ecosystem.ecosystem == "Rust (Cargo)"),
        "expected a Cargo ecosystem; got {:?}",
        data.ecosystems
    );
}
