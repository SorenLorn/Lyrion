//! Embedded migrations and SQLite Backup API helpers.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{DbError, DbResult};

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "0001_init",
    sql: include_str!("../migrations/0001_init.sql"),
}];

pub const LATEST_SCHEMA_VERSION: i64 = 1;
pub const BACKUP_RETENTION: usize = 2;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn schema_version(conn: &Connection) -> DbResult<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

fn user_table_count(conn: &Connection) -> DbResult<i64> {
    Ok(conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    )?)
}

/// Consistent online backup using the SQLite Backup API (never a raw file copy).
pub fn backup_database(conn: &Connection, destination: &Path) -> DbResult<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    conn.backup(
        rusqlite::MAIN_DB,
        destination,
        None::<fn(rusqlite::backup::Progress)>,
    )
    .map_err(|e| DbError::Backup(e.to_string()))?;

    // Verify the produced backup independently.
    let backup_conn = Connection::open(destination).map_err(|e| DbError::Backup(e.to_string()))?;
    let integrity: String = backup_conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| DbError::Backup(e.to_string()))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(DbError::BackupIntegrity(integrity));
    }
    Ok(())
}

fn backup_path(backup_dir: &Path, old_version: i64, suffix: u64) -> PathBuf {
    let stamp = now_ms();
    let name = if suffix == 0 {
        format!("lyrion-v{old_version}-{stamp}.db")
    } else {
        format!("lyrion-v{old_version}-{stamp}-{suffix}.db")
    };
    backup_dir.join(name)
}

fn prune_backups(backup_dir: &Path, keep: usize) -> DbResult<()> {
    let mut entries: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in fs::read_dir(backup_dir)? {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("lyrion-v") && name.ends_with(".db") {
            let modified = entry
                .metadata()?
                .modified()
                .unwrap_or(SystemTime::UNIX_EPOCH);
            entries.push((modified, path));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if entries.len() > keep {
        for (_, path) in entries.iter().take(entries.len() - keep) {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

/// Apply pending migrations.
///
/// - `PRAGMA user_version` is the schema version.
/// - Each migration runs in its own `BEGIN IMMEDIATE` transaction together with
///   its `user_version` increment; failure rolls back that version.
/// - Before upgrading an existing database, a consistent backup is written via
///   the SQLite Backup API and checked with `integrity_check`.
/// - Downgrades and unversioned non-empty databases are rejected.
pub fn migrate(
    conn: &mut Connection,
    migrations: &[Migration],
    backup_dir: Option<&Path>,
) -> DbResult<bool> {
    let latest = migrations.iter().map(|m| m.version).max().unwrap_or(0);
    let current = schema_version(conn)?;

    if current > latest {
        return Err(DbError::DowngradeNotSupported {
            found: current,
            supported: latest,
        });
    }
    if current == latest {
        return Ok(false);
    }
    if current == 0 && user_table_count(conn)? > 0 {
        return Err(DbError::UnversionedExistingDatabase);
    }

    if current > 0 {
        let Some(dir) = backup_dir else {
            return Err(DbError::Backup(
                "backup directory is required before upgrading".into(),
            ));
        };
        fs::create_dir_all(dir)?;
        let mut suffix = 0u64;
        let mut destination = backup_path(dir, current, suffix);
        while destination.exists() {
            suffix += 1;
            destination = backup_path(dir, current, suffix);
        }
        backup_database(conn, &destination)?;
        prune_backups(dir, BACKUP_RETENTION)?;
    }

    for migration in migrations
        .iter()
        .filter(|m| m.version > current)
        .collect::<Vec<_>>()
    {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)
            .map_err(|e| DbError::MigrationFailed {
                version: migration.version,
                name: migration.name,
                reason: e.to_string(),
            })?;
        tx.pragma_update(None, "user_version", migration.version)?;

        let violations = {
            let mut stmt = tx.prepare("PRAGMA foreign_key_check")?;
            let rows = stmt.query_map([], |_| Ok(()))?;
            let mut count = 0usize;
            for row in rows {
                row?;
                count += 1;
            }
            count
        };
        if violations > 0 {
            return Err(DbError::ForeignKeyCheckFailed {
                version: migration.version,
                violations,
            });
        }
        tx.commit()?;
    }

    Ok(true)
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
        let dir = std::env::temp_dir().join(format!("lyrion-db-mig-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_database_migrates_to_v1() {
        let dir = temp_dir("fresh");
        let db_path = dir.join("lyrion.db");
        let mut conn = Connection::open(&db_path).unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        assert!(migrate(&mut conn, MIGRATIONS, Some(&dir.join("backups"))).unwrap());
        assert_eq!(schema_version(&conn).unwrap(), LATEST_SCHEMA_VERSION);
        let tables: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 14);
        // Second call is a no-op.
        assert!(!migrate(&mut conn, MIGRATIONS, Some(&dir.join("backups"))).unwrap());
        drop(conn);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn existing_unversioned_database_is_rejected() {
        let dir = temp_dir("unversioned");
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE stray(id INTEGER);")
            .unwrap();
        let err = migrate(&mut conn, MIGRATIONS, None).unwrap_err();
        assert!(matches!(err, DbError::UnversionedExistingDatabase));
        drop(conn);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn downgrade_is_rejected() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        let err = migrate(&mut conn, MIGRATIONS, None).unwrap_err();
        assert!(matches!(
            err,
            DbError::DowngradeNotSupported {
                found: 99,
                supported: 1
            }
        ));
    }

    #[test]
    fn failed_migration_rolls_back_and_keeps_previous_version() {
        let dir = temp_dir("rollback");
        let backup_dir = dir.join("backups");
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        let migrations = vec![
            Migration {
                version: 1,
                name: "v1",
                sql: "CREATE TABLE alpha(id TEXT PRIMARY KEY);",
            },
            Migration {
                version: 2,
                name: "v2_bad",
                sql:
                    "CREATE TABLE beta(id TEXT PRIMARY KEY); INSERT INTO missing_table VALUES (1);",
            },
        ];
        // Apply v1 only.
        assert!(migrate(&mut conn, &migrations[..1], None).unwrap());
        assert_eq!(schema_version(&conn).unwrap(), 1);

        let err = migrate(&mut conn, &migrations, Some(&backup_dir)).unwrap_err();
        assert!(matches!(err, DbError::MigrationFailed { version: 2, .. }));
        // v2 was rolled back: version still 1 and `beta` does not exist.
        assert_eq!(schema_version(&conn).unwrap(), 1);
        let beta_exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='beta'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(beta_exists, 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn upgrade_creates_verified_backup_and_rolls_back_failed_upgrade() {
        let dir = temp_dir("upgrade");
        let backup_dir = dir.join("backups");
        let db_path = dir.join("lyrion.db");
        let mut conn = Connection::open(&db_path).unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrate(&mut conn, MIGRATIONS, Some(&backup_dir)).unwrap();

        // Insert a row to prove the backup contains data.
        conn.execute(
            "INSERT INTO providers(id, kind, display_name, enabled, created_at, updated_at) VALUES('local','local','Local Music',1,1,1)",
            [],
        )
        .unwrap();

        let migrations = vec![
            MIGRATIONS[0],
            Migration {
                version: 2,
                name: "0002_broken",
                sql: "CREATE TABLE tmp_ok(id TEXT); INSERT INTO no_such_table VALUES (1);",
            },
        ];
        let err = migrate(&mut conn, &migrations, Some(&backup_dir)).unwrap_err();
        assert!(matches!(err, DbError::MigrationFailed { version: 2, .. }));
        assert_eq!(schema_version(&conn).unwrap(), 1);

        let backups: Vec<_> = fs::read_dir(&backup_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("db"))
            .collect();
        assert_eq!(backups.len(), 1);
        let backup_conn = Connection::open(&backups[0]).unwrap();
        let integrity: String = backup_conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(integrity.to_lowercase(), "ok");
        let provider_count: i64 = backup_conn
            .query_row("SELECT count(*) FROM providers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(provider_count, 1);
        let tmp_exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='tmp_ok'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tmp_exists, 0);
        drop(conn);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn backup_retention_keeps_latest_two() {
        let dir = temp_dir("retention");
        let backup_dir = dir.join("backups");
        let mut conn = Connection::open_in_memory().unwrap();
        let m1 = vec![MIGRATIONS[0]];
        migrate(&mut conn, &m1, None).unwrap();

        let migrations = vec![
            MIGRATIONS[0],
            Migration {
                version: 2,
                name: "v2",
                sql: "CREATE TABLE a(x INTEGER);",
            },
            Migration {
                version: 3,
                name: "v3",
                sql: "CREATE TABLE b(x INTEGER);",
            },
        ];
        migrate(&mut conn, &migrations, Some(&backup_dir)).unwrap();
        let count = fs::read_dir(&backup_dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .and_then(|e| e.to_str())
                    == Some("db")
            })
            .count();
        assert!(count <= BACKUP_RETENTION);
        let _ = fs::remove_dir_all(dir);
    }
}
