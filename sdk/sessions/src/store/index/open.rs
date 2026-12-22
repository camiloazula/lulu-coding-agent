//! Opening the index: its file made owner-only before SQLite opens it, and
//! a damaged one put aside so the next open makes a new one.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::{schema, Failure, BUSY, CORRUPT_PREFIX, INDEX_FILE};
use crate::store::scan::{stat_log, FileStat};

/// The index open, and the file it was opened on.
type Opened = (Connection, Option<FileStat>);

/// Open the index in `dir`; `None` when a newer build wrote it. A file that
/// is not a sound database is put aside and a new one made.
pub(super) fn open(dir: &Path) -> Result<Option<Opened>, Failure> {
    // SQLite's no-follow refuses a link anywhere in the path (macOS's
    // `/var` is one), so the folder's own links are resolved first and only
    // the index's name is never followed.
    let path = dunce::canonicalize(dir)?.join(INDEX_FILE);
    create_private(&path)?;
    // The file checked: only this one is put aside if it is damaged.
    let file = stat_log(&path);
    match connect(&path) {
        Err(failure) if failure.is_corrupt() => {
            tracing::warn!(error = %failure, "the session index is damaged; rebuilding it from the logs");
            quarantine(dir, file)?;
            create_private(&path)?;
            let file = stat_log(&path);
            Ok(connect(&path)?.map(|conn| (conn, file)))
        }
        other => Ok(other?.map(|conn| (conn, file))),
    }
}

fn connect(path: &Path) -> Result<Option<Connection>, Failure> {
    // Never through a link at the path.
    let mut conn =
        Connection::open_with_flags(path, OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    conn.busy_timeout(BUSY)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(Failure::Damaged(check));
    }
    // Asked before anything is changed: a newer build's index is left as
    // it is, journal mode included.
    if schema::version(&conn)? > schema::VERSION {
        return Ok(None);
    }
    // WAL lets a list read while another process writes; a file system that
    // cannot hold one (a network home) keeps the rollback journal.
    let mode = conn.query_row("PRAGMA journal_mode = WAL", [], |row| {
        row.get::<_, String>(0)
    });
    if !matches!(&mode, Ok(mode) if mode.eq_ignore_ascii_case("wal")) {
        tracing::debug!(?mode, "the session index keeps the rollback journal");
    }
    conn.execute_batch("PRAGMA synchronous = NORMAL")?;
    match schema::prepare(&mut conn)? {
        schema::Schema::Ready => Ok(Some(conn)),
        schema::Schema::Newer => Ok(None),
    }
}

/// Make the index's file owner-only (`0600`) before SQLite opens it, never
/// through a link: a missing one is made so, and an existing one (and its
/// `-wal`, `-shm` and `-journal`) loses any group or other permission.
/// SQLite gives the files it makes beside it the index's mode.
fn create_private(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(std::io::Error::other(
                "the session index is a link; it is not followed",
            ))
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(path) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    for suffix in ["", "-wal", "-shm", "-journal"] {
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let file = PathBuf::from(name);
        let Ok(metadata) = std::fs::symlink_metadata(&file) else {
            continue;
        };
        let mode = metadata.permissions().mode() & 0o777;
        if metadata.is_file() && mode & 0o077 != 0 {
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode & 0o700));
        }
    }
    Ok(())
}

/// Put a damaged index aside: each of `index.sqlite`, `-wal`, `-shm` and
/// `-journal` renamed to `index.sqlite.corrupt-<time>` (with its suffix), so
/// the next open makes a new one; only while the file at the path is still
/// `damaged`, the one found damaged (another process may have put it aside
/// and made a new one already). Then the older sets go: the one just made
/// and the newest one there are kept.
pub(super) fn quarantine(dir: &Path, damaged: Option<FileStat>) -> std::io::Result<()> {
    let path = dir.join(INDEX_FILE);
    let still = match (damaged, stat_log(&path)) {
        (Some(damaged), Some(now)) => damaged.same_file(&now),
        // Where the file found damaged is not known, the one there is it.
        (None, Some(_)) => true,
        (_, None) => false,
    };
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string();
    if still {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let from = dir.join(format!("{INDEX_FILE}{suffix}"));
            if std::fs::symlink_metadata(&from).is_ok() {
                std::fs::rename(&from, dir.join(format!("{CORRUPT_PREFIX}{stamp}{suffix}")))?;
            }
        }
        tracing::warn!(dir = %dir.display(), "put the damaged session index aside");
    }
    // A set's stamp: its name after the prefix, up to its suffix.
    let stamp_of = |name: &str| -> Option<String> {
        let rest = name.strip_prefix(CORRUPT_PREFIX)?;
        Some(rest.split('-').next().unwrap_or(rest).to_string())
    };
    let names: Vec<String> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(CORRUPT_PREFIX))
        .collect();
    let newest = names.iter().filter_map(|name| stamp_of(name)).max();
    for name in &names {
        let set = stamp_of(name);
        if set.as_deref() != Some(stamp.as_str()) && set != newest {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
    Ok(())
}
