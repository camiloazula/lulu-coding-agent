//! The guide guard: a change is refused until the model has `read` the guide
//! files that cover it.
//!
//! The system prompt only names the guides, and a weak model ignores a prompt
//! rule to read them, so the rule is backed here. A change of a file needs two
//! guides read: its folder's root guide, and the nearest guide above the file
//! (the deepest one covering it, which builds on the root's; the agents.md
//! convention is that the nearest wins). When both are missing one refusal
//! names both. The refusal names the files and never carries their text: a
//! guide reaches the model as the result of its own `read`.
//!
//! The root guide of a folder is what `configure` found; the nested ones are
//! looked for here, when the file is changed, by the folders from the file up
//! to its folder's root ([`crate::guides::nested_guides`]), so nothing walks a
//! tree and nothing is capped.
//!
//! A guide is known by its path as the file system names it, never by its
//! name: a source folder's `AGENTS.md` is not the primary's. A guide read is
//! kept in the session's state, so it survives a compaction (which does not
//! touch the state) and a resume (which rebuilds it from the session's
//! journal, [`rebuild`]); a new or cleared session starts unread.
//!
//! Only the `read` tool counts. Seeing the file through `bash` (`cat`) is not
//! reading it, the same as for an edit's read-before-edit gate in grounding.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use capabilities_core::guard_paths::tool_home;
use capabilities_core::history::{self, HistoryKind};
use capabilities_core::workspace_fs::tool_path;
use capabilities_core::{
    is_error_result, CapabilityContext, GuideFiles, Held, ToolGate, ToolIdentity,
};
use config::GuideScope;
use model::Decision;
use serde_json::Value;

use crate::guides::{
    find_in, is_guide, nested_guides, owner, real_place, spelled, Folder, RootGuide, Rules,
};

const OWNER: &str = "workspace-context";
const GUIDES_READ: &str = "guides_read";

/// The guide files this session has read, by their real paths. Kept in the
/// session's state so a new or cleared session starts unread; by path, so
/// switching to a profile with another guide asks for that one, and a source
/// folder's guide is no read of the primary's.
#[derive(Default)]
pub(crate) struct GuidesRead(Mutex<HashSet<PathBuf>>);

impl GuidesRead {
    fn has(&self, path: &Path) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(path)
    }

    fn note(&self, path: PathBuf) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path);
    }
}

fn guides_read(ctx: &CapabilityContext) -> std::sync::Arc<GuidesRead> {
    ctx.session_state
        .get_or_insert_with(OWNER, GUIDES_READ, GuidesRead::default)
}

/// What the guard reads of the session to judge a call.
pub(crate) struct Judging<'a> {
    pub(crate) rules: Rules,
    pub(crate) scope: GuideScope,
    pub(crate) workspace_dirs: &'a [PathBuf],
    /// The root guides found when the capability was configured, for the
    /// session's profile.
    pub(crate) roots: &'a [RootGuide],
}

/// One guide a change waits for.
struct Need {
    path: PathBuf,
    /// Whether it is the root guide of the primary folder.
    project_guide: bool,
}

/// Refuse a file-changing call while the session has not read the guides that
/// cover the file. Abstains (`Proceed`) on everything else, and never answers
/// `Allow`: the permission capability authorizes the write.
///
/// It also abstains when the caller already approved this exact call (a
/// resumed run, which may have a fresh session state), for a file in no folder
/// whose guides count, and for a guide that is gone from the workspace since it
/// was found: a file that cannot be read cannot be asked for.
pub(crate) fn gate(
    ctx: &CapabilityContext,
    name: &str,
    args: &Value,
    judging: &Judging<'_>,
) -> ToolGate {
    if !ToolIdentity::parse(name).is_some_and(ToolIdentity::writes_file) {
        return ToolGate::Proceed;
    }
    if matches!(
        ctx.call_decision,
        Some(Decision::Approve | Decision::ApproveWith { .. })
    ) {
        return ToolGate::Proceed;
    }
    if judging.rules.is_off() {
        return ToolGate::Proceed;
    }
    let (Some(path), Some(primary)) = (
        args.get("path").and_then(Value::as_str),
        judging.workspace_dirs.first(),
    ) else {
        return ToolGate::Proceed;
    };
    let target = real_place(&tool_path(primary, tool_home().as_deref(), Path::new(path)));
    let Some(folder) = owner(judging.workspace_dirs, judging.scope, &target) else {
        return ToolGate::Proceed;
    };
    let needs = needs_of(&folder, &target, judging);
    let read = guides_read(ctx);
    let missing: Vec<&Need> = needs.iter().filter(|need| !read.has(&need.path)).collect();
    if missing.is_empty() {
        return ToolGate::Proceed;
    }
    let shown: Vec<String> = missing
        .iter()
        .map(|need| spelled(primary, &need.path))
        .collect();
    ToolGate::hold(
        Held::GuideFirst(GuideFiles::new(&shown.join(" and "))),
        refusal(&missing, &shown, path),
    )
}

/// The guides a change of `target` in `folder` waits for, outermost first: the
/// folder's root guide (when it has one that is still there) and the nearest
/// guide above the target.
fn needs_of(folder: &Folder, target: &Path, judging: &Judging<'_>) -> Vec<Need> {
    // A folder of the project has the root guide `configure` found; a
    // repository nested in one is a root of its own, looked at now.
    let root = match judging
        .roots
        .iter()
        .find(|root| root.folder.dir == folder.dir)
    {
        Some(root) => Some((root.found.path.clone(), root.folder.primary)),
        None => find_in(&folder.dir, judging.rules).map(|found| (found.path, false)),
    };
    let mut needs: Vec<Need> = root
        .filter(|(path, _)| path.is_file())
        .map(|(path, project_guide)| Need {
            path,
            project_guide,
        })
        .into_iter()
        .collect();
    let nearest = nested_guides(&folder.dir, target, judging.rules)
        .into_iter()
        .next();
    if let Some(found) = nearest {
        if !needs.iter().any(|need| need.path == found.path) {
            needs.push(Need {
                path: found.path,
                project_guide: false,
            });
        }
    }
    needs
}

/// What the model is told: every guide it owes, in one refusal.
fn refusal(missing: &[&Need], shown: &[String], path: &str) -> String {
    if let ([need], [guide]) = (missing, shown) {
        return if need.project_guide {
            format!(
                "read the project guide `{guide}` before your first change; it holds the \
                 architecture and conventions. Call the `read` tool on it first, then retry."
            )
        } else {
            format!(
                "read the guide `{guide}` before you change `{path}`; it holds the conventions \
                 of the folder the file is in. Call the `read` tool on it first, then retry."
            )
        };
    }
    let list = shown
        .iter()
        .map(|guide| format!("`{guide}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    format!(
        "read the guides {list} before you change `{path}`; the nearer one builds on the \
         outer one. Call the `read` tool on each first, then retry."
    )
}

/// What a `read` of a guide file was: the file, as the file system names it.
/// `None` for a read that failed, a file that is no guide ([`is_guide`]), or a
/// call that is no `read`. The call's own `data.path` wins over the argument:
/// a read may land on another file than the one asked.
pub(crate) fn guide_read(
    name: &str,
    args: &Value,
    result: &str,
    workspace_dirs: &[PathBuf],
) -> Option<PathBuf> {
    if ToolIdentity::parse(name) != Some(ToolIdentity::Read) || is_error_result(result) {
        return None;
    }
    let primary = workspace_dirs.first()?;
    let read = served_path(result)
        .or_else(|| args.get("path").and_then(Value::as_str).map(str::to_string))?;
    let place = real_place(&tool_path(
        primary,
        tool_home().as_deref(),
        Path::new(&read),
    ));
    is_guide(&place).then_some(place)
}

/// The `data.path` a `read` result says it read.
fn served_path(result: &str) -> Option<String> {
    let value: Value = serde_json::from_str(result).ok()?;
    value.get("data")?.get("path")?.as_str().map(str::to_string)
}

/// Note `place` (a guide file) as read in the session.
pub(crate) fn note_read(ctx: &CapabilityContext, place: PathBuf) {
    guides_read(ctx).note(place);
}

/// Rebuild the session's guides read from its journal the first time a turn
/// of it runs in this process, before any call of the turn: a session resumed
/// in a new process starts with the guides it read, as far as the journal
/// says (a journal that lost its oldest lines to its bound, or cannot be read,
/// asks again). A session that has a record already, or no journal (a
/// detached context), is left as it is.
pub(crate) async fn rebuild(ctx: &CapabilityContext) {
    if ctx
        .session_state
        .get::<GuidesRead>(OWNER, GUIDES_READ)
        .is_some()
    {
        return;
    }
    let (Some(layout), Some(workspace)) =
        (ctx.session_layout(), ctx.workspace_dirs.first().cloned())
    else {
        return;
    };
    let read = tokio::task::spawn_blocking(move || {
        history::read_journal_nofollow(&workspace, &layout)
            .map(|journal| read_in(&journal, &workspace))
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    let _ = ctx
        .session_state
        .get_or_insert_with(OWNER, GUIDES_READ, || GuidesRead(Mutex::new(read)));
}

/// The guide files the successful `read` calls of `journal` read, by their
/// real paths. The journal keeps the path as the model wrote it, so it is
/// resolved against the `workspace` as a call resolves it.
fn read_in(journal: &history::Journal, workspace: &Path) -> HashSet<PathBuf> {
    journal
        .events
        .iter()
        .filter(|event| event.kind == HistoryKind::ToolCompleted)
        .filter(|event| event.status.as_deref() != Some("error"))
        .filter(|event| {
            event.tool.as_deref().and_then(ToolIdentity::parse) == Some(ToolIdentity::Read)
        })
        .filter_map(|event| event.path.as_deref())
        .map(|path| {
            real_place(&tool_path(
                workspace,
                tool_home().as_deref(),
                Path::new(path),
            ))
        })
        .filter(|place| is_guide(place))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use capabilities_core::history::{HistoryEvent, Journal};

    fn event(kind: HistoryKind, tool: &str, status: &str, path: &str) -> HistoryEvent {
        let mut event = HistoryEvent::new("s", "r", 1, kind);
        event.tool = Some(tool.to_string());
        event.status = Some(status.to_string());
        event.path = Some(path.to_string());
        event
    }

    /// The journal gives back the guides a session read, by real path, and
    /// nothing else: not a failed read, a write, a file that is no guide, or
    /// a guide of the same name in another folder.
    #[test]
    fn a_journal_gives_the_guides_that_were_read() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().canonicalize().unwrap();
        std::fs::create_dir(ws.join("svc")).unwrap();
        for guide in ["AGENTS.md", "svc/AGENTS.md", "README.md"] {
            std::fs::write(ws.join(guide), "text").unwrap();
        }
        let done = || HistoryKind::ToolCompleted;
        let events = vec![
            event(done(), "read", "ok", "AGENTS.md"),
            event(done(), "read", "ok", "svc/AGENTS.md"),
            event(done(), "read", "error", "CLAUDE.md"),
            event(done(), "write", "ok", "svc/CLAUDE.md"),
            event(done(), "read", "ok", "README.md"),
            event(HistoryKind::UserRequest, "read", "ok", "svc/CLAUDE.md"),
        ];
        let journal = Journal {
            lines: events.len(),
            events,
        };
        let read = read_in(&journal, &ws);
        assert_eq!(
            read,
            HashSet::from([ws.join("AGENTS.md"), ws.join("svc/AGENTS.md")])
        );
    }

    /// A session with a record already is left as it is, and one with no
    /// journal (a detached context) starts with none.
    #[tokio::test]
    async fn a_rebuild_leaves_a_session_with_a_record_alone() {
        let ctx = CapabilityContext::detached();
        rebuild(&ctx).await;
        assert!(ctx
            .session_state
            .get::<GuidesRead>(OWNER, GUIDES_READ)
            .is_none());
        note_read(&ctx, PathBuf::from("/ws/AGENTS.md"));
        rebuild(&ctx).await;
        assert!(guides_read(&ctx).has(Path::new("/ws/AGENTS.md")));
    }

    /// A guide the file system names otherwise than its convention does is
    /// still one: the file a link `AGENTS.md` leads to, and (on a disk that
    /// folds case) `agents.md`, which `AGENTS.md` opens.
    #[test]
    fn a_guide_under_another_name_is_read_as_a_guide() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().canonicalize().unwrap();
        std::fs::write(ws.join("CONVENTIONS.md"), "text").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(ws.join("CONVENTIONS.md"), ws.join("AGENTS.md")).unwrap();
        std::fs::write(ws.join("NOTES.md"), "text").unwrap();
        let done = || HistoryKind::ToolCompleted;
        let events = vec![
            event(done(), "read", "ok", "CONVENTIONS.md"),
            event(done(), "read", "ok", "NOTES.md"),
        ];
        let journal = Journal {
            lines: events.len(),
            events,
        };
        let read = read_in(&journal, &ws);
        #[cfg(unix)]
        assert_eq!(read, HashSet::from([ws.join("CONVENTIONS.md")]));
        #[cfg(not(unix))]
        assert!(read.is_empty());
        // The read result's own path is the real file's, as a call records it.
        #[cfg(unix)]
        {
            let result = format!(
                r#"{{"code":"ok","data":{{"path":"{}"}}}}"#,
                ws.join("CONVENTIONS.md").display()
            );
            let place = guide_read(
                "read",
                &serde_json::json!({}),
                &result,
                std::slice::from_ref(&ws),
            );
            assert_eq!(place, Some(ws.join("CONVENTIONS.md")));
        }
    }

    /// On a disk that folds case a guide lives as `agents.md` and is opened
    /// as `AGENTS.md`: the real name is what the read is recorded under.
    #[test]
    fn a_guide_on_a_case_folding_disk_is_read_as_a_guide() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().canonicalize().unwrap();
        std::fs::write(ws.join("agents.md"), "text").unwrap();
        if !ws.join("AGENTS.md").exists() {
            return;
        }
        let place = guide_read(
            "read",
            &serde_json::json!({ "path": "AGENTS.md" }),
            r#"{"code":"ok","data":{}}"#,
            std::slice::from_ref(&ws),
        );
        assert_eq!(place, Some(ws.join("agents.md")));
    }
}
