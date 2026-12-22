//! A shell line's tokens, and what they say: the simple commands, where
//! each redirect writes, and which writes only scratch.

use std::path::{Path, PathBuf};

use super::ShellScope;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token {
    /// A word, quotes and escapes taken off.
    Word(String),
    /// An operator: a separator (`|`, `&&`, `;`, a newline, a parenthesis) or
    /// a redirect (`>`, `>>`, `<<`, `&>`, …), exactly as written.
    Op(&'static str),
}

/// The redirect operators that open a file for output, whose next word is
/// the file.
pub(super) const FILE_OUTPUT_OPS: [&str; 5] = [">", ">>", ">|", "&>", "&>>"];

/// Folders a command may write to without touching the workspace.
const SCRATCH_FOLDERS: [&str; 4] = ["/tmp", "/var/tmp", "/private/tmp", "/private/var/tmp"];

/// A descriptor number, `-` (close it) or a number and `-` (`2>&1-` moves
/// descriptor 1 to 2): what `>&` and `<&` take besides a file.
pub(super) fn is_descriptor(word: &str) -> bool {
    let number = word.strip_suffix('-').unwrap_or(word);
    word == "-" || (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
}

/// A device, which is no file to write: the null device, the standard
/// streams, the terminal, the sources of bytes and `/dev/fd/N`.
pub(super) fn is_device(target: &str) -> bool {
    matches!(
        target,
        "/dev/null"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/stdin"
            | "/dev/tty"
            | "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
    ) || target
        .strip_prefix("/dev/fd/")
        .is_some_and(|fd| !fd.is_empty() && fd.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether `place` is spelled as Windows spells a network share or a device:
/// two separators first (`\\server\share`, `//server/share`, `\\?\UNC\…`,
/// `\\.\…`), or `\??\`. A drive's long spelling is a drive only as Windows
/// takes it unchanged, `\\?\C:\…` with no `..`: any other is normalized first,
/// and `//?/C:/../UNC/server/share` is then a share.
#[must_use]
pub fn is_share_or_device(place: &str) -> bool {
    let separator = |byte: &u8| matches!(byte, b'/' | b'\\');
    let drive = matches!(
        place.as_bytes(),
        [b'\\', b'\\', b'?', b'\\', letter, b':', b'\\', ..] if letter.is_ascii_alphabetic()
    ) && !place.split(['/', '\\']).any(|part| part == "..");
    let two =
        matches!(place.as_bytes(), [first, second, ..] if separator(first) && separator(second));
    (two && !drive) || place.starts_with(r"\??\")
}

/// The ways a path is spelled: as given, and as the file system names it
/// (the canonical spelling of its deepest existing folder, with the rest
/// after it), since `/tmp` is `/private/tmp` and `/var/folders/…` is
/// `/private/var/folders/…` on macOS.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let mut found = vec![path.to_path_buf()];
    let mut rest = PathBuf::new();
    let mut at = path;
    loop {
        if let Ok(real) = dunce::canonicalize(at) {
            let mut spelled = real;
            spelled.push(&rest);
            if spelled != path {
                found.push(spelled);
            }
            break;
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else {
            break;
        };
        rest = Path::new(name).join(&rest);
        at = parent;
    }
    found
}

/// Whether `path` is below `base` in any spelling of either; `base` itself
/// is below it only with `or_is`.
fn below(path: &[PathBuf], base: &Path, or_is: bool) -> bool {
    spellings(base).iter().any(|base| {
        path.iter()
            .any(|spelled| spelled.starts_with(base) && (or_is || spelled != base))
    })
}

/// Whether `target`, a path as a line wrote it, is scratch: below a scratch
/// folder ([`SCRATCH_FOLDERS`], the process's temp folder; any spelling of
/// either) and below no workspace root of `scope` (any spelling). An absolute
/// path with no `..` only: a relative one is joined to the shell's folder when
/// `scope` knows it and the line does not move the shell (`moves`), and is a
/// real file otherwise; a path with `..` in it may lead anywhere, so it is a
/// real file; so is one with a variable in it, which is relative.
pub(super) fn is_scratch(target: &str, scope: ShellScope<'_>, moves: bool) -> bool {
    #[cfg(windows)]
    if target.starts_with('/') && !target.starts_with("//") {
        return is_shell_scratch(target, scope.roots);
    }
    let path = Path::new(target);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match scope.cwd {
            Some(cwd) if !moves => cwd.join(path),
            _ => return false,
        }
    };
    if path.components().any(|part| part.as_os_str() == "..") {
        return false;
    }
    // This is asked before the call is, and looking at a share sends its
    // server the user's credentials: a share or a device is a real file.
    if cfg!(windows) && is_share_or_device(&path.to_string_lossy()) {
        return false;
    }
    let spelled = spellings(&path);
    if scope.roots.iter().any(|root| below(&spelled, root, true)) {
        return false;
    }
    let temp = std::env::temp_dir();
    // A temp folder that is the root or a top-level folder would make
    // nearly everything scratch.
    let temp_is_specific = temp.components().count() > 2;
    SCRATCH_FOLDERS
        .iter()
        .map(Path::new)
        .any(|folder| below(&spelled, folder, false))
        || (temp_is_specific && below(&spelled, &temp, false))
}

/// Whether `target`, a path from `/` as Git Bash reads it, is scratch on
/// Windows, where it is no Windows path: below a scratch folder. `/tmp` is the
/// user's temp folder there, so a file under it that lands in a workspace root
/// of `roots` is the workspace's.
#[cfg(windows)]
fn is_shell_scratch(target: &str, roots: &[PathBuf]) -> bool {
    let path = Path::new(target);
    if path.components().any(|part| part.as_os_str() == "..") {
        return false;
    }
    let below_folder = SCRATCH_FOLDERS.iter().find_map(|folder| {
        let rest = path.strip_prefix(folder).ok()?;
        (!rest.as_os_str().is_empty()).then_some((*folder, rest))
    });
    let Some((folder, rest)) = below_folder else {
        return false;
    };
    folder != "/tmp" || {
        let spelled = spellings(&std::env::temp_dir().join(rest));
        !roots.iter().any(|root| below(&spelled, root, true))
    }
}

/// Words a command can start with that run the command after them: the
/// program of `sudo tee out` is `tee`.
const WRAPPERS: [&str; 8] = [
    "sudo", "doas", "env", "command", "exec", "nohup", "time", "nice",
];

/// `NAME=value`, which a shell runs the command with and is not the program.
pub(super) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|ch: char| ch.is_ascii_digit())
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

/// The files a `tee` command names (none for another command): its
/// arguments that are not options, devices left out.
pub(super) fn tee_files(words: &[String]) -> Vec<String> {
    let mut rest = words.iter().skip_while(|word| {
        is_assignment(word) || WRAPPERS.contains(&word.as_str()) || word.starts_with('-')
    });
    let program = rest
        .next()
        .map(|word| word.rsplit('/').next().unwrap_or(word));
    if program != Some("tee") {
        return Vec::new();
    }
    rest.filter(|word| !word.starts_with('-') && !is_device(word))
        .cloned()
        .collect()
}

/// One simple command of a line: its words (the targets of its redirects
/// left out), their spelling, the separator that ends it and whether its
/// redirects send its stderr away.
pub(super) struct Simple {
    pub(super) words: Vec<String>,
    pub(super) raw: Vec<String>,
    pub(super) end: &'static str,
    pub(super) stderr_away: bool,
}

/// A redirect of a command: the descriptor written in front of it, the
/// operator and its target.
type Redirect = (Option<String>, &'static str, Option<String>);

/// The words of each simple command, split at the separators, and the
/// separator that ends it. The word after a redirect operator is its target,
/// not an argument, and is left out. `fds` has the descriptor written in
/// front of the redirect operator at a token's index (`2>`).
pub(super) fn simple_commands(
    tokens: &[Token],
    raws: &[String],
    fds: &[(usize, String)],
) -> Vec<Simple> {
    let mut commands: Vec<Simple> = Vec::new();
    let mut current = Simple {
        words: Vec::new(),
        raw: Vec::new(),
        end: "",
        stderr_away: false,
    };
    let mut redirects: Vec<Redirect> = Vec::new();
    let mut pending: Option<Redirect> = None;
    // Which word of the line a word token is: `raws` has one entry for each.
    let mut word_at = 0;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Word(word) => {
                if let Some(mut redirect) = pending.take() {
                    redirect.2 = Some(word.clone());
                    redirects.push(redirect);
                } else {
                    current.words.push(word.clone());
                    current
                        .raw
                        .push(raws.get(word_at).cloned().unwrap_or_else(|| word.clone()));
                }
                word_at += 1;
            }
            Token::Op(op) if is_redirect(op) => {
                if let Some(open) = pending.take() {
                    redirects.push(open);
                }
                let fd = fds
                    .iter()
                    .find(|(index, _)| *index == at)
                    .map(|(_, fd)| fd.clone());
                pending = Some((fd, op, None));
            }
            Token::Op(op) => {
                if let Some(open) = pending.take() {
                    redirects.push(open);
                }
                current.end = op;
                // `|&` sends stderr into the pipe, after the command's own
                // redirects.
                current.stderr_away = *op != "|&" && stderr_goes_away(&redirects);
                redirects.clear();
                commands.push(std::mem::replace(
                    &mut current,
                    Simple {
                        words: Vec::new(),
                        raw: Vec::new(),
                        end: "",
                        stderr_away: false,
                    },
                ));
            }
        }
    }
    if let Some(open) = pending.take() {
        redirects.push(open);
    }
    current.stderr_away = stderr_goes_away(&redirects);
    commands.push(current);
    commands
}

/// Whether `redirects`, read in order as the shell does, leave the command's
/// stderr in a file or the null device: `2>file`, `&>file`, `2>&-`, or `2>&1`
/// after a stdout that went to one. `/dev/stdout` and `/dev/stderr` are the
/// descriptors by another name (`2>/dev/stdout` is `2>&1`). A `|&` after the
/// command is read by the caller: it sends stderr after these redirects.
fn stderr_goes_away(redirects: &[Redirect]) -> bool {
    let (mut out, mut err) = (false, false);
    for (fd, op, target) in redirects {
        let (mut op, mut target) = (*op, target.as_deref());
        if matches!(op, ">" | ">>" | ">|") {
            match target {
                Some("/dev/stdout") => (op, target) = (">&", Some("1")),
                Some("/dev/stderr") => (op, target) = (">&", Some("2")),
                _ => {}
            }
        }
        let to_file = target.is_some_and(|word| !is_descriptor(word));
        match (fd.as_deref(), op, target) {
            (None | Some("1"), ">" | ">>" | ">|", _) => out = to_file,
            (Some("2"), ">" | ">>" | ">|", _) => err = to_file,
            (_, "&>" | "&>>", _) => (out, err) = (true, true),
            (Some("2"), ">&", Some("1")) => err = out,
            (Some("2"), ">&", Some("-")) => err = true,
            (Some("2"), ">&", _) => err = to_file,
            (None | Some("1"), ">&", Some("2")) => out = err,
            // `>&file` writes both; `>&-` and `>&1` leave stderr as it was.
            (None | Some("1"), ">&", _) if to_file => (out, err) = (true, true),
            _ => {}
        }
    }
    err
}

pub(super) fn is_redirect(op: &str) -> bool {
    op.contains(['<', '>'])
}
