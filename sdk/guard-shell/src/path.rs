//! Where a path argument resolves, by its spelling alone: POSIX paths
//! (`/home/me`, `~/x`) and Windows ones (`C:\Users\me`, `\\server\share`,
//! PowerShell's `HKLM:`), whatever the host. Windows paths compare without
//! case, as Windows does. Nothing reads the file system, so a symlink is
//! judged by its own name.

use crate::unit::Arg;
use crate::{Paths, Shell};

/// Where a path lands, and so what touching it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Inside a workspace folder: the agent's to change.
    Inside,
    /// A temporary directory itself (`exact`), or a path under one.
    Temp { exact: bool },
    /// A device that discards or echoes (`/dev/null`, `NUL`).
    Null,
    /// A workspace folder itself (`exact`), or a folder holding one.
    Workspace { exact: bool },
    /// The home directory itself (`exact`), or a folder holding it.
    Home { exact: bool },
    /// The root of a disk, a system folder, or a top-level folder.
    Top(&'static str),
    /// A file or folder whose loss or change hurts: keys, credentials, shell
    /// startup files, the repository's history.
    Sensitive(&'static str),
    /// The Windows registry, through a PowerShell drive.
    Registry,
    /// A disk device.
    Disk,
    /// Anywhere else beyond the workspace.
    Outside,
    /// Known only when the command runs.
    Unknown,
}

impl Place {
    /// Whether touching it is the agent's own business.
    pub(crate) fn harmless(self) -> bool {
        matches!(
            self,
            Self::Inside | Self::Temp { exact: false } | Self::Null
        )
    }

    /// The place in the words of a reason: `deletes {words}`.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Inside => "a path inside the workspace",
            Self::Temp { exact: true } => "a temporary folder",
            Self::Temp { exact: false } => "a temporary file",
            Self::Null => "nothing",
            Self::Workspace { exact: true } => "the whole workspace",
            Self::Workspace { exact: false } => "a folder holding the workspace",
            Self::Home { exact: true } => "your home directory",
            Self::Home { exact: false } => "a folder holding your home directory",
            Self::Top(words) | Self::Sensitive(words) => words,
            Self::Registry => "the registry",
            Self::Disk => "a disk",
            Self::Outside => "a path outside the workspace",
            Self::Unknown => "a path only known when it runs",
        }
    }
}

/// A path as a root and its parts, `.` and `..` already applied.
#[derive(Debug, Clone)]
struct Loc {
    root: Root,
    parts: Vec<String>,
}

#[derive(Debug, Clone)]
enum Root {
    /// `/`.
    Unix,
    /// `C:`, upper case.
    Drive(char),
    /// `\\server\share`, lower case.
    Unc(String),
    /// A PowerShell drive that is not a disk (`HKLM:`, `Env:`), lower case.
    Provider(String),
}

impl Root {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unix, Self::Unix) => true,
            (Self::Drive(a), Self::Drive(b)) => a == b,
            (Self::Unc(a), Self::Unc(b)) | (Self::Provider(a), Self::Provider(b)) => a == b,
            _ => false,
        }
    }
}

impl Loc {
    fn windows(&self) -> bool {
        !matches!(self.root, Root::Unix)
    }

    /// Whether `self` is `other` or a folder holding it.
    fn holds(&self, other: &Self) -> bool {
        let windows = self.windows();
        self.root.same(&other.root)
            && self.parts.len() <= other.parts.len()
            && self.parts.iter().zip(&other.parts).all(|(a, b)| {
                if windows {
                    a.eq_ignore_ascii_case(b)
                } else {
                    a == b
                }
            })
    }

    fn is(&self, other: &Self) -> bool {
        self.parts.len() == other.parts.len() && self.holds(other)
    }

    /// A string that is the same for two paths that name the same file, for
    /// matching a script a line both writes and runs.
    fn key(&self) -> String {
        let root = match &self.root {
            Root::Unix => "/".to_string(),
            Root::Drive(letter) => format!("{letter}:"),
            Root::Unc(share) => format!("//{share}"),
            Root::Provider(name) => format!("{name}:"),
        };
        let parts = if self.windows() {
            self.parts
                .iter()
                .map(|part| part.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join("/")
        } else {
            self.parts.join("/")
        };
        format!("{root}|{parts}")
    }

    fn join(&self, parts: &[&str]) -> Self {
        let mut joined = self.clone();
        joined
            .parts
            .extend(parts.iter().map(|part| (*part).to_string()));
        joined
    }

    /// Apply `rest`, split at `separators`, to this location.
    fn walk(mut self, rest: &str, separators: &[char]) -> Self {
        for part in rest.split(separators) {
            match part {
                "" | "." => {}
                ".." => {
                    self.parts.pop();
                }
                part => self.parts.push(part.to_string()),
            }
        }
        self
    }

    /// An absolute directory as the caller passed it.
    fn absolute(text: &str) -> Self {
        let windows = drive(text).is_some() || unc(text).is_some();
        let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
        if let Some((letter, rest)) = drive(text) {
            return Self {
                root: Root::Drive(letter),
                parts: Vec::new(),
            }
            .walk(rest, separators);
        }
        if let Some((share, rest)) = unc(text) {
            return Self {
                root: Root::Unc(share),
                parts: Vec::new(),
            }
            .walk(rest, separators);
        }
        Self {
            root: Root::Unix,
            parts: Vec::new(),
        }
        .walk(text, separators)
    }
}

/// `C:` and what follows it, for a path that starts with a drive letter.
fn drive(text: &str) -> Option<(char, &str)> {
    let mut chars = text.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then(|| (letter.to_ascii_uppercase(), &text[2..]))
}

/// `\\server\share` (lower case) and what follows it.
fn unc(text: &str) -> Option<(String, &str)> {
    let rest = text
        .strip_prefix("\\\\")
        .or_else(|| text.strip_prefix("//"))?;
    let mut parts = rest.splitn(3, ['/', '\\']);
    let server = parts.next().filter(|server| !server.is_empty())?;
    let share = parts.next().unwrap_or_default();
    let tail = parts.next().unwrap_or_default();
    Some((format!("{server}/{share}").to_lowercase(), tail))
}

/// Registry hives as PowerShell names its drives.
const REGISTRY: [&str; 6] = ["hklm", "hkcu", "hkcr", "hku", "hkcc", "registry"];

/// Devices that discard or echo, by their POSIX spelling.
const NULL_DEVICES: [&str; 7] = [
    "/dev/null",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/tty",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
];

/// Disk devices under `/dev`, by the start of their names.
const DISK_DEVICES: [&str; 11] = [
    "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "disk", "rdisk", "md", "dm-", "mapper/",
];

/// Files and folders under the home directory whose loss or change hurts.
const SENSITIVE: [(&[&str], &str); 19] = [
    (&[".ssh"], "your SSH keys"),
    (&[".gnupg"], "your GPG keys"),
    (&[".aws"], "your AWS credentials"),
    (&[".azure"], "your Azure credentials"),
    (&[".kube"], "your Kubernetes credentials"),
    (&[".docker"], "your Docker credentials"),
    (&[".netrc"], "your saved logins"),
    (&[".git-credentials"], "your git credentials"),
    (&[".gitconfig"], "your git settings"),
    (&[".bashrc"], "a shell startup file"),
    (&[".bash_profile"], "a shell startup file"),
    (&[".zshrc"], "a shell startup file"),
    (&[".zprofile"], "a shell startup file"),
    (&[".zshenv"], "a shell startup file"),
    (&[".profile"], "a shell startup file"),
    (&["Library", "Keychains"], "your keychains"),
    (
        &[
            "AppData",
            "Roaming",
            "Microsoft",
            "Windows",
            "Start Menu",
            "Programs",
            "Startup",
        ],
        "the programs Windows starts at login",
    ),
    (&["Documents", "PowerShell"], "your PowerShell profile"),
    (
        &["Documents", "WindowsPowerShell"],
        "your PowerShell profile",
    ),
];

/// Top-level system folders on a POSIX system.
const POSIX_SYSTEM: [&str; 18] = [
    "etc",
    "usr",
    "bin",
    "sbin",
    "lib",
    "lib64",
    "boot",
    "System",
    "Library",
    "Applications",
    "opt",
    "var",
    "private",
    "dev",
    "proc",
    "sys",
    "root",
    "srv",
];

/// Top-level system folders on a Windows drive.
const WINDOWS_SYSTEM: [&str; 4] = [
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
];

/// Judges path arguments against the caller's directories.
pub(crate) struct Resolver {
    cwd: Loc,
    home: Loc,
    workspaces: Vec<Loc>,
    temps: Vec<Loc>,
    sensitive: Vec<(Loc, &'static str)>,
    system: Vec<Loc>,
}

impl Resolver {
    pub(crate) fn new(paths: &Paths) -> Self {
        let cwd = Loc::absolute(&paths.cwd.to_string_lossy());
        let home = Loc::absolute(&paths.home.to_string_lossy());
        let workspaces = paths
            .workspaces
            .iter()
            .map(|folder| Loc::absolute(&folder.to_string_lossy()))
            .collect();
        let (temps, system) = if home.windows() {
            let drive = Loc {
                root: home.root.clone(),
                parts: Vec::new(),
            };
            (
                vec![
                    home.join(&["AppData", "Local", "Temp"]),
                    drive.join(&["Windows", "Temp"]),
                ],
                WINDOWS_SYSTEM
                    .iter()
                    .map(|folder| drive.join(&[folder]))
                    .collect(),
            )
        } else {
            let root = Loc {
                root: Root::Unix,
                parts: Vec::new(),
            };
            (
                [
                    &["tmp"][..],
                    &["private", "tmp"],
                    &["var", "tmp"],
                    &["private", "var", "tmp"],
                    &["var", "folders"],
                    &["private", "var", "folders"],
                ]
                .iter()
                .map(|parts| root.join(parts))
                .collect(),
                POSIX_SYSTEM
                    .iter()
                    .map(|folder| root.join(&[folder]))
                    .collect(),
            )
        };
        let sensitive = SENSITIVE
            .iter()
            .map(|(parts, words)| (home.join(parts), *words))
            .collect();
        Self {
            cwd,
            home,
            workspaces,
            temps,
            sensitive,
            system,
        }
    }

    /// A key for the single file `arg` names from `dir`; `None` when it is
    /// not one definite file (a device, a wildcard, a brace list, unknown).
    pub(crate) fn file_key(&self, dir: Option<&Arg>, arg: &Arg, shell: Shell) -> Option<String> {
        let arg = within(dir, arg, shell);
        let text = arg.known()?;
        if device(text, shell).is_some() || brace_list(text) || text.contains(['*', '?', '[']) {
            return None;
        }
        Some(self.locate(text, shell)?.key())
    }

    /// Where `arg` lands when `shell` runs it.
    pub(crate) fn place(&self, arg: &Arg, shell: Shell) -> Place {
        match arg.known() {
            Some(text) => self.place_of(text, shell),
            None => Place::Unknown,
        }
    }

    fn place_of(&self, text: &str, shell: Shell) -> Place {
        if let Some(device) = device(text, shell) {
            return device;
        }
        // A brace list (`{~,x}`, `x{,/../..}`) expands to paths its spelling
        // does not show.
        if brace_list(text) {
            return Place::Unknown;
        }
        // `Microsoft.PowerShell.Core\FileSystem::C:\x`: a provider-qualified
        // path is the provider's own path.
        if shell == Shell::PowerShell {
            if let Some((qualifier, rest)) = text.split_once("::") {
                let provider = qualifier
                    .rsplit('\\')
                    .next()
                    .unwrap_or(qualifier)
                    .to_ascii_lowercase();
                return match provider.as_str() {
                    "filesystem" => self.place_of(rest, shell),
                    "registry" => Place::Registry,
                    _ => Place::Outside,
                };
            }
        }
        // Each part holding a wildcard stands for one entry, so a `..` after
        // it (`src/*/../../x`) still climbs; what a pattern matches lies in
        // the folder before its first wildcard part that no `..` cancels.
        let marked = mark_wildcards(text, shell);
        let Some(mut loc) = self.locate(marked.as_deref().unwrap_or(text), shell) else {
            return Place::Unknown;
        };
        let pattern = match loc.parts.iter().position(|part| part == WILDCARD) {
            Some(at) => {
                loc.parts.truncate(at);
                true
            }
            None => false,
        };
        let place = self.judge(&loc);
        if pattern && matches!(place, Place::Inside | Place::Workspace { .. }) {
            match shape(text, shell) {
                // `.g*`, `*/.git`: can match hidden entries such as `.git`.
                Shape::Hidden => {
                    return Place::Sensitive("a hidden file such as the repository's history");
                }
                // `*.log`, `*/*.o`: picks files inside the folder.
                Shape::Entries if place == (Place::Workspace { exact: true }) => {
                    return Place::Inside;
                }
                // `*`, `?*`, `*/*`: every entry, as much as the folder.
                Shape::Entries | Shape::All => {}
            }
        }
        place
    }

    /// The location `text` names, or `None` when its spelling does not say
    /// (another user's home, `~user`).
    fn locate(&self, text: &str, shell: Shell) -> Option<Loc> {
        let separators = separators(shell);
        if let Some(rest) = text.strip_prefix('~') {
            if !(rest.is_empty() || rest.starts_with(separators)) {
                return None;
            }
            return Some(self.home.clone().walk(rest, separators));
        }
        if shell != Shell::Posix {
            if let Some((share, rest)) = unc(text) {
                return Some(
                    Loc {
                        root: Root::Unc(share),
                        parts: Vec::new(),
                    }
                    .walk(rest, separators),
                );
            }
        }
        // A POSIX shell has no drive letters: `c:foo` is a file name.
        if let Some((letter, rest)) = drive(text).filter(|_| shell != Shell::Posix) {
            return Some(
                Loc {
                    root: Root::Drive(letter),
                    parts: Vec::new(),
                }
                .walk(rest, &['/', '\\']),
            );
        }
        if shell == Shell::PowerShell {
            if let Some((name, rest)) = text.split_once(':') {
                if name.len() > 1 && name.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return Some(
                        Loc {
                            root: Root::Provider(name.to_ascii_lowercase()),
                            parts: Vec::new(),
                        }
                        .walk(rest, separators),
                    );
                }
            }
        }
        if text.starts_with(separators) {
            let root = if self.cwd.windows() {
                self.cwd.root.clone()
            } else {
                Root::Unix
            };
            return Some(
                Loc {
                    root,
                    parts: Vec::new(),
                }
                .walk(text, separators),
            );
        }
        Some(self.cwd.clone().walk(text, separators))
    }

    fn judge(&self, loc: &Loc) -> Place {
        if let Root::Provider(name) = &loc.root {
            return if REGISTRY.contains(&name.as_str()) {
                Place::Registry
            } else {
                Place::Outside
            };
        }
        if loc.parts.is_empty() {
            return Place::Top("the root of the disk");
        }
        if loc.holds(&self.home) {
            return Place::Home {
                exact: loc.is(&self.home),
            };
        }
        for workspace in &self.workspaces {
            if loc.holds(workspace) {
                return Place::Workspace {
                    exact: loc.is(workspace),
                };
            }
            if workspace.holds(loc) {
                let first = &loc.parts[workspace.parts.len()];
                return if first.eq_ignore_ascii_case(".git") {
                    Place::Sensitive("the repository's history")
                } else {
                    Place::Inside
                };
            }
        }
        if let Some(temp) = self.temps.iter().find(|temp| temp.holds(loc)) {
            return Place::Temp {
                exact: temp.is(loc),
            };
        }
        if let Some((_, words)) = self.sensitive.iter().find(|(file, _)| file.holds(loc)) {
            return Place::Sensitive(words);
        }
        if self.system.iter().any(|folder| folder.holds(loc)) {
            return Place::Top("a system folder");
        }
        if loc.parts.len() == 1 {
            return Place::Top("a top-level folder");
        }
        Place::Outside
    }
}

/// A device a path names, by its spelling.
fn device(text: &str, shell: Shell) -> Option<Place> {
    let lower = text.to_ascii_lowercase();
    if NULL_DEVICES.contains(&lower.as_str()) || lower.starts_with("/dev/fd/") {
        return Some(Place::Null);
    }
    if let Some(name) = lower.strip_prefix("/dev/") {
        if DISK_DEVICES.iter().any(|disk| name.starts_with(disk)) {
            return Some(Place::Disk);
        }
    }
    if shell != Shell::Posix {
        if matches!(lower.as_str(), "nul" | "nul:" | "con" | "con:" | "$null") {
            return Some(Place::Null);
        }
        if lower.starts_with("\\\\.\\") || lower.starts_with("//./") {
            return Some(Place::Disk);
        }
    }
    None
}

/// The part a wildcard part becomes while a path is resolved: no real file
/// name holds a NUL.
const WILDCARD: &str = "\u{0}*";

/// The separators a path is split at in `shell`: only `/` for a POSIX
/// shell, also `\\` for Windows ones.
fn separators(shell: Shell) -> &'static [char] {
    if shell == Shell::Posix {
        &['/']
    } else {
        &['/', '\\']
    }
}

/// What a wildcard pattern matches inside the folder before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A part starting with `.` (`.g*`, `*/.git`): hidden entries, `.git`
    /// among them.
    Hidden,
    /// Its last part is a catch-all (`*`, `*/*`, `?*`): every entry.
    All,
    /// Its last part picks some names (`*.log`, `*/*.o`).
    Entries,
}

/// The shape of `text`, read from its first wildcard part to its end.
fn shape(text: &str, shell: Shell) -> Shape {
    let parts: Vec<&str> = text
        .split(separators(shell))
        .skip_while(|part| !part.contains(['*', '?', '[']))
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts
        .iter()
        .any(|part| part.starts_with('.') && *part != "..")
    {
        Shape::Hidden
    } else if parts.last().is_some_and(|last| catch_all(last)) {
        Shape::All
    } else {
        Shape::Entries
    }
}

/// `text` with each part that holds a wildcard replaced by [`WILDCARD`];
/// `None` when it holds none.
fn mark_wildcards(text: &str, shell: Shell) -> Option<String> {
    if !text.contains(['*', '?', '[']) {
        return None;
    }
    let separators = separators(shell);
    Some(
        text.split(separators)
            .map(|part| {
                if part.contains(['*', '?', '[']) {
                    WILDCARD
                } else {
                    part
                }
            })
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Whether `text` holds a brace list: a `{` with a `,` before a later `}`.
fn brace_list(text: &str) -> bool {
    match (text.find('{'), text.rfind('}')) {
        (Some(open), Some(close)) if open < close => text[open..close].contains(','),
        _ => false,
    }
}

/// Whether a wildcard pattern matches every entry of its folder (`*`, `**`,
/// `?*`, `[!.]*`): once its wildcards and classes are removed, nothing is
/// left to match against.
fn catch_all(part: &str) -> bool {
    if !part.contains('*') {
        return false;
    }
    let mut literal = String::new();
    let mut rest = part;
    while let Some(open) = rest.find('[') {
        literal.push_str(&rest[..open]);
        let Some(close) = rest[open..].find(']') else {
            rest = "";
            break;
        };
        rest = &rest[open + close + 1..];
    }
    literal.push_str(rest);
    literal.chars().all(|c| matches!(c, '*' | '?'))
}

/// `text` up to the folder its first wildcard is in: `~/*` is `~`, and
/// `*.log` is `.`. What a pattern matches lies inside that folder.
fn before_wildcards(text: &str, shell: Shell) -> String {
    let Some(at) = text.find(['*', '?', '[']) else {
        return text.to_string();
    };
    let head = &text[..at];
    let separators = separators(shell);
    match head.rfind(separators) {
        Some(0) => head[..1].to_string(),
        Some(end) => head[..end].to_string(),
        None if head.starts_with('~') => "~".to_string(),
        None => ".".to_string(),
    }
}

/// `path` as seen from `dir`, where an earlier `cd` moved: a relative path
/// is joined to it, and is unknown when where it moved is.
pub(crate) fn within(dir: Option<&Arg>, path: &Arg, shell: Shell) -> Arg {
    let (Some(dir), Arg::Known(text)) = (dir, path) else {
        return path.clone();
    };
    let absolute = text.starts_with(['/', '~'])
        || (shell != Shell::Posix && text.starts_with('\\'))
        || (shell != Shell::Posix && drive(text).is_some())
        || (shell == Shell::PowerShell
            && text.split_once(':').is_some_and(|(name, _)| name.len() > 1));
    if absolute {
        return path.clone();
    }
    match dir {
        Arg::Known(dir) => Arg::Known(format!("{dir}/{text}")),
        _ => Arg::Unknown(text.clone()),
    }
}

/// What a listing of `text` hands on, as a path the resolver reads: a
/// pattern that picks files (`*.bak`, `src/*.o`) or a filtered listing
/// hands files inside its folder; a folder listed whole (`.`, `*`, `~`)
/// hands everything in it, which is as much as the folder itself.
pub(crate) fn listed(text: &str, filtered: bool, shell: Shell) -> String {
    let pattern = text.contains(['*', '?', '[']);
    if pattern && shape(text, shell) != Shape::Entries {
        // The whole folder: every entry, or hidden ones such as `.git`.
        before_wildcards(text, shell)
    } else if pattern {
        format!("{}/x", before_wildcards(text, shell))
    } else if filtered {
        format!("{text}/x")
    } else {
        text.to_string()
    }
}
