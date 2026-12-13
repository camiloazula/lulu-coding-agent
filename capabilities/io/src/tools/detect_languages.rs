//! The `detect_languages` tool implementation: a cheap, gitignore-aware scan
//! that reports which programming languages a repository actually contains and
//! which build/package ecosystems it uses — so the agent grounds the project's
//! IDENTITY in its code, not in incidental tooling config. The walker's standard
//! filters skip hidden dirs (`.claude`, `.idea`, …) and `.gitignore`d paths
//! (`target/`, `node_modules/`), so dev-environment tooling is never mistaken
//! for the project's purpose.
//!
//! Monorepo-aware: it lists every language found (ranked) and one entry per
//! distinct build ecosystem with where its shallowest manifest lives — so a
//! Rust-backend + TS-frontend + Python-scripts repo reports all three.
//!
//! The schema and tool wiring live with the `#[tool] detect_languages` method in
//! `capability-code`; the search module lives here with the other code-intel impls.

use std::collections::BTreeMap;

use capabilities_core::workspace_fs::{walk_nofollow, WalkEntryKind, WalkOptions};
use capabilities_core::MAX_SUMMARY_BYTES;
use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

use crate::response::ToolResponse;
use crate::search::{detect_from_path, short_name};
use crate::tools::result_paths::ResultPaths;

/// One language's share of the recognized code files.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "One language's share of the recognized code files.")]
pub struct LanguageStat {
    #[field(description = "The language's name.")]
    pub language: String,
    #[field(description = "Number of recognized code files in this language.")]
    pub files: usize,
    #[field(description = "Percent of recognized code files (0-100, rounded).")]
    pub percent: u8,
}

/// A build/package ecosystem detected from its manifest(s). In a monorepo there
/// is one entry per distinct ecosystem, pointing at its shallowest manifest.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "A build/package ecosystem detected from its manifest(s). In a monorepo there\n\
                   is one entry per distinct ecosystem, pointing at its shallowest manifest."
)]
pub struct EcosystemMarker {
    #[field(description = "e.g. \"Rust (Cargo)\", \"Node (npm)\", \"Python\".")]
    pub ecosystem: String,
    #[field(
        description = "Directory of the shallowest manifest, written as the path the file tools \
                       take: relative to the primary workspace root when it is under it (\".\" \
                       is the root itself), absolute otherwise."
    )]
    pub location: String,
    #[field(
        description = "How many manifests of this ecosystem were found (a workspace has many)."
    )]
    pub manifests: usize,
}

/// Typed payload for `detect_languages`: the repo's languages + ecosystems.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for `detect_languages`: the repo's languages + ecosystems."
)]
pub struct LanguagesData {
    #[field(description = "The directory scanned, after path resolution.")]
    pub root: String,
    #[field(
        description = "Recognized code languages, most files first. Several = polyglot/monorepo."
    )]
    pub languages: Vec<LanguageStat>,
    #[field(
        description = "Distinct build/package ecosystems (monorepo subprojects), each located."
    )]
    pub ecosystems: Vec<EcosystemMarker>,
    #[field(description = "Number of files scanned.")]
    pub files_scanned: usize,
}

impl LanguagesData {
    /// A one-line summary of the repo's languages + ecosystems: the `summary`
    /// of the tool's result.
    ///
    /// It fits `MAX_SUMMARY_BYTES` with whole locations: as many ecosystems as
    /// fit, then `and N more` for the rest (or, when not even one fits, how
    /// many there are). `ecosystems` keeps every one.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn summary_line(&self) -> String {
        let langs = self
            .languages
            .iter()
            .take(6)
            .map(|l| format!("{} {}%", l.language, l.percent))
            .collect::<Vec<_>>()
            .join(", ");
        let named: Vec<String> = self
            .ecosystems
            .iter()
            .map(|e| {
                if e.location == "." {
                    e.ecosystem.clone()
                } else {
                    format!("{} @ {}", e.ecosystem, e.location)
                }
            })
            .collect();
        let line = |ecos: &str| match (langs.is_empty(), ecos.is_empty()) {
            (false, false) => format!("Languages: {langs}. Ecosystems: {ecos}."),
            (false, true) => format!("Languages: {langs}."),
            (true, false) => format!("Ecosystems: {ecos}."),
            (true, true) => "No recognized source languages found.".to_string(),
        };
        let whole = line(&named.join(", "));
        if whole.len() <= MAX_SUMMARY_BYTES || named.is_empty() {
            return whole;
        }
        // Too long: name as many as fit whole, most first, and count the rest.
        let counted = |shown: usize| {
            let rest = named.len() - shown;
            if shown == 0 {
                format!("{rest} (listed in `data`)")
            } else {
                format!("{}, and {rest} more", named[..shown].join(", "))
            }
        };
        (0..named.len())
            .rev()
            .map(|shown| line(&counted(shown)))
            .find(|fitted| fitted.len() <= MAX_SUMMARY_BYTES)
            .unwrap_or_else(|| line(&counted(0)))
    }
}

/// Map a manifest filename to its ecosystem label, or `None` if not a manifest.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn ecosystem_for_manifest(filename: &str) -> Option<&'static str> {
    let eco = match filename {
        "Cargo.toml" => "Rust (Cargo)",
        "package.json" => "Node (npm)",
        "deno.json" | "deno.jsonc" => "Deno",
        "go.mod" => "Go (modules)",
        "pyproject.toml" | "setup.py" | "requirements.txt" | "Pipfile" => "Python",
        "pom.xml" => "Java (Maven)",
        "build.gradle" | "build.gradle.kts" => "JVM (Gradle)",
        "Gemfile" => "Ruby (Bundler)",
        "composer.json" => "PHP (Composer)",
        "CMakeLists.txt" => "C/C++ (CMake)",
        "pubspec.yaml" => "Dart (pub)",
        "mix.exs" => "Elixir (Mix)",
        _ => {
            let ext = std::path::Path::new(filename)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            if ext.eq_ignore_ascii_case("csproj") || ext.eq_ignore_ascii_case("sln") {
                "C# (.NET)"
            } else {
                return None;
            }
        }
    };
    Some(eco)
}

/// Depth of a dir relative to the scanned root ("." = 0, "a" = 1, "a/b" = 2).
fn dir_depth(rel: &str) -> usize {
    if rel == "." {
        0
    } else {
        rel.matches('/').count() + 1
    }
}

/// Run the `detect_languages` scan over `path_arg` (default: workspace root).
#[must_use]
pub fn run_detect_languages(
    workspace: &[std::path::PathBuf],
    path_arg: Option<&str>,
) -> ToolResponse<LanguagesData> {
    run_detect_languages_with(workspace, path_arg, &WalkOptions::default())
}

/// [`run_detect_languages`] over a walk of `options`: a bounded one (depth and
/// entries) gives a rough picture cheaply, as `repo_map`'s rows for a
/// project's other folders want.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn run_detect_languages_with(
    workspace: &[std::path::PathBuf],
    path_arg: Option<&str>,
    options: &WalkOptions,
) -> ToolResponse<LanguagesData> {
    let root = match crate::tools::resolve_path_in(workspace, path_arg) {
        Ok(r) => r,
        Err(e) => return ToolResponse::error("detect_languages path error", e),
    };

    let mut lang_counts: BTreeMap<String, usize> = BTreeMap::new();
    // ecosystem -> (manifest count, shallowest location, its depth)
    let mut ecos: BTreeMap<&'static str, (usize, String, usize)> = BTreeMap::new();
    let mut files_scanned = 0usize;

    let Ok(entries) = walk_nofollow(&root, options) else {
        return ToolResponse::error(
            "detect_languages path error",
            format!("could not walk `{}`", root.display()),
        );
    };
    for entry in entries.flatten() {
        if entry.kind != WalkEntryKind::File {
            continue;
        }
        let path = &entry.path;
        files_scanned += 1;

        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if let Some(eco) = ecosystem_for_manifest(name) {
                let rel_dir = path
                    .parent()
                    .and_then(|d| d.strip_prefix(&root).ok())
                    .map_or_else(
                        || ".".to_string(),
                        |d| {
                            let s = d.to_string_lossy();
                            if s.is_empty() {
                                ".".to_string()
                            } else {
                                s.into_owned()
                            }
                        },
                    );
                let depth = dir_depth(&rel_dir);
                let slot = ecos.entry(eco).or_insert((0, rel_dir.clone(), depth));
                slot.0 += 1;
                if depth < slot.2 {
                    slot.1 = rel_dir;
                    slot.2 = depth;
                }
            }
        }

        if let Some(lang) = detect_from_path(path) {
            // Use the SHARED canonical lowercase short name (`rust`, `cpp`, …),
            // not `Debug` ("Rust"/"Cpp"). This is the same fn `repo_map` uses,
            // so the two tools can no longer label the same enum value
            // differently in their JSON.
            *lang_counts.entry(short_name(lang).to_string()).or_default() += 1;
        }
    }

    let total: usize = lang_counts.values().sum();
    let mut languages: Vec<LanguageStat> = lang_counts
        .into_iter()
        .map(|(language, files)| {
            let pct = (files * 100 + total / 2).checked_div(total).unwrap_or(0);
            LanguageStat {
                language,
                files,
                percent: u8::try_from(pct).unwrap_or(100),
            }
        })
        .collect();
    languages.sort_by(|a, b| b.files.cmp(&a.files).then(a.language.cmp(&b.language)));

    // The shallowest manifest was found by its place under the scanned root;
    // the result names it as the file tools take it.
    let paths = ResultPaths::new(workspace, &root);
    let mut ecosystems: Vec<EcosystemMarker> = ecos
        .into_iter()
        .map(
            |(ecosystem, (manifests, location, _depth))| EcosystemMarker {
                ecosystem: ecosystem.to_string(),
                location: paths.name(&location),
                manifests,
            },
        )
        .collect();
    ecosystems.sort_by(|a, b| {
        b.manifests
            .cmp(&a.manifests)
            .then(a.ecosystem.cmp(&b.ecosystem))
    });

    let data = LanguagesData {
        root: root.display().to_string(),
        languages,
        ecosystems,
        files_scanned,
    };
    let summary = data.summary_line();
    ToolResponse::ok(summary, data)
}

/// The `summary` of a `detect_languages` result for the workspace root: one
/// line of languages and ecosystems, within the summary limit. `None` if
/// detection errored. Cheap (a gitignore-aware extension scan). Nothing in the
/// workspace calls it.
#[must_use]
pub fn project_language_summary(workspace_dirs: &[std::path::PathBuf]) -> Option<String> {
    run_detect_languages(workspace_dirs, None)
        .data
        .map(|data| data.summary_line())
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            part.languages.iter().all(|l| l.language != "Python"),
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
        let s = data.summary_line();
        assert!(s.contains("Rust 80%"), "{s}");
        assert!(s.contains("TypeScript 20%"), "{s}");
        assert!(s.contains("Rust (Cargo)"), "{s}");
        assert!(s.contains("Node (npm) @ web"), "{s}");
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
        let resp = run_detect_languages(&[workspace], None);
        let data = resp.data.expect("data present");
        // Canonical lowercase short name (shared with `repo_map`), not Debug.
        assert!(
            data.languages.iter().any(|l| l.language == "rust"),
            "expected rust; got {:?}",
            data.languages
        );
        assert!(
            data.ecosystems
                .iter()
                .any(|e| e.ecosystem == "Rust (Cargo)"),
            "expected a Cargo ecosystem; got {:?}",
            data.ecosystems
        );
    }
}
