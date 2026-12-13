//! The index's one table, and what an index of another version or shape
//! gets.

use std::collections::HashSet;

use rusqlite::{Connection, TransactionBehavior};

/// The schema this build reads and writes (`PRAGMA user_version`). Bump when
/// a column changes: an older index is dropped and rebuilt from the logs, and
/// a newer one is left as it is for the build that wrote it.
pub(super) const VERSION: i64 = 1;

/// One row a log, keyed by the id it is stored under. The summary columns
/// are what the fold left (`summary::Summary`): `roles` one character a
/// message, `given_title` the name as written and `pinned` the pin as the
/// records leave it (an archived session reads as unpinned). The file
/// columns say which bytes of which file the row covers: `indexed_to` is the
/// offset after the last whole line read, `fence` the (at most 64) bytes
/// that end there and `head` the log's first (at most 64) bytes, so a log
/// cut, rewritten in place or made again is told from one that grew;
/// `indexed_at_ns` is when the log was read, so a modified time too close to
/// it is not trusted. `saved_ns` is `saved_at` in nanoseconds for ordering,
/// `NULL` when it does not read; `head_id` is `''` for a log with no
/// `session` record (`has_head = 0`), which is indexed but never listed.
const CREATE: &str = "
CREATE TABLE sessions (
    id            TEXT PRIMARY KEY NOT NULL,
    head_id       TEXT NOT NULL,
    has_head      INTEGER NOT NULL,
    cwd           TEXT NOT NULL,
    model         TEXT NOT NULL,
    created       TEXT NOT NULL,
    saved_at      TEXT,
    saved_ns      INTEGER,
    roles         TEXT NOT NULL,
    first_title   TEXT,
    given_title   TEXT,
    archived      INTEGER NOT NULL,
    pinned        INTEGER,
    log_len       INTEGER NOT NULL,
    log_mtime_ns  INTEGER NOT NULL,
    log_dev       INTEGER NOT NULL,
    log_ino       INTEGER NOT NULL,
    indexed_at_ns INTEGER NOT NULL,
    indexed_to    INTEGER NOT NULL,
    fence         BLOB NOT NULL,
    head          BLOB NOT NULL
);
CREATE INDEX sessions_by_save ON sessions (saved_ns IS NULL, saved_ns DESC, head_id, id);
CREATE INDEX sessions_pinned ON sessions (pinned, id) WHERE pinned IS NOT NULL;
";

/// The columns [`CREATE`] makes, in order: an index of this version with
/// any other is rebuilt.
const COLUMNS: &[&str] = &[
    "id",
    "head_id",
    "has_head",
    "cwd",
    "model",
    "created",
    "saved_at",
    "saved_ns",
    "roles",
    "first_title",
    "given_title",
    "archived",
    "pinned",
    "log_len",
    "log_mtime_ns",
    "log_dev",
    "log_ino",
    "indexed_at_ns",
    "indexed_to",
    "fence",
    "head",
];

/// The indexes [`CREATE`] makes.
const INDEXES: &[&str] = &["sessions_by_save", "sessions_pinned"];

/// What the index's version allows.
pub(super) enum Schema {
    /// This build's: read and write it.
    Ready,
    /// A newer build's: leave it untouched.
    Newer,
}

/// The version of the open index.
pub(super) fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

/// Whether the index holds the table, columns and indexes [`CREATE`] makes.
fn has_shape(conn: &Connection) -> rusqlite::Result<bool> {
    let columns: Vec<String> = {
        let mut statement = conn.prepare("SELECT name FROM pragma_table_info('sessions')")?;
        let names = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        names
    };
    if columns
        .iter()
        .map(String::as_str)
        .ne(COLUMNS.iter().copied())
    {
        return Ok(false);
    }
    let indexes: HashSet<String> = {
        let mut statement = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'sessions'",
        )?;
        let names = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        names
    };
    Ok(INDEXES.iter().all(|name| indexes.contains(*name)))
}

/// Make the index this build's: an older one, a new empty one, or one of
/// this version whose table is not the one [`CREATE`] makes, is dropped and
/// created again in one transaction, so a second process opening it at the
/// same moment finds it whole; a newer one is left as it is.
pub(super) fn prepare(conn: &mut Connection) -> rusqlite::Result<Schema> {
    match version(conn)? {
        newer if newer > VERSION => return Ok(Schema::Newer),
        VERSION if has_shape(conn)? => return Ok(Schema::Ready),
        _ => {}
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another process may have made it while this one waited for the lock.
    match version(&tx)? {
        newer if newer > VERSION => return Ok(Schema::Newer),
        VERSION if has_shape(&tx)? => return Ok(Schema::Ready),
        _ => {}
    }
    let tables: Vec<String> = {
        let mut statement = tx.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let names = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        names
    };
    for table in tables {
        tx.execute_batch(&format!("DROP TABLE \"{}\";", table.replace('"', "\"\"")))?;
    }
    tx.execute_batch(CREATE)?;
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    Ok(Schema::Ready)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An index this build makes has the shape it checks, so it is never
    /// rebuilt at every open.
    #[test]
    fn a_new_index_has_the_shape_it_is_checked_for() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert!(!has_shape(&conn).unwrap());
        assert!(matches!(prepare(&mut conn).unwrap(), Schema::Ready));
        assert!(has_shape(&conn).unwrap());
        assert_eq!(version(&conn).unwrap(), VERSION);
    }
}
