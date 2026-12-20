//! Where this machine mounts the Windows drives: the one fact about the disk
//! the guards cannot read themselves.
//!
//! On WSL the Windows drives are folders of the Linux file system
//! (`/mnt/c/Users/me/.ssh/id_rsa`). Named as mounts, the guards place such a
//! path as the Windows path it is, so a key there is a key. A mount only ever
//! adds findings: the guards also judge a path as it is spelled.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Where WSL mounts the drives when `/etc/wsl.conf` says nothing.
const DEFAULT_MOUNT: &str = "/mnt";

/// The drive mounts of this machine: `/mnt` (or the root `/etc/wsl.conf`
/// names) on WSL, none anywhere else. Read once, from two files and with no
/// process: a file that cannot be read means no WSL, or the default root.
#[must_use]
pub fn machine_drive_mounts() -> &'static [PathBuf] {
    static MOUNTS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    MOUNTS.get_or_init(|| {
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let wsl_conf = std::fs::read_to_string("/etc/wsl.conf").ok();
        wsl_drive_mount(&release, wsl_conf.as_deref())
            .into_iter()
            .collect()
    })
}

/// The mount of the Windows drives when `kernel_release` is WSL's (both WSL1
/// and WSL2 name Microsoft in it), else `None`.
fn wsl_drive_mount(kernel_release: &str, wsl_conf: Option<&str>) -> Option<PathBuf> {
    if !kernel_release.to_ascii_lowercase().contains("microsoft") {
        return None;
    }
    Some(
        wsl_conf
            .and_then(automount_root)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_MOUNT)),
    )
}

/// The `root` the `[automount]` section of a `wsl.conf` names: the first one,
/// when it is an absolute path. `enabled = false` is not read: a drive can
/// still be mounted by hand under that root, and a mount named that holds
/// nothing adds no finding.
fn automount_root(wsl_conf: &str) -> Option<PathBuf> {
    let mut in_automount = false;
    for line in wsl_conf.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            in_automount = section.trim().eq_ignore_ascii_case("automount");
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if in_automount && key.trim().eq_ignore_ascii_case("root") {
            let value = unquoted(value.trim());
            return value.starts_with('/').then(|| PathBuf::from(value));
        }
    }
    None
}

/// `value` without one pair of surrounding quotes.
fn unquoted(value: &str) -> &str {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(release: &str, wsl_conf: Option<&str>) -> Option<PathBuf> {
        wsl_drive_mount(release, wsl_conf)
    }

    #[test]
    fn both_wsl_kernels_mount_under_mnt() {
        let default = Some(PathBuf::from("/mnt"));
        assert_eq!(mount("4.4.0-19041-Microsoft", None), default);
        assert_eq!(mount("5.15.167.4-microsoft-standard-WSL2\n", None), default);
    }

    #[test]
    fn another_kernel_has_no_mount() {
        assert_eq!(mount("6.8.0-49-generic", None), None);
        assert_eq!(mount("", None), None);
        // A conf file alone does not make a machine WSL.
        assert_eq!(
            mount("6.8.0-49-generic", Some("[automount]\nroot=/w")),
            None
        );
    }

    #[test]
    fn wsl_conf_names_the_root() {
        let release = "5.15.0-microsoft-standard-WSL2";
        let wsl_conf = "[boot]\nsystemd=true\n\n[Automount]\n  # where\n  Root = /windir/\n";
        assert_eq!(
            mount(release, Some(wsl_conf)),
            Some(PathBuf::from("/windir"))
        );
        let quoted = "[automount]\nroot = \"/drives\"\n";
        assert_eq!(mount(release, Some(quoted)), Some(PathBuf::from("/drives")));
        let disabled = "[automount]\nenabled = false\nroot = /d\n";
        assert_eq!(mount(release, Some(disabled)), Some(PathBuf::from("/d")));
    }

    #[test]
    fn a_root_that_is_not_the_automount_one_falls_back_to_mnt() {
        let release = "5.15.0-microsoft-standard-WSL2";
        for wsl_conf in [
            "[boot]\nroot = /elsewhere\n[automount]\noptions = metadata\n",
            "[automount]\n# root = /commented\n",
            "[automount]\nroot = windir\n",
            "[automount]\nroot =\n",
            "",
        ] {
            assert_eq!(
                mount(release, Some(wsl_conf)),
                Some(PathBuf::from("/mnt")),
                "{wsl_conf:?}"
            );
        }
    }
}
