//! SQLite connection management: the only place that applies PRAGMAs or opens
//! `rusqlite::Connection`s (DATABASE_SCHEMA.md §1.1).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::{DbError, DbResult};
use crate::migration::{
    backup_database, migrate, schema_version, LATEST_SCHEMA_VERSION, MIGRATIONS,
};

pub struct Db {
    pub(crate) conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Db {
    /// Open (creating if needed) the read-write database used by the single DB
    /// writer. Applies connection PRAGMAs, sets WAL, runs migrations (backing
    /// up before upgrading), and seeds the `local` provider.
    pub fn open_write(path: &Path, backup_dir: Option<&Path>) -> DbResult<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(path, flags)?;
        apply_common_pragmas(&conn, false)?;
        // Database-level persistent setting; assert it took effect.
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(DbError::Backup(format!(
                "journal_mode did not switch to WAL (got {mode})"
            )));
        }
        conn.pragma_update(None, "wal_autocheckpoint", 1000)?;
        migrate(&mut conn, MIGRATIONS, backup_dir)?;
        seed_local_provider(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: Some(path.to_path_buf()),
        })
    }

    /// In-memory database for unit tests. WAL is not applicable to `:memory:`.
    pub fn open_in_memory() -> DbResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        apply_common_pragmas(&conn, false)?;
        migrate(&mut conn, MIGRATIONS, None)?;
        seed_local_provider(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: None,
        })
    }

    /// Read-only connection (`query_only=ON`, no migrations, no writes).
    pub fn open_read_only(path: &Path) -> DbResult<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        apply_common_pragmas(&conn, true)?;
        let version = schema_version(&conn)?;
        if version != LATEST_SCHEMA_VERSION {
            return Err(DbError::SchemaNotReady {
                found: version,
                expected: LATEST_SCHEMA_VERSION,
            });
        }
        Ok(Self {
            conn: Mutex::new(conn),
            path: Some(path.to_path_buf()),
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn schema_version(&self) -> DbResult<i64> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        schema_version(&conn)
    }

    pub fn backup_to(&self, destination: &Path) -> DbResult<()> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        backup_database(&conn, destination)
    }

    pub(crate) fn lock(&self) -> DbResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| DbError::LockPoisoned)
    }
}

fn apply_common_pragmas(conn: &Connection, read_only: bool) -> DbResult<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "cache_size", -16000)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    if read_only {
        conn.pragma_update(None, "query_only", "ON")?;
    }
    Ok(())
}

fn seed_local_provider(conn: &Connection) -> DbResult<()> {
    let now = crate::migration::now_ms();
    conn.execute(
        "INSERT OR IGNORE INTO providers(id, kind, display_name, enabled, config_json, created_at, updated_at)
         VALUES ('local', 'local', 'Local Music', 1, '{}', ?1, ?1)",
        [now],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lyrion-db-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_connection_applies_all_pragmas_and_seeds_local_provider() {
        let dir = temp_dir("pragmas");
        let path = dir.join("lyrion.db");
        let db = Db::open_write(&path, Some(&dir.join("backups"))).unwrap();
        let conn = db.lock().unwrap();
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(journal.to_lowercase(), "wal");
        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 1); // NORMAL
        let timeout: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(timeout, 5000);
        let cache: i64 = conn
            .query_row("PRAGMA cache_size", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cache, -16000);
        let temp: i64 = conn
            .query_row("PRAGMA temp_store", [], |r| r.get(0))
            .unwrap();
        assert_eq!(temp, 2); // MEMORY
        let query_only: i64 = conn
            .query_row("PRAGMA query_only", [], |r| r.get(0))
            .unwrap();
        assert_eq!(query_only, 0);
        let provider: (String, String, i64) = conn
            .query_row(
                "SELECT id, kind, enabled FROM providers WHERE id='local'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(provider, ("local".into(), "local".into(), 1));
        drop(conn);
        assert_eq!(db.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn read_only_connection_enforces_query_only_and_schema_version() {
        let dir = temp_dir("readonly");
        let path = dir.join("lyrion.db");
        {
            let db = Db::open_write(&path, Some(&dir.join("backups"))).unwrap();
            // Create non-migrated extra state for read-only check.
            drop(db);
        }
        let ro = Db::open_read_only(&path).unwrap();
        let conn = ro.lock().unwrap();
        let query_only: i64 = conn
            .query_row("PRAGMA query_only", [], |r| r.get(0))
            .unwrap();
        assert_eq!(query_only, 1);
        assert!(conn
            .execute(
                "INSERT INTO app_settings(key, value_json, updated_at) VALUES('a','{}',1)",
                [],
            )
            .is_err());
        drop(conn);
        drop(ro);

        // An unmigrated file is rejected by read-only open.
        let other = dir.join("empty.db");
        let conn = Connection::open(&other).unwrap();
        conn.execute_batch("CREATE TABLE t(x);").unwrap();
        drop(conn);
        assert!(matches!(
            Db::open_read_only(&other),
            Err(DbError::SchemaNotReady {
                found: 0,
                expected: 1
            })
        ));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn backup_to_produces_consistent_copy() {
        let dir = temp_dir("backup");
        let path = dir.join("lyrion.db");
        let dest = dir.join("manual-backup.db");
        let db = Db::open_write(&path, None).unwrap();
        db.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_settings(key, value_json, updated_at) VALUES('k','{\"x\":1}',1)",
                [],
            )
            .unwrap();
        db.backup_to(&dest).unwrap();
        let backup = Connection::open(&dest).unwrap();
        let value: String = backup
            .query_row(
                "SELECT value_json FROM app_settings WHERE key='k'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(value, "{\"x\":1}");
        let integrity: String = backup
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(integrity.to_lowercase(), "ok");
        drop(backup);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }
}
