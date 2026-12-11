//! The OS sandbox's settings and words, shared by the io capability, which
//! applies the sandbox (`capability_io::sandbox`, the `nono` crate), and the
//! SDK's `/sandbox` command, which sets them: one place for the keys, the
//! defaults and what `/status` and the command say
//! (`docs/design/sandbox.md`).

// The no-sandbox path is for the gate's tests (`just no-sandbox`, a debug
// build), never a program someone installs.
#[cfg(all(lulu_no_sandbox, not(debug_assertions)))]
compile_error!(
    "`--cfg lulu_no_sandbox` builds lulu without its OS sandbox: it is for `just no-sandbox`, \
     never a release build"
);

use std::path::PathBuf;

/// Whether this platform runs commands in a sandbox at all. Windows does not
/// (nono has no backend there), so the sandbox's settings change nothing and
/// are not listed. `--cfg lulu_no_sandbox` builds this platform's path on a
/// Mac or Linux, so the gate compiles and tests it (`just no-sandbox`).
pub const PLATFORM_HAS_SANDBOX: bool = cfg!(all(unix, not(lulu_no_sandbox)));

/// The kernel mechanism this platform's sandbox uses, for the words of a
/// frontend that does not ask the kernel (`/sandbox`).
#[must_use]
pub const fn mechanism() -> &'static str {
    if !PLATFORM_HAS_SANDBOX {
        "none"
    } else if cfg!(target_os = "macos") {
        "Seatbelt"
    } else {
        "Landlock"
    }
}

/// Where this platform stands: [`Support::Available`] with its mechanism
/// on macOS and Linux, [`Support::Unavailable`] on Windows. The io capability
/// asks the kernel itself (a Linux without Landlock is unavailable too).
#[must_use]
pub fn platform_support() -> Support {
    if PLATFORM_HAS_SANDBOX {
        Support::Available {
            mechanism: mechanism(),
        }
    } else {
        Support::Unavailable {
            reason: Support::WINDOWS.to_string(),
        }
    }
}

/// The sandbox's settings, the io capability's (`capabilities.io-local.configurations`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The master switch (`sandbox`).
    pub enabled: bool,
    /// Whether a command may use the network (`sandbox_network`).
    pub network: bool,
    /// Whether credentials are kept from a command (`sandbox_secrets`).
    pub secrets: bool,
    /// Whether a command may signal processes outside its sandbox: `kill` of
    /// a dev server started earlier (`sandbox_processes`). Off, it may signal
    /// only its own. Listing them (`pgrep`) is not limited on macOS.
    pub processes: bool,
    /// More folders a command may write (`sandbox_writable`).
    pub writable: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            network: true,
            secrets: true,
            processes: true,
            writable: Vec::new(),
        }
    }
}

/// The io capability's name, under which its settings are saved
/// (`capabilities.io-local.configurations`).
pub const CAPABILITY: &str = "io-local";

/// The setting keys, one per switch nono's sandbox has here.
pub const SANDBOX: &str = "sandbox";
pub const NETWORK: &str = "sandbox_network";
pub const SECRETS: &str = "sandbox_secrets";
pub const PROCESSES: &str = "sandbox_processes";
pub const WRITABLE: &str = "sandbox_writable";

/// Credentials under the home folder a command may not read when
/// `sandbox_secrets` is on (`docs/design/sandbox.md`, "Credentials"): keys,
/// tokens and cloud logins. Not `~/.docker` as a whole (its socket lives
/// there), only its config; not `~/.npmrc`, which holds settings every
/// `npm install` reads (a token kept there stays readable).
pub const HIDDEN_IN_HOME: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".config/gcloud",
    ".gcloud",
    ".kube",
    ".docker/config.json",
    ".git-credentials",
    ".netrc",
    ".config/gh",
    ".config/hub",
    ".config/op",
    ".config/rclone",
    ".cargo/credentials.toml",
    ".cargo/credentials",
    ".pypirc",
    ".gem/credentials",
    ".pgpass",
    ".s3cfg",
    ".claude/.credentials.json",
    ".codex/auth.json",
    ".vault-token",
    ".terraform.d/credentials.tfrc.json",
    ".password-store",
    ".local/share/keyrings",
    #[cfg(target_os = "macos")]
    "Library/Keychains",
];

/// Whether a command in the sandbox could not read `place` (a real path, links
/// resolved) as the sandbox is set up: it lies under `/proc`, `/sys` or `/dev`
/// (what the kernel serves about this process and the machine, which the
/// workspace does not hold), under the Lulu home (as many spellings of it as
/// `lulu_homes` gives), or has a [`HIDDEN_IN_HOME`]
/// entry as consecutive folders of its path, wherever the home is (a
/// workspace rooted at `$HOME`, or at `/`, holds `.ssh` and `.aws`; so does a
/// home the tool was started with and an account's own). A conservative
/// answer: a file named like a credential folder out of any home is counted
/// too. Used to leave such a file to the sandboxed shell, which refuses it,
/// instead of serving it in-process.
#[must_use]
pub fn hides(place: &std::path::Path, lulu_homes: &[&std::path::Path]) -> bool {
    use std::path::Component;
    if ["/proc", "/sys", "/dev"]
        .iter()
        .any(|folder| place.starts_with(folder))
        || lulu_homes.iter().any(|home| place.starts_with(home))
    {
        return true;
    }
    let parts: Vec<String> = place
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    HIDDEN_IN_HOME.iter().any(|hidden| {
        let wanted: Vec<String> = hidden.split('/').map(str::to_ascii_lowercase).collect();
        parts.windows(wanted.len()).any(|window| window == wanted)
    })
}

/// How long a `bash` call stays on a command, in seconds, before the command
/// carries on as the session's job: the setting beside the sandbox's, since
/// it is the io capability's too (`docs/design/tool-metadata.md`, "Jobs").
pub const FOREGROUND_SECS: &str = "bash_foreground_secs";

/// The foreground budget a session has until the setting says another.
pub const DEFAULT_FOREGROUND_SECS: u64 = 60;

/// The longest foreground budget the setting accepts: five minutes, half the
/// hard limit a command that cannot become a job is killed at (ten minutes).
/// A budget at the hard limit would leave no command able to become a job.
pub const MAX_FOREGROUND_SECS: u64 = 300;

const FOREGROUND_SETTING: crate::CapabilitySetting = crate::CapabilitySetting::positive_integer(
    FOREGROUND_SECS,
    "Foreground seconds",
    DEFAULT_FOREGROUND_SECS,
)
.with_max(MAX_FOREGROUND_SECS);

/// The io capability's settings as Settings › Capabilities lists them: the
/// sandbox's, which Windows has none of, and the foreground budget.
#[cfg(all(unix, not(lulu_no_sandbox)))]
pub const SETTINGS: &[crate::CapabilitySetting] = &[
    crate::CapabilitySetting::boolean(SANDBOX, "Sandbox", true),
    crate::CapabilitySetting::boolean(NETWORK, "Network", true),
    crate::CapabilitySetting::boolean(SECRETS, "Hide credentials", true),
    crate::CapabilitySetting::boolean(PROCESSES, "Signal other processes", true),
    crate::CapabilitySetting::text(WRITABLE, "Also writable", "", false),
    FOREGROUND_SETTING,
];
#[cfg(any(not(unix), lulu_no_sandbox))]
pub const SETTINGS: &[crate::CapabilitySetting] = &[FOREGROUND_SETTING];

/// What a sandbox setting does, in a sentence a settings page shows under its
/// label (`docs/design/sandbox.md`, "Settings"). Empty for a key that is not
/// one of the five sandbox keys.
#[must_use]
pub fn description(key: &str) -> &'static str {
    match key {
        SANDBOX => "Off runs commands, and the programs plugins run, without a sandbox.",
        NETWORK => {
            "Off blocks every connection a command makes: no network, no DNS, no listening socket."
        }
        SECRETS => "On keeps the credential files (SSH keys, cloud logins, tokens) from a command.",
        PROCESSES => {
            "On lets a command signal processes started earlier (kill a dev server); off limits it to its own."
        }
        WRITABLE => {
            "More folders a command may write: absolute paths, one per line (~/ is the home folder)."
        }
        _ => "",
    }
}

impl Settings {
    /// The settings `cfg` holds. A key it does not hold has its default; a
    /// value it cannot read as on or off (`maybe`, `2`) is the restrictive
    /// one, never the open one: the sandbox on, credentials hidden, the
    /// network and signals to other processes off.
    #[must_use]
    pub fn from_config(cfg: &config::Config) -> Self {
        let defaults = Self::default();
        let flag = |key: &str, default: bool, restrictive: bool| {
            cfg.capability_config_value(CAPABILITY, key)
                .map_or(default, |value| switch(value).unwrap_or(restrictive))
        };
        let writable = match cfg.capability_config_value(CAPABILITY, WRITABLE) {
            Some(serde_json::Value::Array(entries)) => {
                let lines: Vec<&str> = entries
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect();
                parse_writable(&lines.join("\n"))
            }
            Some(serde_json::Value::String(text)) => parse_writable(text),
            _ => Vec::new(),
        };
        Self {
            enabled: flag(SANDBOX, defaults.enabled, true),
            network: flag(NETWORK, defaults.network, false),
            secrets: flag(SECRETS, defaults.secrets, true),
            processes: flag(PROCESSES, defaults.processes, false),
            writable,
        }
    }

    /// The `sandbox_writable` entries the sandbox leaves out, each with why:
    /// a relative path, a folder that is not there, or one that would make the
    /// sandbox protect nothing (the disk's root, the home folder or a folder
    /// that holds it, a folder that holds the Lulu home).
    #[must_use]
    pub fn skipped_writable(&self) -> Vec<String> {
        let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
        let lulu_home = config::StorageDirs::lulu_home().root().canonicalize().ok();
        self.writable
            .iter()
            .filter_map(|path| skip_reason(path, home.as_deref(), lulu_home.as_deref()))
            .collect()
    }

    /// The `sandbox_writable` entries the sandbox grants: the others are
    /// [`Self::skipped_writable`].
    #[must_use]
    pub fn usable_writable(&self) -> Vec<PathBuf> {
        let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
        let lulu_home = config::StorageDirs::lulu_home().root().canonicalize().ok();
        self.writable
            .iter()
            .filter(|path| skip_reason(path, home.as_deref(), lulu_home.as_deref()).is_none())
            .filter_map(|path| path.canonicalize().ok())
            .collect()
    }

    /// The `/status` words: `on (Seatbelt) · network on · credentials hidden ·
    /// signals any process`, `off`, or why it cannot be on here.
    /// `signals_scoped` says whether the kernel can keep signals in the
    /// sandbox (Landlock 6 on Linux): where it cannot, `off` signals any
    /// process all the same, and the words say so.
    #[must_use]
    pub fn status_words(&self, support: &Support, signals_scoped: bool) -> String {
        if !self.enabled {
            return "off".to_string();
        }
        let mechanism = match support {
            Support::Unavailable { reason } => return reason.clone(),
            Support::Available { mechanism } => mechanism,
        };
        let mut words = vec![
            format!("on ({mechanism})"),
            format!("network {}", if self.network { "on" } else { "off" }),
            format!(
                "credentials {}",
                if self.secrets { "hidden" } else { "readable" }
            ),
            match (self.processes, signals_scoped) {
                (true, _) => "signals any process".to_string(),
                (false, true) => "signals own processes only".to_string(),
                (false, false) => {
                    "signals any process (this kernel cannot keep them in the sandbox)".to_string()
                }
            },
        ];
        let extra = self.usable_writable().len();
        if extra > 0 {
            let folders = if extra == 1 { "folder" } else { "folders" };
            words.push(format!("also writable: {extra} {folders}"));
        }
        words.join(" · ")
    }
}

impl Settings {
    /// The `/status` and Security words for a sandbox that is on but runs no
    /// command: `on (Seatbelt), but commands cannot run: {words}`. Where the
    /// kernel has no sandbox ([`Support::Unavailable`]) there is no mechanism
    /// to show: `on, but commands cannot run: {words}`.
    #[must_use]
    pub fn blocked_words(support: &Support, words: &str) -> String {
        match support {
            Support::Available { mechanism } => {
                format!("on ({mechanism}), but commands cannot run: {words}")
            }
            Support::Unavailable { .. } => format!("on, but commands cannot run: {words}"),
        }
    }
}

/// Why a `sandbox_writable` entry is left out, or `None` to grant it.
fn skip_reason(
    path: &std::path::Path,
    home: Option<&std::path::Path>,
    lulu_home: Option<&std::path::Path>,
) -> Option<String> {
    if !path.is_absolute() {
        return Some(format!("{} is not an absolute path", path.display()));
    }
    let Ok(place) = path.canonicalize() else {
        return Some(format!("{} is not a folder", path.display()));
    };
    if !place.is_dir() {
        return Some(format!("{} is not a folder", path.display()));
    }
    let holds =
        |inner: Option<&std::path::Path>| inner.is_some_and(|inner| inner.starts_with(&place));
    if place.parent().is_none() || holds(home) || holds(lulu_home) {
        return Some(format!(
            "{} holds your home folder or lulu's, and a sandbox that may write it protects nothing",
            path.display()
        ));
    }
    None
}

/// A switch's value as Settings shows it: `true` and `false` in any case,
/// and the words a person writes for them (`yes`, `no`, `on`, `off`, `1`,
/// `0`). `None` for anything else.
fn switch(value: &serde_json::Value) -> Option<bool> {
    match value {
        serde_json::Value::Bool(on) => Some(*on),
        serde_json::Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        serde_json::Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// `sandbox_writable` as folders: one per line or comma-separated, blanks
/// dropped, `~/` read as the home folder.
#[must_use]
pub fn parse_writable(text: &str) -> Vec<PathBuf> {
    let home = std::env::home_dir();
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| match (entry.strip_prefix("~/"), &home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(entry),
        })
        .collect()
}

/// Whether this platform has the sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Support {
    /// It can be applied; `mechanism` is the kernel's (`Seatbelt`, `Landlock`).
    Available { mechanism: &'static str },
    /// It cannot, and why (`unavailable on Windows`, or what the kernel lacks).
    Unavailable { reason: String },
}

impl Support {
    /// The words a frontend shows for a platform without the sandbox.
    pub const WINDOWS: &'static str = "unavailable on Windows";

    #[must_use]
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }
}

/// What the kernel this process runs on allows, as the io capability found
/// it (it asks nono): recorded at its `configure`, read by the SDK's
/// `/sandbox`, which cannot ask the kernel itself. A process-wide fact, not a
/// session's.
static KERNEL: std::sync::OnceLock<(Support, bool)> = std::sync::OnceLock::new();

/// Record what the kernel allows: its support and whether it keeps signals in
/// the sandbox. The first record stands.
pub fn record_kernel(support: Support, signals_scoped: bool) {
    let _ = KERNEL.set((support, signals_scoped));
}

/// What the kernel allows, as recorded; this build's platform before the io
/// capability has looked.
#[must_use]
pub fn kernel() -> (Support, bool) {
    KERNEL
        .get()
        .cloned()
        .unwrap_or_else(|| (platform_support(), true))
}

/// Why the sandbox cannot be applied to commands, in the three voices that
/// read it (`docs/design/sandbox.md`, "When it cannot be applied"): the model
/// reads [`Self::brief`] and [`Self::why`], which name no command and no
/// setting to change (`summary` and `error` of a tool result are both
/// model-visible), and the person also reads [`Self::fix`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// A few words, with no path and no command: the model's summary.
    pub brief: String,
    /// The whole reason, naming the path where there is one. Model-safe.
    pub why: String,
    /// What the person does about it; may name a command or a setting. Never
    /// shown to the model.
    pub fix: Option<String>,
}

impl Refusal {
    /// A reason that is free text (the kernel's, the launcher's): the brief is
    /// the reason, and there is no fix to give.
    #[must_use]
    pub fn said(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            brief: text.clone(),
            why: text,
            fix: None,
        }
    }
}

/// The reason then the fix, as a line only a person reads (`/status`, the
/// session's opening notice): `{why}. {fix}`, or the reason alone. Never in
/// what the model can read: a tool result, or a plugin server's start error,
/// which `mcp_list_servers` reports, carries [`Refusal::why`] alone.
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.fix {
            Some(fix) => write!(f, "{}. {fix}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

/// How a frontend asks whether commands could run in a workspace, without
/// running one: the io capability's own check (`capability_io::sandbox`).
pub type BlockedCheck = fn(&[PathBuf], &Settings) -> Option<Refusal>;

static BLOCKED_CHECK: std::sync::OnceLock<BlockedCheck> = std::sync::OnceLock::new();

/// Record the io capability's check, called by `capability_io::sandbox::enter`.
/// The first record stands.
pub fn record_blocked_check(check: BlockedCheck) {
    let _ = BLOCKED_CHECK.set(check);
}

/// Why commands could not run in a workspace of `sources` under `settings`
/// now, or `None` when they can: the SDK's frontends cannot ask the io
/// capability, so they ask through the check it recorded. `None` while none is
/// recorded (a program that did not call `enter`).
#[must_use]
pub fn blocked(sources: &[PathBuf], settings: &Settings) -> Option<Refusal> {
    BLOCKED_CHECK
        .get()
        .and_then(|check| check(sources, settings))
}

/// The rules of the shell guard whose finding's target is a path the line
/// writes or removes: what an approval of that line lets the sandbox grant.
pub const GRANTING_RULES: &[&str] = &["overwrite", "delete", "permissions"];

/// Paths an approval granted to one `bash` call, by call id, kept with the
/// session (`SessionState`) until the io capability takes them for that
/// call's plan (`docs/design/sandbox.md`, "An approval widens the sandbox").
#[derive(Default)]
pub struct Grants(std::sync::Mutex<std::collections::HashMap<String, (String, Vec<PathBuf>)>>);

const GRANTS_OWNER: &str = "sandbox";
const GRANTS_KEY: &str = "grants";

/// The paths `risks` name that an approval lets the call write, as the
/// command's shell reads them: `~` is the home folder and a relative path
/// starts at `cwd`. Only the targets of [`GRANTING_RULES`].
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn approved_paths(
    risks: &[model::RiskFinding],
    cwd: &std::path::Path,
    home: Option<&std::path::Path>,
) -> Vec<PathBuf> {
    risks
        .iter()
        .filter(|risk| GRANTING_RULES.contains(&risk.rule.as_str()))
        .filter_map(|risk| risk.target.as_deref())
        .filter_map(|target| {
            // A quoted `'~/x'` is the shell's literal `~`, not the home.
            let quoted = target.starts_with('\'') || target.starts_with('"');
            let target = target.trim_matches(|c| c == '\'' || c == '"');
            if target.is_empty() {
                return None;
            }
            let path = match (target.strip_prefix("~/"), home) {
                (Some(rest), Some(home)) if !quoted => home.join(rest),
                _ if target == "~" && !quoted => home.map(PathBuf::from)?,
                _ => cwd.join(target),
            };
            path.is_absolute().then_some(path)
        })
        .collect()
}

/// Record that the user allowed call `call_id`, the line `command`, which
/// writes `paths`.
pub fn grant(ctx: &crate::CapabilityContext, call_id: &str, command: &str, paths: Vec<PathBuf>) {
    if paths.is_empty() || call_id.is_empty() {
        return;
    }
    let grants = ctx
        .session_state
        .get_or_insert_with(GRANTS_OWNER, GRANTS_KEY, Grants::default);
    grants
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(call_id.to_string(), (command.to_string(), paths));
}

/// The paths granted to the call running in `ctx` for the line `command`,
/// taken: a grant is for one run, and every grant the session holds goes with
/// it, so none waits for a later call that reuses an id (a local server's
/// ids repeat) or a sandbox turned back on. A grant for another line is none.
#[must_use]
pub fn take_grants(ctx: &crate::CapabilityContext, command: &str) -> Vec<PathBuf> {
    ctx.session_state
        .get::<Grants>(GRANTS_OWNER, GRANTS_KEY)
        .and_then(|grants| {
            let mut all = grants
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mine = all.remove(ctx.tool_call_id.as_ref());
            all.clear();
            mine
        })
        .filter(|(granted_for, _)| granted_for == command)
        .map(|(_, paths)| paths)
        .unwrap_or_default()
}

/// The foreground budget `cfg` holds, in seconds: the setting's value when it
/// is a whole number from 1 to [`MAX_FOREGROUND_SECS`] (a number or its text),
/// else [`DEFAULT_FOREGROUND_SECS`].
#[must_use]
pub fn foreground_secs(cfg: &config::Config) -> u64 {
    let value = cfg.capability_config_value(CAPABILITY, FOREGROUND_SECS);
    let secs = match value {
        Some(serde_json::Value::Number(number)) => number.as_u64(),
        Some(serde_json::Value::String(text)) => text.trim().parse().ok(),
        _ => None,
    };
    secs.filter(|secs| (1..=MAX_FOREGROUND_SECS).contains(secs))
        .unwrap_or(DEFAULT_FOREGROUND_SECS)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn every_sandbox_key_has_a_description_and_the_foreground_budget_none() {
        for key in [SANDBOX, NETWORK, SECRETS, PROCESSES, WRITABLE] {
            assert!(description(key).ends_with('.'), "{key}");
        }
        assert_eq!(description(FOREGROUND_SECS), "");
        assert_eq!(description("nope"), "");
    }

    #[test]
    fn what_the_sandbox_hides_is_found_wherever_the_home_is() {
        use std::path::Path;
        for hidden in [
            "/home/ana/.ssh/id_ed25519",
            "/Users/ana/.aws/credentials",
            "/Users/ana/.config/gcloud/credentials.db",
            "/Users/ana/.docker/config.json",
            "/Users/ana/.SSH/id_rsa",
            "/proc/self/environ",
            "/sys/kernel/notes",
            "/dev/stdin",
            "/work/lulu/.lulu/sessions/a.json",
        ] {
            assert!(
                hides(Path::new(hidden), &[Path::new("/work/lulu/.lulu")]),
                "{hidden}"
            );
        }
        // A Lulu home spelled either way.
        assert!(hides(
            Path::new("/data/home/.lulu/keys"),
            &[Path::new("/home/.lulu"), Path::new("/data/home/.lulu")]
        ));
        for seen in [
            "/work/app/src/main.rs",
            "/Users/ana/.config/starship.toml",
            "/Users/ana/.docker/daemon.json",
            "/Users/ana/projects/ssh/notes.md",
            "/Users/ana/.sshd/notes.md",
            "/devices/list.txt",
        ] {
            assert!(!hides(Path::new(seen), &[]), "{seen}");
        }
    }

    fn with(key: &str, value: serde_json::Value) -> Settings {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_value(CAPABILITY, key, value);
        Settings::from_config(&cfg)
    }

    #[test]
    fn a_switch_reads_as_the_page_shows_it_and_an_unreadable_one_closes() {
        use serde_json::json;
        for (value, on) in [
            (json!(false), false),
            (json!("False"), false),
            (json!("no"), false),
            (json!("off"), false),
            (json!(0), false),
            (json!("TRUE"), true),
            (json!("yes"), true),
        ] {
            assert_eq!(with(NETWORK, value.clone()).network, on, "{value}");
        }
        // A word that is no switch: the restrictive side, never the open one.
        assert!(!with(NETWORK, json!("maybe")).network);
        assert!(!with(PROCESSES, json!(2)).processes);
        assert!(with(SANDBOX, json!("perhaps")).enabled);
        assert!(with(SECRETS, json!([])).secrets);
    }

    #[test]
    fn the_writable_folders_may_be_a_list_or_lines() {
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        std::fs::create_dir(&a).unwrap();
        let listed = with(WRITABLE, json!([a.to_str().unwrap(), "/gone"]));
        assert_eq!(listed.writable, vec![a.clone(), PathBuf::from("/gone")]);
        assert_eq!(listed.usable_writable(), vec![a.canonicalize().unwrap()]);
        assert_eq!(listed.skipped_writable(), ["/gone is not a folder"]);
    }

    #[test]
    fn a_writable_folder_that_holds_the_home_protects_nothing_and_is_left_out() {
        let settings = Settings {
            writable: [Some(PathBuf::from("/")), std::env::home_dir()]
                .into_iter()
                .flatten()
                .collect(),
            ..Settings::default()
        };
        assert!(settings.usable_writable().is_empty());
        let skipped = settings.skipped_writable();
        assert_eq!(skipped.len(), settings.writable.len(), "{skipped:?}");
        assert!(
            skipped.iter().all(|why| why.contains("protects nothing")),
            "{skipped:?}"
        );
    }

    #[test]
    fn off_is_said_before_why_the_kernel_could_not_apply_it() {
        let off = Settings {
            enabled: false,
            ..Settings::default()
        };
        let unavailable = Support::Unavailable {
            reason: "no Landlock in this kernel".to_string(),
        };
        assert_eq!(off.status_words(&unavailable, true), "off");
        assert_eq!(
            Settings::default().status_words(&unavailable, true),
            "no Landlock in this kernel"
        );
        let landlock = Support::Available {
            mechanism: "Landlock",
        };
        let isolated = Settings {
            processes: false,
            ..Settings::default()
        };
        assert!(isolated
            .status_words(&landlock, false)
            .contains("signals any process (this kernel cannot keep them in the sandbox)"));
    }

    #[test]
    fn a_blocked_sandbox_says_why_with_or_without_a_mechanism() {
        let seatbelt = Support::Available {
            mechanism: "Seatbelt",
        };
        assert_eq!(
            Settings::blocked_words(&seatbelt, "it is blocked"),
            "on (Seatbelt), but commands cannot run: it is blocked"
        );
        let none = Support::Unavailable {
            reason: "unavailable on Windows".to_string(),
        };
        assert_eq!(
            Settings::blocked_words(&none, "it is blocked"),
            "on, but commands cannot run: it is blocked"
        );
    }

    #[test]
    fn a_refusal_reads_as_its_reason_then_its_fix() {
        let said = Refusal::said("no Landlock in this kernel");
        assert_eq!(said.brief, said.why);
        assert_eq!(said.to_string(), "no Landlock in this kernel");
        let fixed = Refusal {
            brief: "a few words".to_string(),
            why: "the whole reason".to_string(),
            fix: Some("Do this.".to_string()),
        };
        assert_eq!(fixed.to_string(), "the whole reason. Do this.");
    }

    #[test]
    fn nothing_is_blocked_until_a_check_is_recorded() {
        // This libtest binary never calls `enter`, so none is recorded.
        assert_eq!(blocked(&[], &Settings::default()), None);
    }
}

#[cfg(test)]
mod grant_tests {
    use super::*;

    fn risk(rule: &str, target: Option<&str>) -> model::RiskFinding {
        model::RiskFinding {
            rule: rule.to_string(),
            reason: "writes beyond the workspace".to_string(),
            target: target.map(str::to_string),
            instead: None,
        }
    }

    #[test]
    fn only_a_write_or_a_delete_names_a_path_to_grant() {
        let home = PathBuf::from("/home/me");
        let cwd = PathBuf::from("/work/project");
        let paths = approved_paths(
            &[
                risk("overwrite", Some("~/out/report.txt")),
                risk("delete", Some("'../build'")),
                risk("read_secret", Some("~/.ssh/id_rsa")),
                risk("elevated", None),
                risk("overwrite", Some("~")),
                risk("overwrite", Some("'~/quoted'")),
            ],
            &cwd,
            Some(&home),
        );
        assert_eq!(
            paths,
            vec![
                home.join("out/report.txt"),
                cwd.join("../build"),
                home.clone(),
                cwd.join("~/quoted")
            ]
        );
    }

    #[test]
    fn a_grant_is_for_its_call_and_its_line_once() {
        let mut ctx = crate::CapabilityContext::detached();
        grant(&ctx, "call-1", "cp a /tmp/a", vec![PathBuf::from("/tmp/a")]);
        ctx.tool_call_id = std::sync::Arc::from("call-1");
        assert!(take_grants(&ctx, "cp b /tmp/a").is_empty(), "another line");
        grant(&ctx, "call-1", "cp a /tmp/a", vec![PathBuf::from("/tmp/a")]);
        assert_eq!(
            take_grants(&ctx, "cp a /tmp/a"),
            vec![PathBuf::from("/tmp/a")]
        );
        assert!(take_grants(&ctx, "cp a /tmp/a").is_empty(), "taken once");
        // Any other call's grant goes with the first take: none waits.
        grant(&ctx, "call-2", "x", vec![PathBuf::from("/tmp/b")]);
        ctx.tool_call_id = std::sync::Arc::from("call-3");
        assert!(take_grants(&ctx, "y").is_empty());
        ctx.tool_call_id = std::sync::Arc::from("call-2");
        assert!(
            take_grants(&ctx, "x").is_empty(),
            "cleared by the other take"
        );
    }
    #[test]
    fn the_foreground_budget_is_a_whole_number_of_seconds_in_range() {
        let mut cfg = config::Config::default();
        assert_eq!(foreground_secs(&cfg), DEFAULT_FOREGROUND_SECS);
        for (value, expected) in [
            (serde_json::json!(90), 90),
            (serde_json::json!("30"), 30),
            (serde_json::json!(" 45 "), 45),
            (serde_json::json!(300), 300),
            // Out of range (the hard limit is 600: no budget reaches it),
            // not a number, or no number at all: the default.
            (serde_json::json!(0), DEFAULT_FOREGROUND_SECS),
            (serde_json::json!(301), DEFAULT_FOREGROUND_SECS),
            (serde_json::json!(600), DEFAULT_FOREGROUND_SECS),
            (serde_json::json!(-5), DEFAULT_FOREGROUND_SECS),
            (serde_json::json!("soon"), DEFAULT_FOREGROUND_SECS),
            (serde_json::json!(true), DEFAULT_FOREGROUND_SECS),
        ] {
            cfg.set_capability_config_value(CAPABILITY, FOREGROUND_SECS, value.clone());
            assert_eq!(foreground_secs(&cfg), expected, "{value}");
        }
    }
}
