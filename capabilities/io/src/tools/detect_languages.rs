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
                       take: relative to the workspace root (\".\" is the workspace root \
                       itself), or absolute for a directory outside it."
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
    /// A one-line, context-injectable summary of the repo's languages +
    /// ecosystems. Used as the tool's `summary` AND as the per-request
    /// project-identity line `workspace-context` injects.
    #[must_use]
    pub fn summary_line(&self) -> String {
        let langs = self
            .languages
            .iter()
            .take(6)
            .map(|l| format!("{} {}%", l.language, l.percent))
            .collect::<Vec<_>>()
            .join(", ");
        let ecos = self
            .ecosystems
            .iter()
            .map(|e| {
                if e.location == "." {
                    e.ecosystem.clone()
                } else {
                    format!("{} @ {}", e.ecosystem, e.location)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        match (langs.is_empty(), ecos.is_empty()) {
            (false, false) => format!("Languages: {langs}. Ecosystems: {ecos}."),
            (false, true) => format!("Languages: {langs}."),
            (true, false) => format!("Ecosystems: {ecos}."),
            (true, true) => "No recognized source languages found.".to_string(),
        }
    }
}

/// Map a manifest filename to its ecosystem label, or `None` if not a manifest.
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
    let root = match crate::tools::resolve_path_in(workspace, path_arg) {
        Ok(r) => r,
        Err(e) => return ToolResponse::error("detect_languages path error", e),
    };

    let mut lang_counts: BTreeMap<String, usize> = BTreeMap::new();
    // ecosystem -> (manifest count, shallowest location, its depth)
    let mut ecos: BTreeMap<&'static str, (usize, String, usize)> = BTreeMap::new();
    let mut files_scanned = 0usize;

    let Ok(entries) = walk_nofollow(&root, &WalkOptions::default()) else {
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

#[cfg(test)]
mod tests {
    use super::*;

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
