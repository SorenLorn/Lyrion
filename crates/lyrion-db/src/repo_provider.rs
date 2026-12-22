//! Repository implementations for providers and provider-scoped cached tracks.

use lyrion_core::{
    ApiError, ApiResult, ProviderCapabilities, ProviderKind, ProviderRepository, ProviderStatus,
    PurgeCacheResult, TrackAvailability, TrackDetail, TrackSummary,
};
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};

use crate::db::Db;
use crate::error::DbError;

fn api<T>(result: Result<T, DbError>) -> ApiResult<T> {
    result.map_err(|e| e.to_api_error())
}

fn provider_from_row(row: &Row<'_>) -> rusqlite::Result<lyrion_core::ProviderRecord> {
    let kind_raw: String = row.get(1)?;
    let kind = ProviderKind::parse(&kind_raw).unwrap_or(ProviderKind::Navidrome);
    Ok(lyrion_core::ProviderRecord {
        id: row.get(0)?,
        kind,
        display_name: row.get(2)?,
        base_url: row.get(3)?,
        username: row.get(4)?,
        secret_ref: row.get(5)?,
        enabled: row.get::<_, i64>(6)? != 0,
        config_json: row.get(7)?,
        removed_at: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

const PROVIDER_COLUMNS: &str =
    "id, kind, display_name, base_url, username, secret_ref, enabled, config_json, removed_at, created_at, updated_at";

pub(crate) fn load_artists(
    conn: &rusqlite::Connection,
    track_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT ar.name FROM track_artists ta
         JOIN artists ar ON ar.id = ta.artist_id
         WHERE ta.track_id = ?1
         ORDER BY ta.position ASC, ar.name ASC",
    )?;
    let rows = stmt.query_map([track_id], |r| r.get::<_, String>(0))?;
    rows.collect()
}

pub(crate) fn parse_availability(raw: &str) -> TrackAvailability {
    TrackAvailability::parse(raw).unwrap_or(TrackAvailability::Unsupported)
}

fn list_tracks(
    conn: &rusqlite::Connection,
    provider_id: &str,
) -> rusqlite::Result<Vec<TrackSummary>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.provider_id, t.title, t.artist_display, t.album_id, a.title,
                t.track_no, t.disc_no, t.duration_ms, t.year, t.format, t.cover_key,
                t.availability, t.availability_reason
         FROM tracks t
         LEFT JOIN albums a ON a.id = t.album_id
         WHERE t.provider_id = ?1
         ORDER BY t.sort_title ASC, t.id ASC",
    )?;
    let mut summaries = Vec::new();
    let rows = stmt.query_map([provider_id], |row| {
        let provider_id: String = row.get(1)?;
        let availability_raw: String = row.get(12)?;
        Ok(TrackSummary {
            id: row.get(0)?,
            is_local: provider_id == "local",
            provider_id: Some(provider_id),
            title: row.get(2)?,
            artist_display: row.get(3)?,
            artists: Vec::new(),
            album_id: row.get(4)?,
            album_title: row.get(5)?,
            track_no: row.get(6)?,
            disc_no: row.get(7)?,
            duration_ms: row.get(8)?,
            year: row.get(9)?,
            format: row.get(10)?,
            cover_key: row.get(11)?,
            availability: parse_availability(&availability_raw),
            availability_reason: row.get(13)?,
        })
    })?;
    for row in rows {
        let mut summary = row?;
        summary.artists = load_artists(conn, &summary.id)?;
        summaries.push(summary);
    }
    Ok(summaries)
}

impl Db {
    /// Count tracks/albums/artists/playlists and missing tracks for bootstrap.
    pub fn library_counts(&self) -> ApiResult<(i64, i64, i64, i64, i64)> {
        api((|| {
            let conn = self.lock()?;
            let track_count: i64 = conn.query_row(
                "SELECT count(*) FROM tracks WHERE availability = 'playable'",
                [],
                |r| r.get(0),
            )?;
            let album_count: i64 =
                conn.query_row("SELECT count(*) FROM albums", [], |r| r.get(0))?;
            let artist_count: i64 =
                conn.query_row("SELECT count(*) FROM artists", [], |r| r.get(0))?;
            let playlist_count: i64 =
                conn.query_row("SELECT count(*) FROM playlists", [], |r| r.get(0))?;
            let missing_count: i64 = conn.query_row(
                "SELECT count(*) FROM tracks WHERE availability = 'missing'",
                [],
                |r| r.get(0),
            )?;
            Ok((
                track_count,
                album_count,
                artist_count,
                playlist_count,
                missing_count,
            ))
        })())
    }

    pub fn root_count(&self) -> ApiResult<i64> {
        api((|| {
            let conn = self.lock()?;
            Ok(conn.query_row("SELECT count(*) FROM library_roots", [], |r| r.get(0))?)
        })())
    }

    pub fn list_provider_infos(&self) -> ApiResult<Vec<lyrion_core::ProviderInfo>> {
        let records = ProviderRepository::list_providers(self)?;
        Ok(records
            .into_iter()
            .map(|record| {
                if record.kind == ProviderKind::Local {
                    record.to_provider_info(ProviderCapabilities::local(), ProviderStatus::Ready)
                } else {
                    let (status, message) = if record.removed_at.is_some() {
                        (
                            ProviderStatus::Unavailable,
                            Some("Provider disconnected".into()),
                        )
                    } else if !record.enabled {
                        (ProviderStatus::Disabled, None)
                    } else {
                        (ProviderStatus::Configured, None)
                    };
                    let mut info = record.to_provider_info(
                        ProviderCapabilities {
                            browse_library: true,
                            search: true,
                            playlists: true,
                            stream_playback: true,
                            seek: lyrion_core::ProviderSeekCapability::Unknown,
                            lyrics: false,
                            artwork: false,
                        },
                        status,
                    );
                    info.status_message = message;
                    info
                }
            })
            .collect())
    }
}

impl ProviderRepository for Db {
    fn get_provider(&self, provider_id: &str) -> ApiResult<Option<lyrion_core::ProviderRecord>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(&format!(
                "SELECT {PROVIDER_COLUMNS} FROM providers WHERE id = ?1"
            ))?;
            let record = stmt
                .query_row([provider_id], provider_from_row)
                .optional()?;
            Ok(record)
        })())
    }

    fn list_providers(&self) -> ApiResult<Vec<lyrion_core::ProviderRecord>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(&format!(
                "SELECT {PROVIDER_COLUMNS} FROM providers
                 ORDER BY CASE WHEN kind = 'local' THEN 0 ELSE 1 END, created_at ASC, id ASC"
            ))?;
            let rows = stmt.query_map([], provider_from_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })())
    }

    fn upsert_provider(&self, record: &lyrion_core::ProviderRecord) -> ApiResult<()> {
        let result = (|| -> Result<(), DbError> {
            let conn = self.lock()?;
            conn.execute(
                "INSERT INTO providers
                    (id, kind, display_name, base_url, username, secret_ref, enabled, config_json, removed_at, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                    kind = excluded.kind,
                    display_name = excluded.display_name,
                    base_url = excluded.base_url,
                    username = excluded.username,
                    secret_ref = excluded.secret_ref,
                    enabled = excluded.enabled,
                    config_json = excluded.config_json,
                    removed_at = excluded.removed_at,
                    updated_at = excluded.updated_at",
                params![
                    record.id,
                    record.kind.as_str(),
                    record.display_name,
                    record.base_url,
                    record.username,
                    record.secret_ref,
                    i64::from(record.enabled),
                    record.config_json,
                    record.removed_at,
                    record.created_at,
                    record.updated_at,
                ],
            )?;
            Ok(())
        })();
        match result {
            Ok(()) => Ok(()),
            Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(err, _)))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(ApiError::conflict(
                    "Provider violates a database constraint",
                ))
            }
            Err(e) => Err(e.to_api_error()),
        }
    }

    fn disconnect_provider(
        &self,
        provider_id: &str,
        now_ms: i64,
    ) -> ApiResult<lyrion_core::ProviderRecord> {
        let result = (|| -> Result<lyrion_core::ProviderRecord, DbError> {
            let mut conn = self.lock()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = tx
                .query_row(
                    &format!("SELECT {PROVIDER_COLUMNS} FROM providers WHERE id = ?1"),
                    [provider_id],
                    provider_from_row,
                )
                .optional()?;
            let Some(existing) = existing else {
                return Err(DbError::NotFound("Provider not found".into()));
            };
            if existing.kind == ProviderKind::Local {
                return Err(DbError::InvalidOperation(
                    "The local provider cannot be disconnected".into(),
                ));
            }
            tx.execute(
                "UPDATE providers
                 SET enabled = 0, base_url = NULL, username = NULL, secret_ref = NULL,
                     removed_at = ?2, updated_at = ?2
                 WHERE id = ?1",
                params![provider_id, now_ms],
            )?;
            // Keep rows/IDs/metadata/playlists/history; only mark tracks unavailable.
            tx.execute(
                "UPDATE tracks
                 SET availability = 'unavailable', availability_reason = 'provider_disconnected', updated_at = ?2
                 WHERE provider_id = ?1",
                params![provider_id, now_ms],
            )?;
            let updated = tx.query_row(
                &format!("SELECT {PROVIDER_COLUMNS} FROM providers WHERE id = ?1"),
                [provider_id],
                provider_from_row,
            )?;
            tx.commit()?;
            Ok(updated)
        })();
        match result {
            Ok(record) => Ok(record),
            Err(e) => Err(e.to_api_error()),
        }
    }

    fn purge_provider_cache(&self, provider_id: &str) -> ApiResult<PurgeCacheResult> {
        let result = (|| -> Result<PurgeCacheResult, DbError> {
            let mut conn = self.lock()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = tx
                .query_row(
                    &format!("SELECT {PROVIDER_COLUMNS} FROM providers WHERE id = ?1"),
                    [provider_id],
                    provider_from_row,
                )
                .optional()?;
            let Some(existing) = existing else {
                return Err(DbError::NotFound("Provider not found".into()));
            };
            if existing.kind == ProviderKind::Local {
                return Err(DbError::InvalidOperation(
                    "The local provider cannot be purged".into(),
                ));
            }
            if existing.removed_at.is_none() && existing.enabled {
                return Err(DbError::InvalidOperation(
                    "Provider must be disabled or disconnected before purging its cache".into(),
                ));
            }

            // Tracks referenced by any local playlist must survive as unavailable snapshots.
            tx.execute(
                "UPDATE tracks
                 SET availability = 'unavailable', availability_reason = 'provider_removed_cache', updated_at = ?2
                 WHERE provider_id = ?1
                   AND id IN (SELECT track_id FROM playlist_tracks)",
                params![provider_id, crate::migration::now_ms()],
            )?;
            let kept_referenced_tracks = tx.query_row(
                "SELECT count(*) FROM tracks
                 WHERE provider_id = ?1 AND id IN (SELECT track_id FROM playlist_tracks)",
                [provider_id],
                |r| r.get::<_, i64>(0),
            )? as u64;

            let removed_tracks = tx.execute(
                "DELETE FROM tracks
                 WHERE provider_id = ?1
                   AND id NOT IN (SELECT track_id FROM playlist_tracks)",
                [provider_id],
            )? as u64;

            let removed_albums = tx.execute(
                "DELETE FROM albums
                 WHERE provider_id = ?1
                   AND id NOT IN (SELECT album_id FROM tracks WHERE album_id IS NOT NULL)",
                [provider_id],
            )? as u64;

            let removed_artists = tx.execute(
                "DELETE FROM artists
                 WHERE provider_id = ?1
                   AND id NOT IN (
                     SELECT artist_id FROM track_artists
                     UNION
                     SELECT artist_id FROM album_artists
                   )",
                [provider_id],
            )? as u64;

            tx.commit()?;
            Ok(PurgeCacheResult {
                removed_tracks,
                kept_referenced_tracks,
                removed_albums,
                removed_artists,
            })
        })();
        match result {
            Ok(result) => Ok(result),
            Err(e) => Err(e.to_api_error()),
        }
    }

    fn list_tracks_for_provider(&self, provider_id: &str) -> ApiResult<Vec<TrackSummary>> {
        api((|| {
            let conn = self.lock()?;
            Ok(list_tracks(&conn, provider_id)?)
        })())
    }

    fn get_track_detail(&self, track_id: &str) -> ApiResult<Option<TrackDetail>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT t.id, t.provider_id, t.title, t.artist_display, t.album_id, a.title,
                        t.track_no, t.disc_no, t.duration_ms, t.year, t.format, t.cover_key,
                        t.availability, t.availability_reason,
                        t.file_path, t.sample_rate, t.bit_depth, t.channels, t.bitrate_kbps,
                        t.file_size_bytes, t.genre, t.metadata_overrides_json,
                        EXISTS(SELECT 1 FROM lyrics l WHERE l.track_id = t.id)
                 FROM tracks t
                 LEFT JOIN albums a ON a.id = t.album_id
                 WHERE t.id = ?1",
            )?;
            let row = stmt
                .query_row([track_id], |row| {
                    let provider_id: String = row.get(1)?;
                    let availability_raw: String = row.get(12)?;
                    let overrides_json: Option<String> = row.get(21)?;
                    let mut fields = Vec::new();
                    if let Some(raw) = overrides_json {
                        if let Ok(serde_json::Value::Object(map)) =
                            serde_json::from_str::<serde_json::Value>(&raw)
                        {
                            fields = map.keys().cloned().collect();
                            fields.sort();
                        }
                    }
                    let summary = TrackSummary {
                        id: row.get(0)?,
                        is_local: provider_id == "local",
                        provider_id: Some(provider_id),
                        title: row.get(2)?,
                        artist_display: row.get(3)?,
                        artists: Vec::new(),
                        album_id: row.get(4)?,
                        album_title: row.get(5)?,
                        track_no: row.get(6)?,
                        disc_no: row.get(7)?,
                        duration_ms: row.get(8)?,
                        year: row.get(9)?,
                        format: row.get(10)?,
                        cover_key: row.get(11)?,
                        availability: parse_availability(&availability_raw),
                        availability_reason: row.get(13)?,
                    };
                    Ok(TrackDetail {
                        summary,
                        file_path: row.get(14)?,
                        sample_rate: row.get(15)?,
                        bit_depth: row.get(16)?,
                        channels: row.get(17)?,
                        bitrate_kbps: row.get(18)?,
                        file_size_bytes: row.get(19)?,
                        genre: row.get(20)?,
                        has_lyrics: row.get::<_, i64>(22)? != 0,
                        metadata_overridden_fields: fields,
                    })
                })
                .optional()?;
            let Some(mut detail) = row else {
                return Ok(None);
            };
            detail.summary.artists = load_artists(&conn, &detail.summary.id)?;
            Ok(Some(detail))
        })())
    }
}
