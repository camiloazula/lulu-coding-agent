use std::path::{Component, Path, PathBuf};

use capabilities_core::spill;

use super::spill_evidence::verbatim_spans;

/// R11: shortest verbatim span worth checking against spill files. Below this,
/// quotes are too generic (a keyword, a short identifier) to be evidence of
/// citing unseen content.
pub(super) const R11_MIN_SPAN_CHARS: usize = 40;
/// R11: most spans checked per answer (bounds the string-search work).
pub(super) const R11_MAX_SPANS: usize = 5;
/// R11: most spill files inspected per answer.
const R11_MAX_FILES: usize = 5;
/// R11: largest spill file inspected. Bigger files are skipped (abstain) —
/// the check must stay cheap enough to run on every finish.
const R11_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

pub(super) async fn manifest_entry_keys(
    workspace: &Path,
    session_id: &str,
) -> std::collections::HashSet<String> {
    let workspace = workspace.to_path_buf();
    let session_id = session_id.to_string();
    let manifest_session_id = session_id.clone();
    match tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&workspace, &manifest_session_id)
    })
    .await
    {
        Ok(Ok(raw)) => spill::parse_manifest(&raw)
            .iter()
            .filter(|entry| spill::is_safe_spill_path_for_session(&entry.path, &session_id))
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

/// The R11 check. `baseline` contains manifest identities present at turn start;
/// `read_norm` is the set of normalized paths successfully read this turn.
/// Returns bounce feedback, or `None` to abstain/accept.
///
/// Both sub-checks require POSITIVE evidence against a spill file on disk:
/// naming an unread spill path (R11a), or a verbatim span found in a spill
/// file but NOT in its visible head/tail excerpt (R11b — content the model
/// cannot have seen). A span that matches nothing abstains: we can't
/// enumerate every legitimate source the model may be quoting.
pub(super) async fn r11_feedback(
    output: &str,
    baseline: &std::collections::HashSet<String>,
    read_norm: &std::collections::HashSet<String>,
    read_excerpts: &std::collections::HashMap<String, Vec<String>>,
    session_id: &str,
    run_id: &str,
    workspace: &Path,
) -> Option<String> {
    let manifest_workspace = workspace.to_path_buf();
    let manifest_session_id = session_id.to_string();
    let raw = tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&manifest_workspace, &manifest_session_id)
    })
    .await
    .ok()?
    .ok()?;
    let entries = spill::parse_manifest(&raw);
    let current: Vec<&spill::SpillEntry> = entries
        .iter()
        .filter(|e| spill::is_safe_spill_path_for_session(&e.path, session_id))
        .filter(|e| e.session_id == session_id)
        .filter(|e| {
            if e.run_id.is_empty() {
                !baseline.contains(&manifest_entry_key(e))
            } else {
                e.run_id == run_id && !baseline.contains(&manifest_entry_key(e))
            }
        })
        .collect();
    if current.is_empty() {
        return None;
    }

    // R11a — the answer names a spill file it never read.
    for e in &current {
        if !read_norm.contains(&norm(&e.path)) && output.contains(&e.path) {
            return Some(format!(
                "Your answer cites `{path}`, but you never read it — only the visible \
                 head/tail of that output ever entered your context. `read` {path} \
                 (or the relevant slice) and re-check before finishing.",
                path = e.path
            ));
        }
    }

    // R11b — a verbatim quote that exists only in a spill file's unseen middle.
    let spans = verbatim_spans(output);
    if spans.is_empty() {
        return None;
    }
    let mut scanned = Vec::new();
    // The manifest is append-ordered, so inspect the newest spills first.
    // Final answers overwhelmingly rely on the most recent observations; taking
    // from the front silently skipped them once a run produced more than the cap.
    for e in current.iter().rev().take(R11_MAX_FILES) {
        let spill_workspace = workspace.to_path_buf();
        let spill_path = e.path.clone();
        let Ok(Ok(len)) = tokio::task::spawn_blocking(move || {
            spill::spill_file_len_nofollow(&spill_workspace, &spill_path)
        })
        .await
        else {
            continue; // spill cleaned up → nothing to check against
        };
        if len > R11_MAX_FILE_BYTES {
            continue; // too big to scan cheaply → abstain for this file
        }
        let spill_workspace = workspace.to_path_buf();
        let spill_path = e.path.clone();
        let Ok(Ok(content)) = tokio::task::spawn_blocking(move || {
            spill::read_spill_nofollow(&spill_workspace, &spill_path)
        })
        .await
        else {
            continue;
        };
        // The visible excerpts, by the char offsets the manifest recorded.
        let head: String = content.chars().take(e.head_chars).collect();
        let tail_start = content.chars().count().saturating_sub(e.tail_chars);
        let tail: String = content.chars().skip(tail_start).collect();
        let observed = read_excerpts
            .get(&norm(&e.path))
            .cloned()
            .unwrap_or_default();
        scanned.push((e.path.as_str(), content, head, tail, observed));
    }
    for span in &spans {
        // A span visible in ANY spill excerpt is legitimate even if the same
        // text also happens to occur in another spill's unseen middle.
        if scanned.iter().any(|(_, _, head, tail, observed)| {
            head.contains(span)
                || tail.contains(span)
                || observed.iter().any(|excerpt| excerpt.contains(span))
        }) {
            continue;
        }
        if let Some((path, _, _, _, _)) = scanned
            .iter()
            .find(|(_, content, _, _, _)| content.contains(span))
        {
            return Some(format!(
                "Your answer quotes content that exists only in the UNSEEN middle of \
                 `{path}` — that region was truncated out of your context, so the \
                 quote is a reconstruction, not an observation. `read` {path} to \
                 verify it (and fix it if it differs), then finish."
            ));
        }
    }
    None
}

/// Lexically resolve `path` to an absolute, `.`/`..`-folded string against the
/// workspace root (no filesystem access, so it works for not-yet-created files).
pub(super) fn norm(path: &str) -> String {
    let p = Path::new(path);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        capabilities_core::workspace_dirs()
            .into_iter()
            .next()
            .unwrap_or_default()
            .join(p)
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
    out.to_string_lossy().into_owned()
}
