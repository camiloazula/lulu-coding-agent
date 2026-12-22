use std::path::{Component, Path, PathBuf};

use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::{spill, SessionLayout};

use crate::ledger::reads::ShellView;
use crate::spill_evidence::verbatim_spans;

/// The unread-spill rule: shortest verbatim span worth checking against spill
/// files. Below this, quotes are too generic (a keyword, a short identifier) to
/// be evidence of citing unseen content.
pub(crate) const MIN_QUOTED_SPAN_CHARS: usize = 40;
/// The unread-spill rule: most spans checked per answer (bounds the
/// string-search work).
pub(crate) const MAX_QUOTED_SPANS: usize = 5;
/// The unread-spill rule: most chars of a matched span quoted back in the
/// bounce feedback.
const QUOTE_PREVIEW_CHARS: usize = 80;
/// The unread-spill rule: most spill files inspected per answer.
const MAX_SPILL_FILES: usize = 5;
/// The unread-spill rule: largest spill file inspected. Bigger files are
/// skipped (abstain) — the check must stay cheap enough to run on every finish.
const MAX_SPILL_FILE_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) async fn manifest_entry_keys(
    workspace: &Path,
    layout: &SessionLayout,
) -> std::collections::HashSet<String> {
    let workspace = workspace.to_path_buf();
    let manifest_layout = layout.clone();
    match tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&workspace, &manifest_layout)
    })
    .await
    {
        Ok(Ok(raw)) => spill::parse_manifest(&raw)
            .iter()
            .filter(|entry| layout.is_spill_path(&entry.path))
            .map(manifest_entry_key)
            .collect(),
        _ => std::collections::HashSet::new(),
    }
}

/// Identity used by the turn baseline. New records carry a globally unique
/// ID; the fallback keeps manifests written by older lulu versions from being
/// misclassified as freshly-created spills after an upgrade.
fn manifest_entry_key(entry: &spill::SpillEntry) -> String {
    if entry.record_id.is_empty() {
        format!("legacy:{}\0{}", entry.call_id, entry.path)
    } else {
        entry.record_id.clone()
    }
}

/// What this turn saw, as the unread-spill rule weighs it.
pub(crate) struct TurnEvidence<'a> {
    /// Manifest identities present at turn start.
    pub(crate) baseline: &'a std::collections::HashSet<String>,
    /// Normalized paths successfully read this turn.
    pub(crate) read_norm: &'a std::collections::HashSet<String>,
    /// Text `read` returned, by normalized path.
    pub(crate) read_excerpts: &'a std::collections::HashMap<String, Vec<String>>,
    /// Text `bash` showed whole, with the command that showed it.
    pub(crate) shell_views: &'a [ShellView],
}

/// The unread-spill check over this turn's `evidence`. Returns bounce feedback,
/// or `None` to abstain/accept.
///
/// Both sub-checks require POSITIVE evidence against a spill file on disk:
/// naming an unread spill path (the unread-spill rule's named-spill part), or a
/// verbatim span found in a spill file but NOT in its visible head/tail excerpt
/// (the unread-spill rule's unseen-quote part — content the model cannot have
/// seen). A span that matches nothing abstains: we can't enumerate every
/// legitimate source the model may be quoting.
pub(crate) async fn unread_spill_feedback(
    output: &str,
    evidence: &TurnEvidence<'_>,
    layout: &SessionLayout,
    run_id: &str,
    workspace: &Path,
) -> Option<String> {
    let manifest_workspace = workspace.to_path_buf();
    let manifest_layout = layout.clone();
    let raw = tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&manifest_workspace, &manifest_layout)
    })
    .await
    .ok()?
    .ok()?;
    let entries = spill::parse_manifest(&raw);
    let current: Vec<&spill::SpillEntry> = entries
        .iter()
        .filter(|entry| layout.is_spill_path(&entry.path))
        .filter(|entry| entry.session_id == layout.session_id)
        .filter(|entry| {
            if entry.run_id.is_empty() {
                !evidence.baseline.contains(&manifest_entry_key(entry))
            } else {
                entry.run_id == run_id && !evidence.baseline.contains(&manifest_entry_key(entry))
            }
        })
        .collect();
    if current.is_empty() {
        return None;
    }

    // The unread-spill rule's named-spill part — the answer names a spill file
    // it never read.
    for entry in &current {
        if !evidence
            .read_norm
            .contains(&norm_at(&entry.path, workspace))
            && output.contains(&entry.path)
        {
            return Some(format!(
                "Your answer names `{path}`, a saved output you did not read: only its start \
                 and end were shown to you. `read` the part you need and check it before you \
                 finish.",
                path = entry.path
            ));
        }
    }

    // The unread-spill rule's unseen-quote part — a verbatim quote that exists
    // only in a spill file's unseen middle.
    let spans = verbatim_spans(output);
    if spans.is_empty() {
        return None;
    }
    let mut scanned = Vec::new();
    // The manifest is append-ordered, so inspect the newest spills first.
    // Final answers overwhelmingly rely on the most recent observations; taking
    // from the front silently skipped them once a run produced more than the cap.
    for entry in current.iter().rev().take(MAX_SPILL_FILES) {
        let spill_workspace = workspace.to_path_buf();
        let spill_layout = layout.clone();
        let spill_path = entry.path.clone();
        let Ok(Ok(len)) = tokio::task::spawn_blocking(move || {
            spill::spill_file_len_nofollow(&spill_workspace, &spill_layout, &spill_path)
        })
        .await
        else {
            continue; // spill cleaned up → nothing to check against
        };
        if len > MAX_SPILL_FILE_BYTES {
            continue; // too big to scan cheaply → abstain for this file
        }
        let spill_workspace = workspace.to_path_buf();
        let spill_layout = layout.clone();
        let spill_path = entry.path.clone();
        let Ok(Ok(content)) = tokio::task::spawn_blocking(move || {
            spill::read_spill_nofollow(&spill_workspace, &spill_layout, &spill_path)
        })
        .await
        else {
            continue;
        };
        // The visible excerpts, by the char offsets the manifest recorded.
        let head: String = content.chars().take(entry.head_chars).collect();
        let tail_start = content.chars().count().saturating_sub(entry.tail_chars);
        let tail: String = content.chars().skip(tail_start).collect();
        let normalized = norm_at(&entry.path, workspace);
        let mut observed = evidence
            .read_excerpts
            .get(&normalized)
            .cloned()
            .unwrap_or_default();
        observed.extend(
            evidence
                .shell_views
                .iter()
                .filter(|view| names_spill(&view.command, &entry.path, &normalized))
                .flat_map(|view| view.evidence.iter().cloned()),
        );
        scanned.push((entry.path.as_str(), content, head, tail, observed));
    }
    for span in &spans {
        if names_workspace_path(span, evidence.read_norm, workspace).await {
            continue;
        }
        // A span visible in ANY spill excerpt is legitimate even if the same
        // text also happens to occur in another spill's unseen middle.
        if scanned.iter().any(|(_, _, head, tail, observed)| {
            head.contains(span)
                || tail.contains(span)
                || observed.iter().any(|excerpt| excerpt.contains(span))
        }) {
            continue;
        }
        if let Some((path, line)) = scanned.iter().find_map(|(path, content, _, _, _)| {
            content.find(span).map(|at| (path, line_of(content, at)))
        }) {
            let preview = preview(span, QUOTE_PREVIEW_CHARS);
            return Some(format!(
                "Your answer quotes `{preview}`, which is in a part of `{path}` (line {line}) \
                 that you were not shown. `read` that file around line {line} and correct the \
                 quote, or take it out."
            ));
        }
    }
    None
}

/// Whether a shell `command` names the spill at `path` (workspace-relative, as
/// the manifest records it; `normalized` is its absolute form). The file name
/// alone counts too (`cd tool-cache && head x.txt`): spill names carry the run
/// and call ids, so they are unique.
fn names_spill(command: &str, path: &str, normalized: &str) -> bool {
    command.contains(path)
        || command.contains(normalized)
        || Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| command.contains(name))
}

/// The 1-based line of `content` holding byte offset `at`.
fn line_of(content: &str, at: usize) -> usize {
    content[..at].matches('\n').count() + 1
}

/// `span` cut to its first `max` chars, with `…` when cut. A multi-line span
/// (a fenced block) keeps only its first line, marked the same way.
pub(crate) fn preview(span: &str, max: usize) -> String {
    let first = span.lines().next().unwrap_or_default();
    let cut: String = first.chars().take(max).collect();
    if cut.len() < span.len() {
        format!("{cut}…")
    } else {
        cut
    }
}

/// A span that names a path in the workspace (one read this turn, or one on
/// disk) is a name, not a quote. The model can know it from a listing, a read,
/// or the project guide, so finding it in a spill's unseen middle proves
/// nothing: a repo map lists every file. Only whitespace-free spans qualify, so
/// prose never takes this exit; a trailing `:line` / `:line:col` and a
/// trailing `/` are ignored. A path outside the workspace never qualifies.
async fn names_workspace_path(
    span: &str,
    read_norm: &std::collections::HashSet<String>,
    workspace: &Path,
) -> bool {
    if span.chars().any(char::is_whitespace) {
        return false;
    }
    let path = strip_line_suffix(span).trim_end_matches('/');
    if path.is_empty() {
        return false;
    }
    let normalized = norm_at(path, workspace);
    if !Path::new(&normalized).starts_with(workspace) {
        return false;
    }
    read_norm.contains(&normalized) || tokio::fs::try_exists(&normalized).await.unwrap_or(false)
}

/// `path:12` and `path:12:5` → `path`; anything else is returned unchanged.
pub(crate) fn strip_line_suffix(span: &str) -> &str {
    let mut rest = span;
    for _ in 0..2 {
        match rest.rsplit_once(':') {
            Some((head, number))
                if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                rest = head;
            }
            _ => break,
        }
    }
    rest
}

/// Lexically resolve `path` to an absolute, `.`/`..`-folded string against the
/// workspace root (no filesystem access, so it works for not-yet-created files).
/// It is spelled with `/` as results and citations spell paths, so that the
/// keys compare as text.
pub(crate) fn norm_at(path: &str, workspace: &Path) -> String {
    let file = Path::new(path);
    let joined = if file.is_absolute() {
        file.to_path_buf()
    } else {
        workspace.join(file)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    slash_spelled(&out)
}
