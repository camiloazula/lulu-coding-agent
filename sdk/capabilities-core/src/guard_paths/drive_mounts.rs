//! Where this machine mounts the Windows drives, found once and without a
//! process.
//!
//! On Windows the lines are Git Bash's, which names drive `C:` as `/c`
//! ([`GIT_BASH_MOUNTS`]): unnamed, a key spelled `/c/Users/me/.ssh/id_rsa`
//! would be no key.
//!
//! On WSL the Windows drives are folders of the Linux file system
//! (`/mnt/c/Users/me/.ssh/id_rsa`). Named as mounts, the guards place such a
//! path as the Windows path it is, so a key there is a key. A mount only ever
//! adds findings: the guards also judge a path as it is spelled. So this
//! errs toward naming too many: `/mnt` always, and every `root` any
//! `[automount]` section of `/etc/wsl.conf` sets.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where WSL mounts the drives unless `/etc/wsl.conf` says otherwise, and
/// always named: a conf file that cannot be read or understood must not leave
/// the default unnamed.
const DEFAULT_MOUNT: &str = "/mnt";

/// Where Git Bash mounts the drives, its own way and Cygwin's two.
pub const GIT_BASH_MOUNTS: [&str; 3] = ["/", "/cygdrive", "/proc/cygdrive"];

/// How Windows reads a path a `bash` line names, before anything looks for it
/// on the disk.
#[derive(Debug, PartialEq, Eq)]
pub enum BashPathOnWindows {
    /// From the root of a drive, in Windows' spelling.
    Drive(String),
    /// From the folder the line is in.
    Relative,
    /// A spelling whose place cannot be told from the text: a folder of Git
    /// for Windows (`/tmp`, `/usr`), a share or a device, a path of another
    /// drive's current folder (`D:x`), a stream, or a `..` above a drive.
    Unplaced,
}

/// How Windows reads `written`, a path of a Git Bash line.
#[must_use]
pub fn bash_path_on_windows(written: &str) -> BashPathOnWindows {
    let drive = windows_drive_spelling(written).or_else(|| {
        let bytes = written.as_bytes();
        (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
        .then(|| written.to_string())
    });
    match drive {
        Some(path) if stays_on_its_drive(&path) => BashPathOnWindows::Drive(path),
        None if !written.starts_with(['/', '\\']) && !written.contains(':') => {
            BashPathOnWindows::Relative
        }
        _ => BashPathOnWindows::Unplaced,
    }
}

/// Whether `path` (`C:/…`) names nothing but a place below its drive's root: no
/// stream, and no `..` above the root, which Git Bash reads as another mount.
fn stays_on_its_drive(path: &str) -> bool {
    let Some(below) = path.get(2..) else {
        return false;
    };
    let mut depth = 0_usize;
    !below.contains(':')
        && below.split(['/', '\\']).all(|part| match part {
            "" | "." => true,
            ".." => depth.checked_sub(1).map(|left| depth = left).is_some(),
            _ => {
                depth += 1;
                true
            }
        })
}

/// `C:/x` for `/c/x`, `/cygdrive/c/x` or `/proc/cygdrive/c/x`, as Git Bash
/// names the drives ([`GIT_BASH_MOUNTS`]).
#[must_use]
pub fn windows_drive_spelling(path: &str) -> Option<String> {
    let below = ["/proc/cygdrive/", "/cygdrive/", "/"]
        .iter()
        .find_map(|mount| path.strip_prefix(mount))?;
    let (drive, rest) = below.split_once('/').unwrap_or((below, ""));
    let &[letter] = drive.as_bytes() else {
        return None;
    };
    letter
        .is_ascii_alphabetic()
        .then(|| format!("{}:/{rest}", char::from(letter.to_ascii_uppercase())))
}

/// Files that exist on WSL and not on another Linux: the interop sockets of
/// WSL2 and the runtime folder of the WSL service.
const WSL_MARKERS: [&str; 3] = [
    "/proc/sys/fs/binfmt_misc/WSLInterop",
    "/proc/sys/fs/binfmt_misc/WSLInterop-late",
    "/run/WSL",
];

/// The drive mounts of this machine: on Windows Git Bash's, on WSL `/mnt` and
/// each root `/etc/wsl.conf` names, anywhere else none. Read once, from a few files and
/// with no process; a Docker Desktop container on the WSL2 backend reads as
/// WSL too, which only adds findings.
#[must_use]
pub fn machine_drive_mounts() -> &'static [PathBuf] {
    static MOUNTS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    MOUNTS.get_or_init(|| {
        if cfg!(windows) {
            return GIT_BASH_MOUNTS.iter().map(PathBuf::from).collect();
        }
        if !cfg!(target_os = "linux") {
            return Vec::new();
        }
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let markers: Vec<&str> = WSL_MARKERS
            .into_iter()
            .filter(|marker| Path::new(marker).exists())
            .collect();
        if !is_wsl(&release, &markers) {
            return Vec::new();
        }
        let wsl_conf = std::fs::read_to_string("/etc/wsl.conf").unwrap_or_default();
        wsl_drive_mounts(&wsl_conf)
    })
}

/// Whether this is WSL: the kernel's release names Microsoft (WSL1 and WSL2
/// both do), or one of the WSL files was `markers_found`.
fn is_wsl(kernel_release: &str, markers_found: &[&str]) -> bool {
    kernel_release.to_ascii_lowercase().contains("microsoft") || !markers_found.is_empty()
}

/// The mounts of the Windows drives on a WSL machine: `/mnt` and every
/// `root` a `[automount]` section of `wsl_conf` names, each once.
fn wsl_drive_mounts(wsl_conf: &str) -> Vec<PathBuf> {
    let mut mounts = vec![PathBuf::from(DEFAULT_MOUNT)];
    for root in automount_roots(wsl_conf) {
        if !mounts.contains(&root) {
            mounts.push(root);
        }
    }
    mounts
}

/// Every `root` any `[automount]` section of a `wsl.conf` names, in order,
/// each an absolute path. `enabled = false` is not read: a drive can still be
/// mounted by hand under that root, and a mount named that holds nothing adds
/// no finding.
fn automount_roots(wsl_conf: &str) -> Vec<PathBuf> {
    let text = wsl_conf.strip_prefix('\u{feff}').unwrap_or(wsl_conf);
    let mut roots = Vec::new();
    let mut in_automount = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let name = rest.split_once(']').map_or(rest, |(name, _)| name);
            in_automount = name.trim().eq_ignore_ascii_case("automount");
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if in_automount && key.trim().eq_ignore_ascii_case("root") {
            let value = value_of(value);
            if value.starts_with('/') {
                roots.push(PathBuf::from(value));
            }
        }
    }
    roots
}

/// The value a `wsl.conf` line sets: what a pair of quotes holds, else the
/// text before a `#` comment.
fn value_of(raw: &str) -> &str {
    let raw = raw.trim();
    let quoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| raw.strip_prefix(quote)?.split_once(quote))
        .map(|(inside, _)| inside);
    quoted.unwrap_or_else(|| raw.split('#').next().unwrap_or_default().trim())
}

#[cfg(test)]
mod tests;
