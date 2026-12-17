//! Bringing the index up to the logs: what to do with each log, reading
//! it from where its row stopped or whole, and writing what changed.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rusqlite::{params, Connection, OptionalExtension as _, TransactionBehavior};

use super::{now_ns, Failure, Known, Row, Shared, Write, FENCE, SUMMARY_COLUMNS};
use crate::store::log::Head;
use crate::store::scan::{scan_logs, stat_log, FileStat};
use crate::store::summary::{saved_ns, Roles, Summary};

/// What to do with a log, from its stat and its row's.
enum Plan {
    /// The same file, length and modified time, and the row written well
    /// after that time: nothing to read.
    Skip,
    /// The same file, longer, or as long while its row was written too soon
    /// after its modified time to trust (a change of the same length may
    /// not show in the stat): read on from the row once its head and fence
    /// hold, and the row written again with a newer read time, unless the
    /// read found nothing new and that time would leave the row as fresh
    /// ([`only_read_again`]); a fence that no longer holds replays it whole.
    Tail,
    /// Another file, a shorter one, one changed without growing since a row
    /// that could be trusted (an append always grows a log, so it was
    /// written over), or none indexed: replay it whole.
    Full,
}

fn plan(now: FileStat, known: Option<Known>, grain_ns: i64) -> Plan {
    let Some(was) = known else {
        return Plan::Full;
    };
    let fresh = was.stat.mtime_ns.saturating_add(grain_ns) > was.indexed_at_ns;
    if was.stat == now && !fresh {
        return Plan::Skip;
    }
    let same = was.stat.same_file(&now);
    if same && (now.len > was.stat.len || (now.len == was.stat.len && fresh)) {
        return Plan::Tail;
    }
    Plan::Full
}

/// Bring every row up to the logs in the store: rows of logs that changed
/// are read again, rows of logs that are gone dropped, logs with no row
/// replayed whole.
pub(super) fn sync_all(conn: &mut Connection, shared: &Shared) -> Result<(), Failure> {
    let logs = scan_logs(&shared.dir)?;
    let known = known_rows(conn)?;
    let grain = shared.grain_ns.load(Ordering::Relaxed);
    let mut writes = Vec::new();
    for log in &logs {
        let was = match plan(log.stat, known.get(&log.id).copied(), grain) {
            Plan::Skip => continue,
            Plan::Tail => load_row(conn, &log.id)?,
            Plan::Full => None,
        };
        let read = read_log(shared, &log.id, &log.path, was.as_ref());
        if !only_read_again(was.as_ref(), &read, grain) {
            writes.push((log.id.clone(), read));
        }
    }
    let present: HashSet<&str> = logs.iter().map(|log| log.id.as_str()).collect();
    for id in known.keys() {
        if !present.contains(id.as_str()) {
            writes.push((id.clone(), Write::Gone));
        }
    }
    write(conn, shared, writes)
}

/// Bring the row of the log saved under `id` up to date, and return its
/// summary.
pub(super) fn sync_one(
    conn: &mut Connection,
    shared: &Shared,
    id: &str,
) -> Result<Option<Summary>, Failure> {
    let path = log_path(&shared.dir, id);
    let row = load_row(conn, id)?;
    let Some(stat) = stat_log(&path) else {
        if row.is_some() {
            write(conn, shared, vec![(id.to_string(), Write::Gone)])?;
        }
        return Ok(None);
    };
    let known = row.as_ref().map(|row| Known {
        stat: row.stat,
        indexed_at_ns: row.indexed_at_ns,
    });
    let grain = shared.grain_ns.load(Ordering::Relaxed);
    let was = match plan(stat, known, grain) {
        Plan::Skip => return Ok(row.map(|row| row.summary)),
        Plan::Tail => row,
        Plan::Full => None,
    };
    let read = read_log(shared, id, &path, was.as_ref());
    let summary = match &read {
        Write::Put(row) => Some(row.summary.clone()),
        Write::Gone | Write::Drop => None,
    };
    if !only_read_again(was.as_ref(), &read, grain) {
        write(conn, shared, vec![(id.to_string(), read)])?;
    }
    Ok(summary)
}

/// Whether `read`, a log read on from its row `was`, says nothing the row
/// does not (the whole row the same but its read time) while its read time
/// still falls within `grain_ns` of the log's modified time. Such a row is
/// not written: writing it would only move its read time and leave it as
/// fresh, so every sync would write it again until the window passed. Left
/// as it is, the next sync reads the log's tail again (often nothing), and
/// the first to read it past the window writes it once, after which it is
/// skipped.
fn only_read_again(was: Option<&Row>, read: &Write, grain_ns: i64) -> bool {
    let (Some(was), Write::Put(now)) = (was, read) else {
        return false;
    };
    // Every field named, so a new one cannot be left out of the comparison.
    let Row {
        summary,
        stat,
        indexed_at_ns,
        indexed_to,
        fence,
        head,
    } = now.as_ref();
    stat.mtime_ns.saturating_add(grain_ns) > *indexed_at_ns
        && *summary == was.summary
        && *stat == was.stat
        && *indexed_to == was.indexed_to
        && *fence == was.fence
        && *head == was.head
}

fn log_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jsonl"))
}

/// Read the log at `path` into a row: on from `resumed` when it is a row of
/// this same file, the file no shorter, its first bytes still the row's head
/// and the bytes before its `indexed_to` still its fence; else whole. Only
/// whole lines are folded (and a last line with no newline when it reads
/// whole), so a line still being written is read once it is complete.
fn read_log(shared: &Shared, id: &str, path: &Path, resumed: Option<&Row>) -> Write {
    match try_read_log(shared, id, path, resumed) {
        Ok(Some(row)) => Write::Put(Box::new(row)),
        Ok(None) => Write::Gone,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Write::Gone,
        Err(error) => {
            tracing::debug!(session.id = %id, %error, "a session log could not be read for the index");
            Write::Drop
        }
    }
}

fn try_read_log(
    shared: &Shared,
    id: &str,
    path: &Path,
    resumed: Option<&Row>,
) -> std::io::Result<Option<Row>> {
    // Never through a link, as every reader of a log.
    if stat_log(path).is_none() {
        return Ok(None);
    }
    let mut file = File::open(path)?;
    // Taken before the stat: a change after it may be missed by the stat,
    // and a modified time this close says so ([`plan`]).
    let indexed_at_ns = now_ns();
    let stat = FileStat::of(&file.metadata()?);
    let head = read_range(&mut file, 0, (FENCE as u64).min(stat.len))?;
    let mut tail = None;
    if let Some(row) = resumed {
        if row.stat.same_file(&stat)
            && stat.len >= row.stat.len
            && row.indexed_to <= stat.len
            && row.fence.len() as u64 <= row.indexed_to
            && head.starts_with(&row.head)
        {
            let fence_at = row.indexed_to - row.fence.len() as u64;
            let bytes = read_range(&mut file, fence_at, stat.len)?;
            let kept = row.fence.len();
            if bytes.len() >= kept && bytes[..kept] == row.fence[..] {
                tail = Some((row.summary.clone(), fence_at, bytes, kept));
            }
        }
    }
    let (mut summary, base, bytes, skip) = if let Some(tail) = tail {
        shared.tail.fetch_add(1, Ordering::Relaxed);
        tail
    } else {
        shared.full.fetch_add(1, Ordering::Relaxed);
        let bytes = read_range(&mut file, 0, stat.len)?;
        (Summary::default(), 0, bytes, 0)
    };
    let end = skip + consume(&mut summary, id, &bytes[skip..]);
    Ok(Some(Row {
        summary,
        stat,
        indexed_at_ns,
        indexed_to: base + end as u64,
        fence: bytes[end.saturating_sub(FENCE)..end].to_vec(),
        head,
    }))
}

/// The bytes of `file` from `from` to `to` (fewer when it is shorter now).
fn read_range(file: &mut File, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::with_capacity(usize::try_from(to.saturating_sub(from)).unwrap_or(0));
    file.take(to.saturating_sub(from)).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Fold the lines of `bytes` into `summary`, and say how many bytes were
/// folded: every line a newline ends, and a last one without when it reads
/// as a whole record.
fn consume(summary: &mut Summary, session: &str, bytes: &[u8]) -> usize {
    let mut consumed = 0;
    for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
        if let Some(line) = piece.strip_suffix(b"\n") {
            summary.feed(session, &String::from_utf8_lossy(line));
        } else if !summary.feed_whole(session, &String::from_utf8_lossy(piece)) {
            break;
        }
        consumed += piece.len();
    }
    consumed
}

/// Apply a sync's writes in one transaction; with none (every log skipped
/// or only read again), no transaction is begun.
fn write(
    conn: &mut Connection,
    shared: &Shared,
    writes: Vec<(String, Write)>,
) -> Result<(), Failure> {
    if writes.is_empty() {
        return Ok(());
    }
    let dir = shared.dir.as_path();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Rows put or deleted, counted once they are committed.
    let mut changed = 0;
    {
        let mut put = tx.prepare(
            "INSERT OR REPLACE INTO sessions (
                id, head_id, has_head, created, cwd, model, saved_at, saved_ns, roles,
                first_title, given_title, archived, pinned,
                log_len, log_mtime_ns, log_dev, log_ino, indexed_at_ns, indexed_to, fence, head
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
        )?;
        let mut drop = tx.prepare("DELETE FROM sessions WHERE id = ?1")?;
        for (id, write) in &writes {
            match write {
                Write::Put(row) => {
                    let summary = &row.summary;
                    let head = summary.head.as_ref();
                    changed += put.execute(params![
                        id,
                        head.map_or("", |head| head.id.as_str()),
                        head.is_some(),
                        head.map_or("", |head| head.at.as_str()),
                        summary.cwd,
                        summary.model,
                        summary.saved_at,
                        saved_ns(summary.saved_at.as_deref()),
                        summary.messages.roles,
                        summary.messages.first_title,
                        summary.title,
                        summary.archived,
                        summary.pinned.map(|pinned| pinned as i64),
                        row.stat.len as i64,
                        row.stat.mtime_ns,
                        row.stat.dev as i64,
                        row.stat.ino as i64,
                        row.indexed_at_ns,
                        row.indexed_to as i64,
                        row.fence,
                        row.head,
                    ])?;
                }
                Write::Gone if stat_log(&log_path(dir, id)).is_some() => {}
                Write::Gone | Write::Drop => {
                    changed += drop.execute([id])?;
                }
            }
        }
    }
    tx.commit()?;
    shared.written.fetch_add(changed, Ordering::Relaxed);
    Ok(())
}

/// What a sync needs of every row before reading any log, by id.
fn known_rows(conn: &Connection) -> rusqlite::Result<HashMap<String, Known>> {
    let mut statement = conn.prepare(
        "SELECT id, log_len, log_mtime_ns, log_dev, log_ino, indexed_at_ns FROM sessions",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                Known {
                    stat: stat_at(row, 1)?,
                    indexed_at_ns: row.get(5)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    Ok(rows)
}

/// The whole row of `id`, when there is one.
fn load_row(conn: &Connection, id: &str) -> rusqlite::Result<Option<Row>> {
    let sql = format!(
        "SELECT {SUMMARY_COLUMNS}, log_len, log_mtime_ns, log_dev, log_ino, \
         indexed_at_ns, indexed_to, fence, head FROM sessions WHERE id = ?1"
    );
    conn.query_row(&sql, [id], |row| {
        Ok(Row {
            summary: summary_at(row, 0)?,
            stat: stat_at(row, 11)?,
            indexed_at_ns: row.get(15)?,
            indexed_to: row.get::<_, i64>(16)? as u64,
            fence: row.get(17)?,
            head: row.get(18)?,
        })
    })
    .optional()
}

/// A file stat from four columns starting at `at`.
fn stat_at(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<FileStat> {
    Ok(FileStat {
        len: row.get::<_, i64>(at)? as u64,
        mtime_ns: row.get(at + 1)?,
        dev: row.get::<_, i64>(at + 2)? as u64,
        ino: row.get::<_, i64>(at + 3)? as u64,
    })
}

/// A summary from [`SUMMARY_COLUMNS`] starting at `at`: the fold as it was
/// left, to go on from.
pub(super) fn summary_at(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Summary> {
    let head_id: String = row.get(at)?;
    let has_head: bool = row.get(at + 1)?;
    let created: String = row.get(at + 2)?;
    let cwd: String = row.get(at + 3)?;
    let model: String = row.get(at + 4)?;
    Ok(Summary {
        // A summary reads only the head's id and that there is one; the
        // fold reads only that there is one.
        head: has_head.then(|| Head {
            id: head_id,
            at: created,
            cwd: cwd.clone(),
            model: model.clone(),
        }),
        messages: Roles {
            roles: row.get(at + 6)?,
            first_title: row.get(at + 7)?,
        },
        saved_at: row.get(at + 5)?,
        model,
        cwd,
        title: row.get(at + 8)?,
        archived: row.get(at + 9)?,
        pinned: row
            .get::<_, Option<i64>>(at + 10)?
            .map(|pinned| pinned as u64),
    })
}
