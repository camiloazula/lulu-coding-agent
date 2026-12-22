//! What an approval asks about: the call's summary, its choices and what makes a command risky.

use capabilities_core::ToolIdentity;
use serde_json::Value;

use super::FACT_SEPARATOR;

/// One line summing up a call an approval asks about when it has no better
/// preview (§9.11): the path of a file tool, the skill a trust prompt names,
/// else the call's first argument. Values are quoted so the line reads as
/// the thing being allowed; a skill's trust prompt names the skill rather
/// than its hash.
#[must_use]
pub fn approval_summary(name: &str, args: &Value) -> String {
    match ToolIdentity::parse(name) {
        Some(identity) if identity.uses_path_arg() => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            format!("\"{path}\"")
        }
        Some(ToolIdentity::UseSkill) => {
            // Name the skill being trusted, not its hash: the generic object
            // summary below would take the alphabetically-first key
            // (`content_hash`), leaving the user approving blind.
            let skill = args.get("skill").and_then(Value::as_str).unwrap_or("");
            let root = args.get("root").and_then(Value::as_str).unwrap_or("");
            let dir = args.get("directory").and_then(Value::as_str).unwrap_or("");
            format!("{root} skill \"{skill}\" ({dir})")
        }
        _ => {
            if let Some(path) = args.get("path").and_then(Value::as_str) {
                return format!("\"{path}\"");
            }
            if let Value::Object(map) = args {
                if let Some((key, value)) = map.iter().next() {
                    let shown = match value {
                        Value::String(text) => {
                            let cut: String = text.chars().take(60).collect();
                            format!("\"{cut}\"")
                        }
                        other => other.to_string(),
                    };
                    return format!("{key}: {shown}");
                }
            }
            String::new()
        }
    }
}

/// An approval's first choice (§9.11): run this call.
pub const ALLOW_ONCE: &str = "Allow once";

/// The words around the rule of `Allow <rule> for this session` (§9.11),
/// for a frontend that styles the rule apart; [`allow_for_session`] joins
/// them.
pub const ALLOW_FOR_SESSION: [&str; 2] = ["Allow ", " for this session"];

/// An approval's last choice (§9.11): the call is denied and the turn stops,
/// so the user says why in their next message, which resumes it.
pub const DENY_AND_SAY_WHY: &str = "Deny, and tell Lulu why";

/// `Allow cargo test for this session`: allow every call the session rule
/// `rule` covers until the session ends.
#[must_use]
pub fn allow_for_session(rule: &str) -> String {
    let [before, after] = ALLOW_FOR_SESSION;
    format!("{before}{rule}{after}")
}

/// One row of what made a command risky, under the command (§9.11), the
/// same in every frontend: the reason, where the finding is about an
/// argument that argument, and where the guard knows a way out what to do
/// instead (`deletes your home directory · ~`, `throws away uncommitted
/// changes · instead, stash the changes first`).
#[must_use]
pub fn risk_row(finding: &model::RiskFinding) -> String {
    let mut row = finding.reason.clone();
    if let Some(target) = &finding.target {
        row.push_str(FACT_SEPARATOR);
        row.push_str(target);
    }
    if let Some(instead) = &finding.instead {
        row.push_str(FACT_SEPARATOR);
        row.push_str("instead, ");
        row.push_str(instead);
    }
    row
}

/// How the shell guard read a command (§9.11, under `why am I asked?`): one
/// row per line of the guard's own account, each program with what it was
/// read as, its arguments and where each lands, and what it found. The
/// command and the verdict are left out, since the card shows the command
/// and one row per finding already. Read against `workspace` as the folder
/// the line runs in, with the shell the session runs `bash` with. Empty when
/// the guard has nothing to say (an empty line).
#[must_use]
pub fn reading_rows(command: &str, workspace: &std::path::Path) -> Vec<String> {
    use milo_guards::shell::{explain, Shell};
    let shell = Shell::for_program(&capabilities_core::shell_program()).unwrap_or(Shell::Posix);
    let paths = capabilities_core::guard_paths::guard_paths_in(
        workspace,
        std::env::home_dir(),
        &[workspace.to_path_buf()],
        config::StorageDirs::lulu_home().root(),
        capabilities_core::guard_paths::machine_drive_mounts(),
    );
    explain(command, shell, &paths)
        .to_string()
        .lines()
        .filter(|row| !(row.starts_with("line (") || row.starts_with("verdict: ")))
        .map(str::to_string)
        .collect()
}
