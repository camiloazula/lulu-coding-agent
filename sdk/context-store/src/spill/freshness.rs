//! Provenance capture and on-demand freshness checks for spilled content.
//!
//! Spill files are immutable historical records. Freshness describes whether
//! the workspace inputs that produced a record still match; it never deletes
//! or rewrites the record. Content hashes separately detect a damaged or
//! externally edited spill file.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::workspace_fs::{self, WalkEntryKind, WalkOptions};
use crate::{SessionLayout, ToolIdentity};

use super::SpillEntry;

/// A bounded snapshot must never turn prompt assembly into an unbounded scan
/// of a generated/vendor tree. Exceeding either ceiling yields `Unknown`
/// rather than a false claim of freshness.
const SNAPSHOT_MAX_FILES: usize = 20_000;
const SNAPSHOT_MAX_ENTRIES: usize = 40_000;
const SNAPSHOT_MAX_BYTES: u64 = 256 * 1024 * 1024;
const SPILL_INTEGRITY_MAX_BYTES: u64 = 32 * 1024 * 1024;

struct SnapshotBudget {
    files: usize,
    entries: usize,
    bytes: u64,
}

impl Default for SnapshotBudget {
    fn default() -> Self {
        Self {
            files: SNAPSHOT_MAX_FILES,
            entries: SNAPSHOT_MAX_ENTRIES,
            bytes: SNAPSHOT_MAX_BYTES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    File,
    Tree,
    Missing,
}

/// Content identity of one workspace input at generation time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencySnapshot {
    /// Index in the bundle's immutable workspace-root list.
    pub root_index: usize,
    /// Normalized path relative to that root (`.` means the root itself).
    pub path: String,
    pub kind: DependencyKind,
    /// SHA-256 over file bytes, or a deterministic tree of names/types/bytes.
    pub sha256: String,
    pub files: usize,
    pub bytes: u64,
    /// Whether ignored/hidden files participated in a tree snapshot.
    pub include_ignored: bool,
}

/// How a spill's authority should be evaluated later.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FreshnessBasis {
    Dependencies {
        snapshots: Vec<DependencySnapshot>,
        /// `false` means the snapshots are useful stale detectors but do not
        /// cover every possible input, so unchanged inputs evaluate `Unknown`
        /// rather than producing a false `Fresh` certification.
        #[serde(default = "complete_by_default")]
        complete: bool,
    },
    /// A write receipt, test log, or answer retained as a record of the past.
    Historical,
    /// A network observation whose local-workspace freshness is inapplicable.
    External,
    /// Inputs could not be identified or captured within the safety bounds.
    #[default]
    Unknown,
}

/// Versioned provenance stored alongside the manifest's existing index data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpillProvenance {
    pub captured_at_ms: u128,
    pub content_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_sha256: Option<String>,
    pub basis: FreshnessBasis,
    /// History observation identities this content was conservatively derived
    /// from. Empty for direct tool results and legacy manifests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreshnessStatus {
    Fresh,
    Stale { changed_paths: Vec<String> },
    Unknown,
    Historical,
    External,
    Corrupt,
}

/// Capture before a tool executes. Comparing this with the post-execution
/// capture prevents a result generated across a concurrent workspace mutation
/// from being certified fresh.
#[must_use]
pub fn capture_tool_basis(workspace_dirs: &[PathBuf], tool: &str, args: &Value) -> FreshnessBasis {
    match ToolIdentity::parse(tool) {
        // `read` itself is never spilled, but its observation provenance can
        // feed a later assistant artifact's conservative evidence lineage.
        Some(ToolIdentity::Read) => dependency_basis(workspace_dirs, args, false),
        Some(
            ToolIdentity::TextSearch
            | ToolIdentity::RepoMap
            | ToolIdentity::AstSearch
            | ToolIdentity::DetectLanguages,
        ) => dependency_basis(workspace_dirs, args, false),
        Some(ToolIdentity::WebSearch | ToolIdentity::WebFetch) => FreshnessBasis::External,
        Some(ToolIdentity::Write | ToolIdentity::Edit) => FreshnessBasis::Historical,
        Some(
            ToolIdentity::Bash | ToolIdentity::UseSkill | ToolIdentity::Wait | ToolIdentity::Stop,
        )
        | None => FreshnessBasis::Unknown,
    }
}

/// Assistant answers remain valid records of what was delivered, but Lulu does
/// not yet retain an exact evidence graph for every claim in an answer. Mark
/// them historical instead of performing an expensive whole-workspace scan or
/// falsely certifying them fresh from an incomplete dependency set.
#[must_use]
pub const fn capture_deliverable_basis(_workspace_dirs: &[PathBuf]) -> FreshnessBasis {
    FreshnessBasis::Historical
}

/// Finish provenance after generation. Dependency-backed output is considered
/// trackable only when the before/after snapshots agree.
#[must_use]
pub fn finish_provenance(
    before: FreshnessBasis,
    after: FreshnessBasis,
    input: Option<&Value>,
    content: &str,
) -> SpillProvenance {
    finish_provenance_with_lineage(before, after, input, content, Vec::new())
}

/// Finish provenance while retaining the observation identities used to
/// synthesize a derived assistant deliverable.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn finish_provenance_with_lineage(
    before: FreshnessBasis,
    after: FreshnessBasis,
    input: Option<&Value>,
    content: &str,
    derived_from: Vec<String>,
) -> SpillProvenance {
    let basis = match (&before, &after) {
        (
            FreshnessBasis::Dependencies {
                snapshots: left, ..
            },
            FreshnessBasis::Dependencies {
                snapshots: right, ..
            },
        ) if left == right => before,
        (FreshnessBasis::Historical, FreshnessBasis::Historical) => FreshnessBasis::Historical,
        (FreshnessBasis::External, FreshnessBasis::External) => FreshnessBasis::External,
        _ => FreshnessBasis::Unknown,
    };
    SpillProvenance {
        captured_at_ms: now_ms(),
        content_sha256: sha256(content.as_bytes()),
        input_sha256: input.and_then(|value| serde_json::to_vec(value).ok().map(|v| sha256(&v))),
        basis,
        derived_from,
    }
}

/// Per-request evaluator for one session's spills. It caches current
/// dependency snapshots so ten recent spills over the same repository cause one
/// tree scan, not ten.
pub struct FreshnessEvaluator<'a> {
    workspace_dirs: &'a [PathBuf],
    layout: &'a SessionLayout,
    current: HashMap<(usize, String, bool), Option<DependencySnapshot>>,
    budget: SnapshotBudget,
}

impl<'a> FreshnessEvaluator<'a> {
    #[must_use]
    pub fn new(workspace_dirs: &'a [PathBuf], layout: &'a SessionLayout) -> Self {
        Self {
            workspace_dirs,
            layout,
            current: HashMap::new(),
            budget: SnapshotBudget::default(),
        }
    }

    #[must_use]
    pub fn evaluate(&mut self, entry: &SpillEntry) -> FreshnessStatus {
        let Some(primary_workspace) = self.workspace_dirs.first() else {
            return FreshnessStatus::Unknown;
        };
        let Some(provenance) = &entry.provenance else {
            return FreshnessStatus::Unknown;
        };
        let Ok(content_len) =
            super::spill_file_len_nofollow(primary_workspace, self.layout, &entry.path)
        else {
            return FreshnessStatus::Corrupt;
        };
        if content_len > SPILL_INTEGRITY_MAX_BYTES {
            return FreshnessStatus::Unknown;
        }
        let Ok(content_sha256) = spill_sha256(primary_workspace, self.layout, &entry.path) else {
            return FreshnessStatus::Corrupt;
        };
        if content_sha256 != provenance.content_sha256 {
            return FreshnessStatus::Corrupt;
        }
        match &provenance.basis {
            FreshnessBasis::Historical => FreshnessStatus::Historical,
            FreshnessBasis::External => FreshnessStatus::External,
            FreshnessBasis::Unknown => FreshnessStatus::Unknown,
            FreshnessBasis::Dependencies {
                snapshots,
                complete,
            } => {
                let mut changed_paths = Vec::new();
                for expected in snapshots {
                    let key = (
                        expected.root_index,
                        expected.path.clone(),
                        expected.include_ignored,
                    );
                    if !self.current.contains_key(&key) {
                        let captured = snapshot_at_with_budget(
                            self.workspace_dirs,
                            expected.root_index,
                            Path::new(&expected.path),
                            expected.include_ignored,
                            &mut self.budget,
                        )
                        .ok();
                        self.current.insert(key.clone(), captured);
                    }
                    let current = self.current.get(&key).and_then(Option::as_ref);
                    let Some(current) = current else {
                        return FreshnessStatus::Unknown;
                    };
                    if current != expected {
                        changed_paths.push(expected.path.clone());
                    }
                }
                if !changed_paths.is_empty() {
                    FreshnessStatus::Stale { changed_paths }
                } else if *complete {
                    FreshnessStatus::Fresh
                } else {
                    FreshnessStatus::Unknown
                }
            }
        }
    }
}

fn dependency_basis(
    workspace_dirs: &[PathBuf],
    args: &Value,
    include_ignored: bool,
) -> FreshnessBasis {
    let requested = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let requested = Path::new(requested);
    let Ok(resolved) = workspace_fs::resolve_workspace_candidate(workspace_dirs, requested) else {
        return FreshnessBasis::Unknown;
    };
    let Some(root_index) = workspace_dirs
        .iter()
        .position(|root| normalize(root) == normalize(&resolved.root))
    else {
        return FreshnessBasis::Unknown;
    };
    let relative = resolved
        .path
        .strip_prefix(&resolved.root)
        .unwrap_or_else(|_| Path::new("."));
    match snapshot_at(workspace_dirs, root_index, relative, include_ignored) {
        Ok(snapshot) => FreshnessBasis::Dependencies {
            snapshots: vec![snapshot],
            complete: true,
        },
        Err(_) => FreshnessBasis::Unknown,
    }
}

fn snapshot_at(
    workspace_dirs: &[PathBuf],
    root_index: usize,
    relative: &Path,
    include_ignored: bool,
) -> std::io::Result<DependencySnapshot> {
    snapshot_at_with_budget(
        workspace_dirs,
        root_index,
        relative,
        include_ignored,
        &mut SnapshotBudget::default(),
    )
}

fn snapshot_at_with_budget(
    workspace_dirs: &[PathBuf],
    root_index: usize,
    relative: &Path,
    include_ignored: bool,
    budget: &mut SnapshotBudget,
) -> std::io::Result<DependencySnapshot> {
    let root = workspace_dirs.get(root_index).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "workspace root is unavailable",
        )
    })?;
    let relative = if relative.as_os_str().is_empty() {
        Path::new(".")
    } else {
        relative
    };
    let candidate =
        workspace_fs::resolve_workspace_candidate(workspace_dirs, &root.join(relative))?;
    if normalize(&candidate.root) != normalize(root) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "dependency resolves through another workspace root",
        ));
    }
    let display = safe_relative(relative)?;
    let metadata = match std::fs::symlink_metadata(&candidate.path) {
        Ok(metadata) if !metadata.file_type().is_symlink() => metadata,
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "dependency is a symlink",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DependencySnapshot {
                root_index,
                path: display,
                kind: DependencyKind::Missing,
                sha256: sha256(b"missing"),
                files: 0,
                bytes: 0,
                include_ignored,
            });
        }
        Err(error) => return Err(error),
    };
    if metadata.is_file() {
        consume(&mut budget.files, 1, "file")?;
        let (digest, bytes) = hash_file(&candidate.path, budget.bytes)?;
        budget.bytes = budget.bytes.saturating_sub(bytes);
        return Ok(DependencySnapshot {
            root_index,
            path: display,
            kind: DependencyKind::File,
            sha256: digest,
            files: 1,
            bytes,
            include_ignored,
        });
    }
    if !metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "dependency is not a file or directory",
        ));
    }
    let (digest, files, bytes) = hash_tree(&candidate.path, include_ignored, budget)?;
    Ok(DependencySnapshot {
        root_index,
        path: display,
        kind: DependencyKind::Tree,
        sha256: digest,
        files,
        bytes,
        include_ignored,
    })
}

fn hash_tree(
    root: &Path,
    include_ignored: bool,
    budget: &mut SnapshotBudget,
) -> std::io::Result<(String, usize, u64)> {
    let options = WalkOptions {
        standard_filters: !include_ignored,
        include_hidden: include_ignored,
        skip_names: vec![".git".to_string(), ".lulu".to_string()],
        ..WalkOptions::default()
    };
    let mut entries = Vec::new();
    for entry in workspace_fs::walk_nofollow(root, &options)? {
        consume(&mut budget.entries, 1, "entry")?;
        entries.push(entry?);
    }
    entries.sort_by(|left, right| left.relative.cmp(&right.relative));
    let mut hasher = Sha256::new();
    let mut files = 0usize;
    let mut bytes = 0u64;
    for entry in entries {
        if entry.relative.as_os_str().is_empty() {
            continue;
        }
        hash_field(&mut hasher, entry.relative.to_string_lossy().as_bytes());
        match entry.kind {
            WalkEntryKind::Directory => hash_field(&mut hasher, b"directory"),
            WalkEntryKind::File => {
                consume(&mut budget.files, 1, "file")?;
                files += 1;
                if entry.len > budget.bytes {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "workspace dependency snapshot exceeds byte safety limit",
                    ));
                }
                let (digest, read_bytes) = hash_file(&entry.path, budget.bytes)?;
                budget.bytes = budget.bytes.saturating_sub(read_bytes);
                bytes = bytes.saturating_add(read_bytes);
                hash_field(&mut hasher, b"file");
                hash_field(&mut hasher, digest.as_bytes());
            }
        }
    }
    Ok((hex(&hasher.finalize()), files, bytes))
}

fn hash_file(path: &Path, max_bytes: u64) -> std::io::Result<(String, u64)> {
    let mut file = workspace_fs::open_nofollow(path, true, false, false, false)?;
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = vec![0u8; 64 * 1024].into_boxed_slice();
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes = bytes.saturating_add(read as u64);
        if bytes > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "dependency file exceeds snapshot safety limit",
            ));
        }
        hasher.update(&buffer[..read]);
    }
    Ok((hex(&hasher.finalize()), bytes))
}

fn consume(remaining: &mut usize, amount: usize, unit: &str) -> std::io::Result<()> {
    if *remaining < amount {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("workspace dependency snapshot exceeds {unit} safety limit"),
        ));
    }
    *remaining -= amount;
    Ok(())
}

fn hash_field(hasher: &mut Sha256, field: &[u8]) {
    hasher.update((field.len() as u64).to_le_bytes());
    hasher.update(field);
}

/// Lowercase hex of a digest; `digest` 0.11 output has no `LowerHex`.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Stable content identity shared by provenance and content-addressed
/// deliverable filenames.
#[must_use]
pub fn content_sha256(content: &str) -> String {
    sha256(content.as_bytes())
}

fn spill_sha256(
    workspace: &Path,
    layout: &SessionLayout,
    relative: &str,
) -> std::io::Result<String> {
    if !layout.is_spill_path(relative) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid spill path",
        ));
    }
    let mut file =
        workspace_fs::open_file_nofollow(workspace, Path::new(relative), "spill-integrity")?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024].into_boxed_slice();
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn safe_relative(path: &Path) -> std::io::Result<String> {
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "dependency path is not workspace-relative",
        ));
    }
    let display = path.to_string_lossy();
    if display.chars().any(char::is_control) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "dependency path contains control characters",
        ));
    }
    Ok(if display.is_empty() {
        ".".to_string()
    } else {
        display.into_owned()
    })
}

fn normalize(path: &Path) -> PathBuf {
    workspace_fs::normalize_absolute(path)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
}

const fn complete_by_default() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "freshness-test";
    const SPILL_PATH: &str = ".lulu/sessions/freshness-test/tool-cache/run-call.txt";

    fn layout() -> SessionLayout {
        SessionLayout::under(Path::new(".lulu/sessions"), SESSION).unwrap()
    }

    /// Recorded provenance and content-addressed filenames depend on this
    /// exact encoding: lowercase, zero-padded hex of SHA-256.
    #[test]
    fn content_sha256_is_lowercase_hex_of_sha256() {
        assert_eq!(
            content_sha256(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            content_sha256("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn write_spill(workspace: &Path, content: &str) {
        std::fs::create_dir_all(workspace.join(layout().tool_cache)).unwrap();
        std::fs::write(workspace.join(SPILL_PATH), content).unwrap();
    }

    fn entry(content: &str, provenance: SpillProvenance) -> SpillEntry {
        SpillEntry {
            version: 2,
            record_id: "record".into(),
            session_id: SESSION.into(),
            run_id: "run".into(),
            call_id: "call".into(),
            tool: "text_search".into(),
            path: SPILL_PATH.into(),
            total_chars: content.chars().count(),
            head_chars: 10,
            tail_chars: 5,
            first_line: "result".into(),
            provenance: Some(provenance),
        }
    }

    #[test]
    fn dependency_hashes_detect_workspace_changes_and_spill_tampering() {
        let workspace = tempfile::TempDir::new().unwrap();
        let roots = vec![workspace.path().to_path_buf()];
        std::fs::create_dir_all(workspace.path().join("src")).unwrap();
        std::fs::write(workspace.path().join("src/lib.rs"), "pub fn one() {}").unwrap();
        let args = serde_json::json!({"path": "src", "pattern": "fn"});
        let before = capture_tool_basis(&roots, "text_search", &args);
        let after = capture_tool_basis(&roots, "text_search", &args);
        let content = "large search result";
        write_spill(workspace.path(), content);
        let entry = entry(
            content,
            finish_provenance(before, after, Some(&args), content),
        );

        let layout = layout();
        let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
        assert_eq!(evaluator.evaluate(&entry), FreshnessStatus::Fresh);

        let mut partial = entry.clone();
        let Some(SpillProvenance {
            basis: FreshnessBasis::Dependencies { complete, .. },
            ..
        }) = partial.provenance.as_mut()
        else {
            panic!("test entry should have dependency provenance");
        };
        *complete = false;
        let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
        assert_eq!(evaluator.evaluate(&partial), FreshnessStatus::Unknown);

        std::fs::write(workspace.path().join("src/lib.rs"), "pub fn two() {}").unwrap();
        let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
        assert!(matches!(
            evaluator.evaluate(&entry),
            FreshnessStatus::Stale { changed_paths } if changed_paths == ["src"]
        ));
        let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
        assert!(matches!(
            evaluator.evaluate(&partial),
            FreshnessStatus::Stale { .. }
        ));

        std::fs::write(workspace.path().join(SPILL_PATH), "tampered").unwrap();
        let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
        assert_eq!(evaluator.evaluate(&entry), FreshnessStatus::Corrupt);
    }

    #[test]
    fn mutation_during_generation_never_certifies_freshness() {
        let workspace = tempfile::TempDir::new().unwrap();
        let roots = vec![workspace.path().to_path_buf()];
        std::fs::write(workspace.path().join("source.rs"), "one").unwrap();
        let args = serde_json::json!({"path": "source.rs"});
        let before = dependency_basis(&roots, &args, false);
        std::fs::write(workspace.path().join("source.rs"), "two").unwrap();
        let after = dependency_basis(&roots, &args, false);
        let provenance = finish_provenance(before, after, Some(&args), "result");
        assert_eq!(provenance.basis, FreshnessBasis::Unknown);
    }

    #[test]
    fn directory_snapshot_detects_created_and_deleted_paths() {
        let workspace = tempfile::TempDir::new().unwrap();
        let roots = vec![workspace.path().to_path_buf()];
        std::fs::create_dir(workspace.path().join("src")).unwrap();
        let args = serde_json::json!({"path": "src"});
        let empty = capture_tool_basis(&roots, "repo_map", &args);
        std::fs::write(workspace.path().join("src/new.rs"), "fn new() {}").unwrap();
        let created = capture_tool_basis(&roots, "repo_map", &args);
        assert_ne!(empty, created);
        std::fs::remove_file(workspace.path().join("src/new.rs")).unwrap();
        assert_eq!(empty, capture_tool_basis(&roots, "repo_map", &args));
    }

    #[test]
    fn tool_families_choose_safe_freshness_policies() {
        let workspace = tempfile::TempDir::new().unwrap();
        let roots = vec![workspace.path().to_path_buf()];
        let args = serde_json::json!({});
        assert_eq!(
            capture_tool_basis(&roots, "web_search", &args),
            FreshnessBasis::External
        );
        assert_eq!(
            capture_tool_basis(&roots, "write", &args),
            FreshnessBasis::Historical
        );
        assert_eq!(
            capture_tool_basis(&roots, "bash", &args),
            FreshnessBasis::Unknown
        );
        assert_eq!(
            capture_deliverable_basis(&roots),
            FreshnessBasis::Historical
        );
    }
}
