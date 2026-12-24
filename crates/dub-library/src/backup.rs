//! Copies of the library, and the way back to one.
//!
//! Every cue, grid and crate a DJ made lives in one SQLite file. Dub
//! copies it into `Backups/` beside it: once on each day it is used,
//! before a new version upgrades it, before missing tracks are removed,
//! and before a restore replaces it. Each kind keeps its newest few, so a
//! busy evening of one kind never pushes out another's.
//!
//! A copy is made by SQLite itself (`VACUUM INTO`) over a connection of
//! its own: a consistent snapshot, write-ahead log included, while the
//! app goes on reading and writing. It gets its name only once it is
//! whole.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};

use crate::error::{LibraryError, Result};
use crate::schema::{on_disk_version, SCHEMA_VERSION};

/// The folder beside the library that holds its copies.
const BACKUPS_SUBDIR: &str = "Backups";

/// Why a copy was made. In its file name, and each keeps its own count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupReason {
    /// The first use of a day.
    Daily,
    /// Before a newer Dub changes the file's layout.
    Upgrade,
    /// Before missing tracks are removed.
    Removal,
    /// Before a restore replaces the library.
    Restore,
}

impl BackupReason {
    const ALL: [Self; 4] = [Self::Daily, Self::Upgrade, Self::Removal, Self::Restore];

    /// The word in the file name.
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Upgrade => "before-upgrade",
            Self::Removal => "before-remove",
            Self::Restore => "before-restore",
        }
    }

    fn keep(self) -> usize {
        match self {
            Self::Daily => 5,
            Self::Removal => 3,
            Self::Upgrade | Self::Restore => 2,
        }
    }
}

/// One copy on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryBackup {
    /// The copy, a library file of its own.
    pub path: PathBuf,
    /// Why it was made.
    pub reason: BackupReason,
    /// When, in unix seconds.
    pub taken_at: i64,
    /// Its size in bytes.
    pub size_bytes: u64,
}

fn backups_dir(db: &Path) -> PathBuf {
    db.with_file_name(BACKUPS_SUBDIR)
}

/// The copies of `db`, newest first. Empty when there are none.
#[must_use]
pub fn list_backups(db: &Path) -> Vec<LibraryBackup> {
    let Ok(entries) = std::fs::read_dir(backups_dir(db)) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, LibraryBackup)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let reason = BackupReason::ALL
                .into_iter()
                .find(|r| name.ends_with(&format!(" {}.sqlite", r.tag())))?;
            let meta = entry.metadata().ok()?;
            let written = meta.modified().ok()?;
            let taken_at = written.duration_since(UNIX_EPOCH).ok()?;
            let backup = LibraryBackup {
                reason,
                taken_at: i64::try_from(taken_at.as_secs()).ok()?,
                size_bytes: meta.len(),
                path,
            };
            Some((written, backup))
        })
        .collect();
    // Finer than a second, or two copies made in one would be pruned in
    // the wrong order; the name settles it on a disk that rounds.
    found.sort_by(|(at_a, a), (at_b, b)| (at_b, &b.path).cmp(&(at_a, &a.path)));
    found.into_iter().map(|(_, backup)| backup).collect()
}

/// Copy the library at `db`. `None` when there is nothing to do: no
/// tracks in it yet — an empty library must never push a full one out —
/// or, for [`BackupReason::Daily`], a copy from today.
///
/// # Errors
/// The copy could not be written, or the library could not be read. The
/// copies there were stay.
pub fn back_up(db: &Path, reason: BackupReason) -> Result<Option<LibraryBackup>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|e| LibraryError::sqlite("backup_open", e))?;
    let tracks: i64 = conn
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
        .map_err(|e| LibraryError::sqlite("backup_count", e))?;
    if tracks == 0 {
        return Ok(None);
    }
    let stamp: String = conn
        .query_row(
            "SELECT strftime('%Y-%m-%d %H.%M.%S', 'now', 'localtime')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| LibraryError::sqlite("backup_stamp", e))?;
    let today = stamp.split(' ').next().unwrap_or(&stamp).to_string();
    if reason == BackupReason::Daily
        && list_backups(db).iter().any(|b| {
            b.reason == reason
                && b.path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains(&today))
        })
    {
        return Ok(None);
    }

    let dir = backups_dir(db);
    std::fs::create_dir_all(&dir).map_err(|e| LibraryError::io(&dir, e))?;
    let path = free_name(&dir, &stamp, reason.tag());
    let partial = path.with_extension("partial");
    remove_if_there(&partial)?;
    conn.execute("VACUUM INTO ?1", params![partial.to_string_lossy()])
        .map_err(|e| LibraryError::sqlite("backup_copy", e))?;
    std::fs::rename(&partial, &path).map_err(|e| LibraryError::io(&path, e))?;

    let copies = list_backups(db);
    for old in copies
        .iter()
        .filter(|b| b.reason == reason)
        .skip(reason.keep())
    {
        // One that will not go is one copy too many, not a failed backup.
        let _ = std::fs::remove_file(&old.path);
    }
    Ok(copies.into_iter().find(|b| b.path == path))
}

/// Put the library at `db` back to `backup`. What was there is copied
/// first; one too damaged to copy is kept as it is, as `… damaged.sqlite`.
/// No [`crate::Library`] may have `db` open.
///
/// # Errors
/// `backup` is not a library this version can open, or a file could not
/// be written. `db` is then as it was.
pub fn restore_backup(db: &Path, backup: &Path) -> Result<()> {
    check_is_a_library(backup)?;
    let fresh = db.with_extension("restoring");
    remove_if_there(&fresh)?;
    std::fs::copy(backup, &fresh).map_err(|e| LibraryError::io(&fresh, e))?;

    let log_files = ["-wal", "-shm"].map(|suffix| {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    });
    if db.exists() && back_up(db, BackupReason::Restore).is_err() {
        let dir = backups_dir(db);
        std::fs::create_dir_all(&dir).map_err(|e| LibraryError::io(&dir, e))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let aside = free_name(&dir, &format!("{now}"), "damaged");
        std::fs::copy(db, &aside).map_err(|e| LibraryError::io(&aside, e))?;
        for (log, suffix) in log_files.iter().zip(["-wal", "-shm"]) {
            if log.exists() {
                let mut to = aside.as_os_str().to_owned();
                to.push(suffix);
                let to = PathBuf::from(to);
                std::fs::copy(log, &to).map_err(|e| LibraryError::io(&to, e))?;
            }
        }
    }
    // The old library's log must not be read into the new file. Copied
    // above either way, and gone already after a clean close.
    for log in &log_files {
        remove_if_there(log)?;
    }
    std::fs::rename(&fresh, db).map_err(|e| LibraryError::io(db, e))
}

fn check_is_a_library(path: &Path) -> Result<()> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| LibraryError::sqlite("restore_open", e))?;
    let found = on_disk_version(&conn)?.unwrap_or(0);
    if found > SCHEMA_VERSION {
        return Err(LibraryError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    conn.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get::<_, i64>(0))
        .map_err(|e| LibraryError::sqlite("restore_check", e))?;
    Ok(())
}

/// `library <stamp> <tag>.sqlite`, numbered when that is taken.
fn free_name(dir: &Path, stamp: &str, tag: &str) -> PathBuf {
    let first = dir.join(format!("library {stamp} {tag}.sqlite"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("library {stamp}-{n} {tag}.sqlite")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

fn remove_if_there(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(LibraryError::io(path, e)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Library;

    fn library_with(db: &Path, tracks: usize) -> Library {
        let lib = Library::open_at(db).unwrap();
        for _ in 0..tracks {
            lib.insert_track(&uuid::Uuid::new_v4().to_string(), None, Some(1_000), None)
                .unwrap();
        }
        lib
    }

    fn tracks_in(db: &Path) -> i64 {
        Connection::open(db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .unwrap()
    }

    fn of(db: &Path, reason: BackupReason) -> Vec<LibraryBackup> {
        let mut all = list_backups(db);
        all.retain(|b| b.reason == reason);
        all
    }

    #[test]
    fn a_day_gets_one_copy_with_everything_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        // Open while it is copied, its tracks still in the log.
        let lib = library_with(&db, 3);
        let made = back_up(&db, BackupReason::Daily).unwrap().expect("a copy");
        assert_eq!(tracks_in(&made.path), 3);
        lib.insert_track("later", None, Some(1_000), None).unwrap();
        assert!(back_up(&db, BackupReason::Daily).unwrap().is_none());
        assert_eq!(list_backups(&db), vec![made]);
    }

    #[test]
    fn an_empty_library_is_never_copied() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        let _lib = library_with(&db, 0);
        assert!(back_up(&db, BackupReason::Daily).unwrap().is_none());
        assert!(list_backups(&db).is_empty());
    }

    #[test]
    fn each_kind_keeps_its_newest_and_leaves_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        let lib = library_with(&db, 1);
        let daily = back_up(&db, BackupReason::Daily).unwrap().expect("a copy");
        for n in 0..5 {
            lib.insert_track(&format!("t{n}"), None, Some(1_000), None)
                .unwrap();
            back_up(&db, BackupReason::Removal)
                .unwrap()
                .expect("a copy");
        }
        let kept = of(&db, BackupReason::Removal);
        assert_eq!(kept.len(), 3);
        let mut held: Vec<i64> = kept.iter().map(|b| tracks_in(&b.path)).collect();
        held.sort_unstable();
        assert_eq!(held, vec![4, 5, 6], "not the newest three");
        assert_eq!(of(&db, BackupReason::Daily), vec![daily]);
    }

    #[test]
    fn a_restore_brings_the_tracks_back_and_can_itself_be_undone() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        let lib = library_with(&db, 3);
        let good = back_up(&db, BackupReason::Daily).unwrap().expect("a copy");
        lib.insert_track("fourth", None, Some(1_000), None).unwrap();
        drop(lib);

        restore_backup(&db, &good.path).unwrap();
        drop(Library::open_at(&db).unwrap());
        assert_eq!(tracks_in(&db), 3);
        let undo = of(&db, BackupReason::Restore);
        assert_eq!(undo.len(), 1);
        assert_eq!(tracks_in(&undo[0].path), 4);
        assert!(good.path.exists(), "a restore spends the copy");
    }

    #[test]
    fn a_damaged_library_is_set_aside_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        drop(library_with(&db, 3));
        let good = back_up(&db, BackupReason::Daily).unwrap().expect("a copy");
        std::fs::write(&db, b"not a library any more").unwrap();
        assert!(Library::open_at(&db).is_err());

        restore_backup(&db, &good.path).unwrap();
        drop(Library::open_at(&db).unwrap());
        assert_eq!(tracks_in(&db), 3);
        let aside = std::fs::read_dir(dir.path().join(BACKUPS_SUBDIR))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with("damaged.sqlite"))
            .expect("the damaged file is kept");
        assert_eq!(
            std::fs::read(aside.path()).unwrap(),
            b"not a library any more"
        );
    }

    #[test]
    fn something_that_is_no_library_is_refused_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        drop(library_with(&db, 2));
        let wrong = dir.path().join("wrong.sqlite");
        std::fs::write(&wrong, b"a text file").unwrap();
        assert!(restore_backup(&db, &wrong).is_err());
        assert_eq!(tracks_in(&db), 2);
    }

    #[test]
    fn an_upgrade_copies_the_library_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite");
        drop(library_with(&db, 2));
        assert!(list_backups(&db).is_empty(), "nothing to upgrade yet");
        let older = SCHEMA_VERSION - 1;
        Connection::open(&db)
            .unwrap()
            .execute("UPDATE schema_version SET version = ?1", params![older])
            .unwrap();
        // Whether this migration can run twice is not the point here.
        let _ = Library::open_at(&db);
        let copies = of(&db, BackupReason::Upgrade);
        assert_eq!(copies.len(), 1);
        let copy = Connection::open(&copies[0].path).unwrap();
        assert_eq!(on_disk_version(&copy).unwrap(), Some(older));
        assert_eq!(tracks_in(&copies[0].path), 2);
    }
}
