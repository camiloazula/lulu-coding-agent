//! What a turn's gathering brought, and the limit on a run of calls that
//! brought nothing.
//!
//! A gathering call is progress when what it returned is something the turn
//! has not seen: a line of a file not returned before, or one whose text
//! changed; a line of a search, a listing or a command's output not seen
//! before. It is keyed by what came back and never by how it was asked, so
//! varying the arguments of a re-read earns nothing. After
//! [`NO_PROGRESS_LIMIT`] calls in a row that brought nothing, a call known
//! beforehand to bring nothing (a `read` of lines already returned, in a file
//! that has not changed on disk) is refused; at [`NO_PROGRESS_STOP`] the
//! gathering tools are no longer offered. Progress, and any change of the
//! workspace, start the count over.
//!
//! What the turn has seen is what the model still has: a result shed from a
//! request is forgotten ([`Gathering::forget`]), so the re-run its stub invites
//! brings something new.
//!
//! What the turn has seen is the run's own, as the repeat guard's counts are.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use capabilities_core::guard_paths::tool_home;
use capabilities_core::workspace_fs::{is_unasked_share, tool_path};
use capabilities_core::{is_listing, ShellLine, ToolIdentity};
use serde_json::Value;

use crate::run::{NO_PROGRESS_LIMIT, NO_PROGRESS_NOTICE_AT, NO_PROGRESS_STOP};

/// The fields of a result's `data` that hold what the call found, in the
/// tools' own words: a command's `output`, a search's `hits`, a map, a page's
/// `content`. What else `data` holds (counts, the scope searched, a hint) is
/// the same for a search that found nothing and for one that found it, so it
/// is no finding.
const FOUND: [&str; 7] = [
    "output",
    "hits",
    "map",
    "directories",
    "excerpt",
    "content",
    "results",
];

/// A file as the disk had it when a `read` served it: its size and the time
/// it was last written. A file that has another is not what was read.
type Stamp = (u64, Option<SystemTime>);

/// A gathering call, as the gathering state reads it.
#[derive(Clone, Copy)]
pub(in crate::run) struct Call<'a> {
    /// The tool that runs, whatever name the model gave it.
    pub(in crate::run) tool: Option<ToolIdentity>,
    pub(in crate::run) args: &'a Value,
    /// The workspace's roots, so an absolute path and a relative one are one
    /// file. `read` starts a relative path at the first.
    pub(in crate::run) roots: &'a [PathBuf],
    /// The folder the shell's next command runs in: where a relative path of
    /// a `bash` line starts. `None` before its first command, when it is the
    /// first root.
    pub(in crate::run) cwd: Option<&'a Path>,
}

impl Call<'_> {
    /// Where a relative path of this call starts: the shell's folder for a
    /// `bash` line, the first root for a `read`, which resolves against it
    /// alone.
    fn base(&self) -> Option<&Path> {
        let root = self.roots.first().map(PathBuf::as_path);
        if self.tool == Some(ToolIdentity::Bash) {
            self.cwd.or(root)
        } else {
            root
        }
    }

    /// The place the path `spelled` names, as the tools place it: `~` is the
    /// home folder, a relative path starts at [`Self::base`], `.` and `..`
    /// are folded.
    fn place(&self, spelled: &str) -> PathBuf {
        tool_path(
            self.base().unwrap_or_else(|| Path::new("")),
            tool_home().as_deref(),
            Path::new(spelled),
        )
    }

    /// The key of the file `spelled` names: as the repeat guard keys one
    /// (`./src/../a.rs` is `a.rs`), a place under the first root is the
    /// relative path from it, and any other place (the second root's, a
    /// folder the shell moved to outside it) is its absolute path, so two
    /// roots' `src/lib.rs` are two files.
    pub(super) fn key(&self, spelled: &str) -> String {
        let place = self.place(spelled);
        match self.roots.first().and_then(|root| under(&place, root)) {
            Some(rest) if rest.as_os_str().is_empty() => ".".to_string(),
            Some(rest) => rest.to_string_lossy().into_owned(),
            None => place.to_string_lossy().into_owned(),
        }
    }

    /// The file's size and time of writing now, `None` when it has none (a
    /// missing file, or one this process cannot ask about).
    fn stamp(&self, spelled: &str) -> Option<Stamp> {
        let metadata = std::fs::metadata(self.place(spelled)).ok()?;
        Some((metadata.len(), metadata.modified().ok()))
    }
}

/// `place` relative to `root`, when it is under it, however either is
/// spelled. The shell reports the folder it ends in as the file system names
/// it, and a root can be spelled by a link (`/var` is `/private/var` on
/// macOS, where a temp folder lies), so a lexical test alone would key one
/// file by two spellings, one before the shell's first command and another
/// after it.
fn under(place: &Path, root: &Path) -> Option<PathBuf> {
    if let Ok(rest) = place.strip_prefix(root) {
        return Some(rest.to_path_buf());
    }
    let root = dunce::canonicalize(root).ok()?;
    if let Ok(rest) = place.strip_prefix(&root) {
        return Some(rest.to_path_buf());
    }
    // The place spelled by a link: the file system's name for its deepest
    // folder that exists, and the rest as it is. This is asked before the
    // call is, so a share is not looked at.
    if is_unasked_share(place, std::slice::from_ref(&root)) {
        return None;
    }
    let mut tail = PathBuf::new();
    let mut head = place;
    loop {
        let name = head.file_name()?;
        tail = Path::new(name).join(tail);
        head = head.parent()?;
        if let Ok(real) = dunce::canonicalize(head) {
            return real
                .join(tail)
                .strip_prefix(&root)
                .ok()
                .map(Path::to_path_buf);
        }
    }
}

/// The `path` a call names, when it names one.
fn path_arg(args: &Value) -> Option<&str> {
    let path = args.get("path")?.as_str()?.trim();
    (!path.is_empty()).then_some(path)
}

/// The gathering call whose result last returned a line: the count of calls
/// observed when it was, so that one result is told from another whatever id
/// or arguments the calls had. A line is forgotten with its owner's result.
type Owner = u64;

/// Gathering in one run: the streak of calls that brought nothing, and what
/// the turn has seen.
#[derive(Debug, Default)]
pub(in crate::run) struct Gathering {
    /// Gathering calls in a row that brought nothing new (a refused one
    /// counts: it was one).
    streak: u32,
    /// The notice at [`NO_PROGRESS_NOTICE_AT`] has been given in this streak:
    /// one notice a streak.
    noticed: bool,
    seen: Seen,
    /// The gathering calls observed.
    observed: Owner,
}

impl Gathering {
    /// The calls in a row that brought nothing new.
    pub(super) fn streak(&self) -> u32 {
        self.streak
    }

    /// Whether a call known beforehand to bring nothing is refused now: the
    /// streak is at the limit and `call` would return only what the turn has.
    pub(super) fn refuses(&self, call: Call<'_>) -> bool {
        self.streak >= NO_PROGRESS_LIMIT && self.seen.would_return_only_seen(call)
    }

    /// Whether the streak ended the gathering: requests stop offering the
    /// gathering tools and no gathering call runs until the workspace
    /// changes (a call that runs brings progress or adds to the streak, and
    /// none runs).
    pub(in crate::run) fn stopped(&self) -> bool {
        self.streak >= NO_PROGRESS_STOP
    }

    /// A gathering call that ran, and what it returned. Progress ends the
    /// streak. The owner returned names the call's result, to forget it by.
    pub(in crate::run) fn observe(&mut self, call: Call<'_>, result: &str) -> Owner {
        self.observed += 1;
        if self.seen.take_in(call, result, self.observed) {
            self.streak = 0;
            self.noticed = false;
        } else {
            self.streak += 1;
        }
        self.observed
    }

    /// The result of the call `owner` is no longer in the request: the model
    /// does not have what it returned, so the turn has not seen it, and the
    /// re-run the stub invites brings something new. Only what that result
    /// was the last to return goes: a line a later result returned again is
    /// still in the request, and sheds go oldest first.
    pub(in crate::run) fn forget(&mut self, owner: Owner) {
        self.seen.forget(owner);
    }

    /// A gathering call was refused: it brought nothing, so it is in the
    /// streak, which a model that goes on sending them ends at the stop.
    pub(super) fn refused(&mut self) {
        self.streak += 1;
    }

    /// The workspace changed: nothing the turn saw is known to hold, and the
    /// streak starts over, with its notice.
    pub(in crate::run) fn restart(&mut self) {
        *self = Self::default();
    }

    /// The notice to give now, once a streak: the calls made with nothing
    /// new and the calls like them that will still run, when the streak has
    /// reached [`NO_PROGRESS_NOTICE_AT`] and not the limit (a batch that
    /// jumps past it is not told of a limit that is passed).
    pub(in crate::run) fn notice(&mut self) -> Option<(u32, u32)> {
        if self.noticed || self.streak < NO_PROGRESS_NOTICE_AT || self.streak >= NO_PROGRESS_LIMIT {
            return None;
        }
        self.noticed = true;
        Some((self.streak, NO_PROGRESS_LIMIT - self.streak))
    }
}

/// What the turn has had returned.
#[derive(Debug, Default)]
struct Seen {
    /// What each file a `read` returned lines of looked like, by the file's
    /// key.
    files: HashMap<String, FileSeen>,
    /// A hash of every line of text any gathering call returned (a `read`'s
    /// without its number), so that `cat f` after `read f` has nothing new,
    /// and the result that last returned it.
    lines: HashMap<u64, Owner>,
}

/// What `read`s of one file returned: its length and, by line number, a hash
/// of each line's text, and how the disk had the file when it was last read.
#[derive(Debug, Default)]
struct FileSeen {
    total: usize,
    bytes: usize,
    stamp: Option<Stamp>,
    /// By number: a hash of the line's text, and the result that last
    /// returned it.
    lines: BTreeMap<usize, (u64, Owner)>,
}

impl FileSeen {
    /// Whether every line of `from..=to` was returned.
    fn has(&self, from: usize, to: usize) -> bool {
        (from..=to).all(|line| self.lines.contains_key(&line))
    }
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The `data` of a `read` result that served something, and whether that is a
/// directory's listing (which has no line numbers: its entries are found
/// like any text). `None` for an error, or what is no envelope.
fn served(result: &str) -> Option<(Value, bool)> {
    let mut value: Value = serde_json::from_str(result).ok()?;
    let failed = value.get("error").is_some_and(|error| !error.is_null())
        || value.get("code").and_then(Value::as_str) == Some("error");
    let is_dir = value
        .get("summary")
        .and_then(Value::as_str)
        .is_some_and(is_listing);
    if failed {
        return None;
    }
    value.get_mut("data").map(|data| (data.take(), is_dir))
}

/// The lines of an excerpt written as `N: text`, by number. The excerpt of a
/// range over the size limit keeps its head and tail around a marker
/// (`…[N chars omitted …]…`): the line before the marker and the one after
/// it are cut, and what is left of a cut line is no line (the tail of
/// `107: x` can read `7: x`), so neither is one, nor is the marker.
fn numbered_lines(excerpt: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = excerpt.lines().collect();
    let marker = lines
        .iter()
        .position(|line| line.starts_with("…[") && line.contains(" chars omitted"));
    lines
        .iter()
        .enumerate()
        .filter(|(at, _)| marker.is_none_or(|marker| *at + 1 != marker && *at != marker + 1))
        .filter_map(|(_, line)| {
            let (number, text) = line.split_once(':')?;
            let number = number.parse::<usize>().ok()?;
            Some((number, text.strip_prefix(' ').unwrap_or(text)))
        })
        .collect()
}

/// What a result found, as the lines of text it holds. An envelope that is
/// an error (a missing file, a command that exited non-zero, a refusal)
/// found nothing. Otherwise [`FOUND`]'s fields of its `data`, or every string
/// in `data` when it has none of them; a result that is no envelope (a tool of
/// someone else's that answers in text) is its own lines.
fn found_lines(result: &str) -> Vec<String> {
    fn strings(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
            Value::Object(map) => map.values().for_each(|item| strings(item, out)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    match serde_json::from_str::<Value>(result) {
        Ok(value @ Value::Object(_)) => {
            let failed = value.get("error").is_some_and(|error| !error.is_null())
                || value.get("code").and_then(Value::as_str) == Some("error");
            if failed {
                return Vec::new();
            }
            let data = value.get("data").unwrap_or(&value);
            let named: Vec<&Value> = FOUND.iter().filter_map(|field| data.get(field)).collect();
            if named.is_empty() {
                strings(data, &mut texts);
            } else {
                for field in named {
                    strings(field, &mut texts);
                }
            }
        }
        _ => texts.push(result.to_string()),
    }
    texts
        .iter()
        .flat_map(|text| text.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The one file a `bash` line prints whole: `cat PATH` and nothing else on
/// the line (no flag, which changes what is printed).
fn cat_target(command: &str) -> Option<String> {
    let line = ShellLine::parse(command);
    if line.unmodelled || line.moves {
        return None;
    }
    let [words] = line.commands.as_slice() else {
        return None;
    };
    let [program, path] = words.as_slice() else {
        return None;
    };
    (program.rsplit('/').next() == Some("cat") && !path.starts_with('-')).then(|| path.clone())
}

impl Seen {
    /// Whether `call` would return only lines this turn has had returned,
    /// from what its arguments say: a `read` of a range that was returned,
    /// and `cat` of a file that was returned whole, in a file the disk still
    /// has as it was read. A call whose result cannot be known beforehand is
    /// not one.
    fn would_return_only_seen(&self, call: Call<'_>) -> bool {
        match call.tool {
            Some(ToolIdentity::Read) => self.read_is_seen(call),
            Some(ToolIdentity::Bash) => call
                .args
                .get("command")
                .and_then(Value::as_str)
                .and_then(cat_target)
                .is_some_and(|path| {
                    self.files.get(&call.key(&path)).is_some_and(|file| {
                        file.stamp == call.stamp(&path) && file.has(1, file.total)
                    })
                }),
            _ => false,
        }
    }

    /// Whether every line a `read` would serve was returned: the range
    /// clamped to the file, the whole file without one. A file known to be
    /// empty, or a range that clamps to nothing, returns nothing. A file the
    /// disk has otherwise than when it was read is not seen: it is read
    /// again.
    fn read_is_seen(&self, call: Call<'_>) -> bool {
        let Some(path) = path_arg(call.args) else {
            return false;
        };
        let Some(file) = self.files.get(&call.key(path)) else {
            return false;
        };
        if file.stamp != call.stamp(path) {
            return false;
        }
        let line = |name: &str| match call.args.get(name) {
            None | Some(Value::Null) => Some(None),
            Some(value) => value.as_i64().map(Some),
        };
        // Arguments the tool would not decode are no known repeat.
        let (Some(start), Some(end)) = (line("start_line"), line("end_line")) else {
            return false;
        };
        let total = file.total;
        // Only a file that is empty is kept with no lines.
        if total == 0 {
            return true;
        }
        // A read of a large file with no range returns its head and tail,
        // lines this code does not guess: it is seen when the file is whole.
        let clamp = |n: i64| usize::try_from(n.max(1)).unwrap_or(usize::MAX).min(total);
        let (from, to) = (start.map_or(1, clamp), end.map_or(total, clamp));
        to < from || file.has(from, to)
    }

    /// Take what a gathering call returned, as the result `owner`, into what
    /// the turn has seen, and say whether any of it was new.
    fn take_in(&mut self, call: Call<'_>, result: &str, owner: Owner) -> bool {
        if call.tool == Some(ToolIdentity::Read) {
            if let (Some(path), Some((data, is_dir))) = (path_arg(call.args), served(result)) {
                let key = call.key(path);
                return if is_dir {
                    self.take_in_listing(&key, &data, owner)
                } else {
                    self.take_in_read(key, call.stamp(path), &data, owner)
                };
            }
        }
        let mut new = false;
        for line in found_lines(result) {
            new |= self.lines.insert(hash_of(&line), owner).is_none();
        }
        new
    }

    /// A directory's listing: each entry is a place under the directory, so
    /// the same layout under another directory (a sibling crate's `src`) is
    /// new.
    fn take_in_listing(&mut self, key: &str, data: &Value, owner: Owner) -> bool {
        let excerpt = data.get("excerpt").and_then(Value::as_str).unwrap_or("");
        let mut new = false;
        for entry in excerpt
            .lines()
            .map(str::trim)
            .filter(|error| !error.is_empty())
        {
            new |= self
                .lines
                .insert(hash_of(&format!("{key}/{entry}")), owner)
                .is_none();
        }
        new
    }

    /// What a `read` of the file `key` returned: new when the file was not
    /// read before or a line it holds was not returned before, or the file
    /// is no longer what it was (its length, its size on disk, the time it
    /// was written or the text of a line differ), and what was seen of it is
    /// forgotten. A read that served no line (a file too large to open at
    /// all) is kept of nothing, and an empty file is kept as one.
    fn take_in_read(
        &mut self,
        key: String,
        stamp: Option<Stamp>,
        data: &Value,
        owner: Owner,
    ) -> bool {
        let excerpt = data.get("excerpt").and_then(Value::as_str).unwrap_or("");
        let count = |field: &str| {
            data.get(field)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0)
        };
        let (total, bytes) = (count("lines"), count("bytes"));
        let returned = numbered_lines(excerpt);
        if returned.is_empty() && !(total == 0 && bytes == 0) {
            return false;
        }
        let Self { files, lines } = self;
        let prior = files.get(&key);
        let changed = prior.is_some_and(|file| {
            file.total != total
                || file.bytes != bytes
                || file.stamp != stamp
                || returned.iter().any(|(n, text)| {
                    file.lines
                        .get(n)
                        .is_some_and(|(seen, _)| *seen != hash_of(text))
                })
        });
        let mut new = changed || prior.is_none();
        let file = files.entry(key).or_default();
        if changed {
            file.lines.clear();
        }
        file.total = total;
        file.bytes = bytes;
        file.stamp = stamp;
        for (number, text) in &returned {
            let hash = hash_of(text);
            let before = file.lines.insert(*number, (hash, owner));
            new |= before.map(|(seen, _)| seen) != Some(hash);
            let text = text.trim();
            if !text.is_empty() {
                lines.insert(hash_of(text), owner);
            }
        }
        new
    }

    /// Forget what the result `owner` was the last to return.
    fn forget(&mut self, owner: Owner) {
        for file in self.files.values_mut() {
            file.lines.retain(|_, (_, last)| *last != owner);
        }
        self.lines.retain(|_, last| *last != owner);
    }
}

#[cfg(test)]
mod tests;
