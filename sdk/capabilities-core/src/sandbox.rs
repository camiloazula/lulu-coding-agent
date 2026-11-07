//! The OS sandbox's settings and words, shared by the io capability, which
//! applies the sandbox (`capability_io::sandbox`, the `nono` crate), and the
//! SDK's `/sandbox` command, which sets them: one place for the keys, the
//! defaults and what `/status` and the command say
//! (`docs/design/sandbox.md`).

use std::path::PathBuf;

/// Whether this platform runs commands in a sandbox at all. Windows does not
/// (nono has no backend there), so the sandbox's settings change nothing and
/// are not listed.
pub const PLATFORM_HAS_SANDBOX: bool = cfg!(unix);

/// The kernel mechanism this platform's sandbox uses, for the words of a
/// frontend that does not ask the kernel (`/sandbox`).
#[must_use]
pub const fn mechanism() -> &'static str {
    if cfg!(target_os = "macos") {
        "Seatbelt"
    } else if cfg!(unix) {
        "Landlock"
    } else {
        "none"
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

/// The sandbox's settings as Settings › Capabilities lists them under io.
/// Empty on Windows, which has no sandbox.
#[cfg(unix)]
pub const SETTINGS: &[crate::CapabilitySetting] = &[
    crate::CapabilitySetting::boolean(SANDBOX, "Sandbox", true),
    crate::CapabilitySetting::boolean(NETWORK, "Network", true),
    crate::CapabilitySetting::boolean(SECRETS, "Hide credentials", true),
    crate::CapabilitySetting::boolean(PROCESSES, "Signal other processes", true),
    crate::CapabilitySetting::text(WRITABLE, "Also writable", "", false),
];
#[cfg(not(unix))]
pub const SETTINGS: &[crate::CapabilitySetting] = &[];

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
