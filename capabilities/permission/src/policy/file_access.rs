//! The glue that judges a `read`, `write` or `edit` call: the file guard on its
//! path, the secrets guard on the text it writes, and the disk where it lands.

use capabilities_core::guard_paths::{self, judge_address};
use capabilities_core::workspace_fs::is_unasked_share;
use capabilities_core::{CapabilityContext, PATH_ARG};
use config::StorageDirs;
use milo_guards::file::{self, Access};
use milo_guards::secrets;
use milo_guards::shell::{judge as judge_line, Rule};
use milo_guards::url;
use milo_guards::{Finding, Paths};
use model::GuardedKind;
use serde_json::Value;
use std::path::{Path, PathBuf};

use super::bypass::asks_in_text;
use super::{reach, Judged};
use crate::Mode;

/// What the guards find in a `read`, `write` or `edit`: the file guard's
/// findings for the path in `args` and, for a call that puts text in a file
/// (`text_arg` names the argument that holds it), the secrets guard's findings
/// for that text. The io tools resolve a relative path against the first
/// workspace folder, whatever folder the shell is in, so that is the folder it
/// is judged from. A call with no path to read is `unreadable`, never safe.
///
/// The io tools touch the place the gate judged and refuse nothing on their
/// own, so this is the one decision on where a file call may reach. In
/// `Manual` a read the guard found nothing in is looked at on the disk too,
/// as a shell line's reads are (`reach`): one that lands beyond the workspace
/// is [`Judged::ReadBeyond`] and asks, as `cat /etc/hosts` does.
pub(super) fn judge_file(
    ctx: &CapabilityContext,
    mode: Mode,
    access: Access,
    text_arg: Option<&str>,
    args: &Value,
) -> Option<Judged> {
    let path = args.get(PATH_ARG).and_then(Value::as_str);
    let paths = guard_paths::tool_guard_paths(ctx);
    let (file, spelled_on_disk) = file_findings(access, path, &paths);
    let secrets = match text_arg {
        Some(arg) if !is_credentials_file(path, spelled_on_disk.as_deref(), &paths) => {
            secrets_in(args, arg)
        }
        _ => Vec::new(),
    };
    // A write is always judged, since a safe one is not a risky one.
    if access == Access::Write || !file.is_empty() {
        return Some(Judged::File { file, secrets });
    }
    // A read with nothing found runs as it did, bar one beyond the workspace
    // in `Manual`.
    let place = tool_place(&paths, path?);
    (mode == Mode::Manual
        && !reach::place_stays_inside(&place, &paths, StorageDirs::lulu_home().root()))
    .then(|| Judged::ReadBeyond(place.display().to_string()))
}

/// What a `read_outside` finding says: a read the file guard found nothing in
/// that lands beyond the workspace, which `Manual` asks about.
pub(super) const READS_BEYOND: &str = "reads beyond the workspace";

/// Where a file tool's `path` lands on the disk: placed as the io tools place
/// it (`workspace_fs::tool_path`: `~` the home folder, relative from the first
/// workspace folder), with the links of its deepest existing part followed.
fn tool_place(paths: &Paths, path: &str) -> PathBuf {
    let written = written_place(paths, path);
    on_disk(paths, &written).unwrap_or(written)
}

/// [`guard_paths::resolve_deepest`], but never for a place that only looking at
/// would connect to another machine (`is_unasked_share`): that one is judged
/// by its spelling.
fn on_disk(paths: &Paths, written: &Path) -> Option<PathBuf> {
    if unasked_share(paths, written) {
        return None;
    }
    guard_paths::resolve_deepest(written)
}

fn unasked_share(paths: &Paths, written: &Path) -> bool {
    let known: Vec<PathBuf> = paths
        .workspaces
        .iter()
        .chain([&paths.home])
        .cloned()
        .collect();
    is_unasked_share(written, &known)
}

/// `path` placed as the io tools place it, as written: no link followed.
fn written_place(paths: &Paths, path: &str) -> PathBuf {
    capabilities_core::workspace_fs::tool_path(&paths.cwd, Some(&paths.home), Path::new(path))
}

/// The file guard's findings for `path` (`None`: no path to read, which is
/// `unreadable`), and the path as the disk resolves it. The guard never
/// touches the disk, and the io tools only refuse a symlink as the last part
/// of a path: `docs/config` with `docs` a link to `.git` is safe by its
/// spelling and writes into the repository's history. So the path is judged
/// as the disk resolves it too, and a finding on either spelling counts.
///
/// A `write_outside` finding names the place the tool will write, absolute
/// and with its links followed, rather than the path as spelled, and says
/// what that place is as the disk resolves it: the question shows where the
/// file lands, and a session rule for that folder (`SessionRule::for_asked`)
/// is keyed by both, so a link inside an allowed folder that leads elsewhere
/// is a different folder, and one that leads into a system folder gets no
/// rule.
fn file_findings(
    access: Access,
    path: Option<&str>,
    paths: &Paths,
) -> (Vec<Finding<file::Rule>>, Option<String>) {
    let Some(path) = path else {
        return (
            vec![Finding {
                rule: file::Rule::Unreadable,
                reason: "the path could not be read".to_string(),
                target: None,
                instead: None,
            }],
            None,
        );
    };
    let mut findings = file::judge(access, path, paths).findings().to_vec();
    let spelled_on_disk = resolved_on_disk(paths, path);
    if let Some(resolved) = &spelled_on_disk {
        for found in file::judge(access, resolved, paths).findings() {
            match findings.iter_mut().find(|known| known.rule == found.rule) {
                // Where the write lands is what the disk says: a plain folder
                // whose link leads into a system one is a write there.
                Some(known) if found.rule == file::Rule::WriteOutside => {
                    known.reason.clone_from(&found.reason);
                }
                Some(_) => {}
                None => findings.push(found.clone()),
            }
        }
    }
    // A share that was not looked at is asked about, whatever the guard found
    // in its spelling.
    if findings.is_empty() && unasked_share(paths, &written_place(paths, path)) {
        findings.push(Finding {
            rule: file::Rule::NetworkShare,
            reason: "reaches a network share or a device".to_string(),
            target: Some(path.to_string()),
            instead: None,
        });
    }
    let place = tool_place(paths, path);
    for finding in &mut findings {
        if finding.rule == file::Rule::WriteOutside {
            finding.target = Some(place.display().to_string());
        }
    }
    (findings, spelled_on_disk)
}

/// What the guards find in a call whose tool declared what its arguments
/// hold (`CallScope::guarded`): each argument with the guard
/// for its kind. A path is judged as `read`'s or `write`'s is, on the disk
/// too, as the read or the write the tool said it makes; an address goes
/// to the URL guard; a command to the shell guard, for its findings; text
/// to the secrets guard, for a credential. A declared path, address or
/// command the call does not carry is `unreadable`, never safe; text it
/// does not carry is nothing to read. A call with no finding is not judged
/// (`None`), and is decided as its tool is.
pub(super) fn judge_declared(ctx: &CapabilityContext, args: &Value) -> Option<Judged> {
    let paths = guard_paths::guard_paths(ctx);
    let tool_paths = guard_paths::tool_guard_paths(ctx);
    let shell_kind = guard_paths::line_shell();
    let (mut url, mut file, mut shell, mut secrets) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for guarded in &ctx.call.guarded {
        let value = args.get(guarded.arg).and_then(Value::as_str);
        match (guarded.kind, value) {
            (GuardedKind::PathRead, path) => {
                file.extend(file_findings(Access::Read, path, &tool_paths).0);
            }
            (GuardedKind::PathWritten, path) => {
                file.extend(file_findings(Access::Write, path, &tool_paths).0);
            }
            (GuardedKind::Address, Some(address)) => url.extend(judge_address(address, &paths)),
            (GuardedKind::Address, None) => url.push(Finding {
                rule: url::Rule::Unreadable,
                reason: "the URL could not be read".to_string(),
                target: None,
                instead: None,
            }),
            (GuardedKind::Command, Some(command)) => {
                shell.extend(
                    judge_line(command, shell_kind, &paths)
                        .findings()
                        .iter()
                        .cloned(),
                );
            }
            (GuardedKind::Command, None) => shell.push(Finding {
                rule: Rule::Unreadable,
                reason: "the command could not be read".to_string(),
                target: None,
                instead: None,
            }),
            (GuardedKind::Text, Some(text)) => secrets.extend(secrets_found(text)),
            (GuardedKind::Text, None) => {}
        }
    }
    (!url.is_empty() || !file.is_empty() || !shell.is_empty() || !secrets.is_empty()).then_some(
        Judged::Args {
            url,
            file,
            shell,
            secrets,
        },
    )
}

/// Whether the file a `write` or `edit` names is one that holds credentials by
/// design: a `.env` file or one of its environments inside the workspace, where a project
/// keeps them, so a key in its text is no finding. It is judged by
/// the name as written and, when the disk resolves the path to another place,
/// by that name and place too: a link called `.env` that leads to `src/main.rs`
/// is no `.env`. Inside is a workspace folder, not the temporary folders the
/// file guard also lets a write reach.
fn is_credentials_file(path: Option<&str>, resolved: Option<&str>, paths: &Paths) -> bool {
    let Some(path) = path else { return false };
    let counts = |spelled: &str| {
        let given = Path::new(spelled);
        let absolute =
            capabilities_core::workspace_fs::normalize_absolute(&if given.is_absolute() {
                given.to_path_buf()
            } else {
                paths.cwd.join(given)
            });
        is_env_file(spelled)
            && paths
                .workspaces
                .iter()
                .any(|folder| absolute.starts_with(folder))
    };
    counts(path) && resolved.is_none_or(counts)
}

/// The segments a `.env` file name may carry after the dot: the environments a
/// project keeps its own credentials in. A whitelist, not `.env.*`:
/// `.env.example`, `.env.sample`, `.env.template` and `.env.dist` are committed
/// (they hold no key, and one that does is worth a question), and `.env.js` or
/// `.env.ts` is source.
const ENV_SEGMENTS: [&str; 10] = [
    "local",
    "development",
    "dev",
    "production",
    "prod",
    "staging",
    "stage",
    "test",
    "testing",
    "ci",
];

/// `.env`, optionally followed by segments of [`ENV_SEGMENTS`]
/// (`.env.local`, `.env.production.local`), by the last part of the path.
/// `.envrc` is not one: a tool runs it.
pub(super) fn is_env_file(path: &str) -> bool {
    let Some(name) = Path::new(path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
    else {
        return false;
    };
    let Some(rest) = name.strip_prefix(".env") else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('.')
            .is_some_and(|segments| segments.split('.').all(|part| ENV_SEGMENTS.contains(&part)))
}

/// What the secrets guard finds in the string argument `arg` of a `write` or
/// `edit` that asks (`asks_in_text`). The findings carry the guard's masked
/// target, never the secret. An argument that is no string is no text to put in
/// a file: the io tool refuses the call.
fn secrets_in(args: &Value, arg: &str) -> Vec<Finding<secrets::Rule>> {
    args.get(arg)
        .and_then(Value::as_str)
        .map(secrets_found)
        .unwrap_or_default()
}

/// The findings of the secrets guard in `text` that ask (`asks_in_text`): the
/// credentials, not the personal data.
pub(super) fn secrets_found(text: &str) -> Vec<Finding<secrets::Rule>> {
    secrets::find(text)
        .findings()
        .iter()
        .filter(|found| asks_in_text(found.rule))
        .cloned()
        .collect()
}

/// `path` as the disk resolves it: placed as the io tools place it
/// ([`written_place`]: relative to the folder they start from, `~` the home
/// folder, `.` and `..` applied), and the deepest part that exists with its
/// symlinks followed, the rest appended as written. `None` when that is the
/// path as written already, or it cannot be spelled as text.
fn resolved_on_disk(paths: &Paths, path: &str) -> Option<String> {
    let written = written_place(paths, path);
    let resolved = on_disk(paths, &written)?;
    (resolved != written).then(|| resolved.to_str().map(str::to_string))?
}
