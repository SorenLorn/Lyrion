//! Read-only library browse/search queries (`TAURI_API_CONTRACT.md` §4.2).
//!
//! These methods only read the existing v1 schema; no migration or write path
//! is introduced. All results are paginated with the contract `Page<T>` shape
//! and use the shared `PageQuery` validation rules (limit clamped to 200).

use lyrion_core::{
    AlbumDetail, AlbumQuery, AlbumSort, AlbumSummary, ApiError, ApiResult, ArtistDetail,
    ArtistQuery, ArtistSort, ArtistSummary, HistoryContext, HistoryContextKind, HistoryEntry,
    HistoryTrackSnapshot, Page, PageQuery, PlaylistDetail, PlaylistSummary, PlaylistTrackItem,
    ProviderRepository, TrackAvailabilityFilter, TrackDetail, TrackQuery, TrackSort, TrackSummary,
};
use rusqlite::{params_from_iter, types::Value, OptionalExtension, Row};

use crate::db::Db;
use crate::error::DbError;
use crate::repo_provider::{load_artists, parse_availability};

fn api<T>(result: Result<T, DbError>) -> ApiResult<T> {
    result.map_err(|e| e.to_api_error())
}

const TRACK_SELECT: &str = "t.id, t.provider_id, t.title, t.artist_display, t.album_id, a.title, \
     t.track_no, t.disc_no, t.duration_ms, t.year, t.format, t.cover_key, \
     t.availability, t.availability_reason";

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn validate_required_id<'a>(id: &'a str, label: &str) -> Result<&'a str, DbError> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation(format!("{label} must not be empty")));
    }
    Ok(trimmed)
}

fn like_pattern(raw: &str) -> Option<String> {
    let normalized = lyrion_core::normalize_lower(raw);
    if normalized.is_empty() {
        return None;
    }
    let mut escaped = String::with_capacity(normalized.len() + 2);
    escaped.push('%');
    for ch in normalized.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped.push('%');
    Some(escaped)
}

fn track_summary_from_row(row: &Row<'_>) -> rusqlite::Result<TrackSummary> {
    let provider_id: Option<String> = row.get(1)?;
    let availability_raw: String = row.get(12)?;
    Ok(TrackSummary {
        id: row.get(0)?,
        is_local: provider_id.as_deref() == Some("local"),
        provider_id,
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
}

fn collect_tracks(
    conn: &rusqlite::Connection,
    sql: &str,
    values: &[Value],
    limit: u32,
) -> rusqlite::Result<(Vec<TrackSummary>, bool)> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params_from_iter(values.iter()), track_summary_from_row)?;
    let mut items = Vec::new();
    for row in rows {
        let mut summary = row?;
        summary.artists = load_artists(conn, &summary.id)?;
        items.push(summary);
    }
    let has_more = items.len() > limit as usize;
    if has_more {
        items.truncate(limit as usize);
    }
    Ok((items, has_more))
}

fn resolve_page(page: &PageQuery) -> Result<(u32, u32), DbError> {
    page.resolve()
        .map_err(|error| DbError::Validation(error.message))
}

fn page_bounds(page: &PageQuery) -> Result<(u32, u32, Vec<Value>), DbError> {
    let (offset, limit) = resolve_page(page)?;
    let values = vec![
        Value::Integer(i64::from(limit) + 1),
        Value::Integer(i64::from(offset)),
    ];
    Ok((offset, limit, values))
}

fn availability_filter(filter: TrackAvailabilityFilter) -> Option<&'static str> {
    match filter {
        TrackAvailabilityFilter::Playable => Some("playable"),
        TrackAvailabilityFilter::Missing => Some("missing"),
        TrackAvailabilityFilter::Unsupported => Some("unsupported"),
        TrackAvailabilityFilter::Unavailable => Some("unavailable"),
        TrackAvailabilityFilter::All => None,
    }
}

impl Db {
    pub fn list_tracks(&self, query: &TrackQuery) -> ApiResult<Page<TrackSummary>> {
        api((|| {
            let (offset, limit) = resolve_page(&query.page)?;
            let conn = self.lock()?;

            let mut filters: Vec<String> = Vec::new();
            let mut filter_values: Vec<Value> = Vec::new();

            let availability = query
                .availability
                .unwrap_or(TrackAvailabilityFilter::Playable);
            if let Some(value) = availability_filter(availability) {
                filters.push("t.availability = ?".into());
                filter_values.push(Value::Text(value.into()));
            }
            if let Some(provider_id) = non_empty(query.provider_id.as_deref()) {
                filters.push("t.provider_id = ?".into());
                filter_values.push(Value::Text(provider_id.into()));
            }
            if let Some(album_id) = non_empty(query.album_id.as_deref()) {
                filters.push("t.album_id = ?".into());
                filter_values.push(Value::Text(album_id.into()));
            }
            if let Some(artist_id) = non_empty(query.artist_id.as_deref()) {
                filters.push(
                    "EXISTS (SELECT 1 FROM track_artists ta WHERE ta.track_id = t.id AND ta.artist_id = ?)"
                        .into(),
                );
                filter_values.push(Value::Text(artist_id.into()));
            }
            if let Some(playlist_id) = non_empty(query.playlist_id.as_deref()) {
                filters.push(
                    "EXISTS (SELECT 1 FROM playlist_tracks pt WHERE pt.track_id = t.id AND pt.playlist_id = ?)"
                        .into(),
                );
                filter_values.push(Value::Text(playlist_id.into()));
            }
            if let Some(pattern) = query.q.as_deref().and_then(like_pattern) {
                filters.push("t.search_text LIKE ? ESCAPE '\\'".into());
                filter_values.push(Value::Text(pattern));
            }

            let where_sql = if filters.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", filters.join(" AND "))
            };

            let count_sql = format!("SELECT count(*) FROM tracks t{where_sql}");
            let total: i64 =
                conn.query_row(&count_sql, params_from_iter(filter_values.iter()), |row| {
                    row.get(0)
                })?;

            let order = match query.sort.unwrap_or(TrackSort::Title) {
                TrackSort::Title => "t.sort_title ASC, t.id ASC",
                TrackSort::Artist => "t.artist_display ASC, t.sort_title ASC, t.id ASC",
                TrackSort::Album => {
                    "COALESCE(a.sort_title, '') ASC, COALESCE(t.disc_no, 0) ASC, \
                     COALESCE(t.track_no, 0) ASC, t.id ASC"
                }
                TrackSort::Added => "t.added_at DESC, t.id ASC",
                TrackSort::Year => "t.year IS NULL ASC, t.year DESC, t.sort_title ASC, t.id ASC",
                TrackSort::Duration => {
                    "t.duration_ms IS NULL ASC, t.duration_ms ASC, t.sort_title ASC, t.id ASC"
                }
            };

            let sql = format!(
                "SELECT {TRACK_SELECT} FROM tracks t \
                 LEFT JOIN albums a ON a.id = t.album_id{where_sql} \
                 ORDER BY {order} LIMIT ? OFFSET ?"
            );
            let mut page_values = filter_values;
            page_values.push(Value::Integer(i64::from(limit) + 1));
            page_values.push(Value::Integer(i64::from(offset)));
            let (items, has_more) = collect_tracks(&conn, &sql, &page_values, limit)?;

            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }

    pub fn get_track(&self, id: &str) -> ApiResult<TrackDetail> {
        let id = id.trim();
        if id.is_empty() {
            return Err(ApiError::validation("id must not be empty"));
        }
        let detail = self.get_track_detail(id)?;
        detail.ok_or_else(|| ApiError::not_found("Track not found"))
    }

    pub fn list_albums(&self, query: &AlbumQuery) -> ApiResult<Page<AlbumSummary>> {
        api((|| {
            let (offset, limit) = resolve_page(&query.page)?;
            let conn = self.lock()?;

            let mut filters: Vec<String> = Vec::new();
            let mut filter_values: Vec<Value> = Vec::new();
            if let Some(provider_id) = non_empty(query.provider_id.as_deref()) {
                filters.push("al.provider_id = ?".into());
                filter_values.push(Value::Text(provider_id.into()));
            }
            if let Some(pattern) = query.q.as_deref().and_then(like_pattern) {
                filters.push(
                    "(al.sort_title LIKE ? ESCAPE '\\' OR lower(al.artist_display) LIKE ? ESCAPE '\\')"
                        .into(),
                );
                filter_values.push(Value::Text(pattern.clone()));
                filter_values.push(Value::Text(pattern));
            }
            let where_sql = if filters.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", filters.join(" AND "))
            };

            let count_sql = format!("SELECT count(*) FROM albums al{where_sql}");
            let total: i64 =
                conn.query_row(&count_sql, params_from_iter(filter_values.iter()), |row| {
                    row.get(0)
                })?;

            let order = match query.sort.unwrap_or(AlbumSort::Title) {
                AlbumSort::Title => "al.sort_title ASC, al.id ASC",
                AlbumSort::Artist => "al.artist_display ASC, al.sort_title ASC, al.id ASC",
                AlbumSort::Year => {
                    "al.year IS NULL ASC, al.year DESC, al.sort_title ASC, al.id ASC"
                }
                AlbumSort::Added => "al.created_at DESC, al.id ASC",
            };

            let sql = format!(
                "SELECT al.id, al.provider_id, al.title, al.artist_display, al.year, al.cover_key, \
                        (SELECT count(*) FROM tracks t WHERE t.album_id = al.id) \
                 FROM albums al{where_sql} ORDER BY {order} LIMIT ? OFFSET ?"
            );
            let mut page_values = filter_values;
            page_values.push(Value::Integer(i64::from(limit) + 1));
            page_values.push(Value::Integer(i64::from(offset)));

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(page_values.iter()), |row| {
                let provider_id: Option<String> = row.get(1)?;
                Ok(AlbumSummary {
                    id: row.get(0)?,
                    is_local: provider_id.as_deref() == Some("local"),
                    provider_id,
                    title: row.get(2)?,
                    artist_display: row.get(3)?,
                    release_year: row.get(4)?,
                    cover_key: row.get(5)?,
                    track_count: row.get(6)?,
                })
            })?;
            let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            let has_more = items.len() > limit as usize;
            if has_more {
                items.truncate(limit as usize);
            }
            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }

    pub fn get_album(&self, id: &str) -> ApiResult<AlbumDetail> {
        api((|| {
            let id = validate_required_id(id, "id")?;
            let conn = self.lock()?;
            let row = conn
                .query_row(
                    "SELECT al.id, al.provider_id, al.title, al.artist_display, al.year, al.cover_key, \
                            (SELECT count(*) FROM tracks t WHERE t.album_id = al.id) \
                     FROM albums al WHERE al.id = ?1",
                    [id],
                    |row| {
                        let provider_id: Option<String> = row.get(1)?;
                        Ok(AlbumSummary {
                            id: row.get(0)?,
                            is_local: provider_id.as_deref() == Some("local"),
                            provider_id,
                            title: row.get(2)?,
                            artist_display: row.get(3)?,
                            release_year: row.get(4)?,
                            cover_key: row.get(5)?,
                            track_count: row.get(6)?,
                        })
                    },
                )
                .optional()?;
            let Some(summary) = row else {
                return Err(DbError::NotFound("Album not found".into()));
            };

            let mut stmt = conn.prepare(
                "SELECT DISTINCT genre FROM tracks \
                 WHERE album_id = ?1 AND genre IS NOT NULL AND trim(genre) <> '' \
                 ORDER BY genre ASC",
            )?;
            let genres = stmt
                .query_map([id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let duration_ms: Option<i64> = conn.query_row(
                "SELECT sum(duration_ms) FROM tracks WHERE album_id = ?1",
                [id],
                |row| row.get(0),
            )?;

            Ok(AlbumDetail {
                summary,
                genres,
                duration_ms,
            })
        })())
    }

    pub fn list_artists(&self, query: &ArtistQuery) -> ApiResult<Page<ArtistSummary>> {
        api((|| {
            let (offset, limit) = resolve_page(&query.page)?;
            let conn = self.lock()?;

            let mut filters: Vec<String> = Vec::new();
            let mut filter_values: Vec<Value> = Vec::new();
            if let Some(provider_id) = non_empty(query.provider_id.as_deref()) {
                filters.push("ar.provider_id = ?".into());
                filter_values.push(Value::Text(provider_id.into()));
            }
            if let Some(pattern) = query.q.as_deref().and_then(like_pattern) {
                filters.push("ar.sort_name LIKE ? ESCAPE '\\'".into());
                filter_values.push(Value::Text(pattern));
            }
            let where_sql = if filters.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", filters.join(" AND "))
            };

            let count_sql = format!("SELECT count(*) FROM artists ar{where_sql}");
            let total: i64 =
                conn.query_row(&count_sql, params_from_iter(filter_values.iter()), |row| {
                    row.get(0)
                })?;

            let order = match query.sort.unwrap_or(ArtistSort::Name) {
                ArtistSort::Name => "ar.sort_name ASC, ar.id ASC",
                ArtistSort::Added => "ar.created_at DESC, ar.id ASC",
            };

            let sql = format!(
                "SELECT ar.id, ar.provider_id, ar.name, \
                        (SELECT count(DISTINCT aa.album_id) FROM album_artists aa WHERE aa.artist_id = ar.id), \
                        (SELECT count(DISTINCT ta.track_id) FROM track_artists ta WHERE ta.artist_id = ar.id) \
                 FROM artists ar{where_sql} ORDER BY {order} LIMIT ? OFFSET ?"
            );
            let mut page_values = filter_values;
            page_values.push(Value::Integer(i64::from(limit) + 1));
            page_values.push(Value::Integer(i64::from(offset)));

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(page_values.iter()), |row| {
                let provider_id: Option<String> = row.get(1)?;
                Ok(ArtistSummary {
                    id: row.get(0)?,
                    is_local: provider_id.as_deref() == Some("local"),
                    provider_id,
                    name: row.get(2)?,
                    album_count: row.get(3)?,
                    track_count: row.get(4)?,
                })
            })?;
            let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            let has_more = items.len() > limit as usize;
            if has_more {
                items.truncate(limit as usize);
            }
            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }

    pub fn get_artist(&self, id: &str) -> ApiResult<ArtistDetail> {
        api((|| {
            let id = validate_required_id(id, "id")?;
            let conn = self.lock()?;
            let row = conn
                .query_row(
                    "SELECT ar.id, ar.provider_id, ar.name, \
                            (SELECT count(DISTINCT aa.album_id) FROM album_artists aa WHERE aa.artist_id = ar.id), \
                            (SELECT count(DISTINCT ta.track_id) FROM track_artists ta WHERE ta.artist_id = ar.id) \
                     FROM artists ar WHERE ar.id = ?1",
                    [id],
                    |row| {
                        let provider_id: Option<String> = row.get(1)?;
                        Ok(ArtistSummary {
                            id: row.get(0)?,
                            is_local: provider_id.as_deref() == Some("local"),
                            provider_id,
                            name: row.get(2)?,
                            album_count: row.get(3)?,
                            track_count: row.get(4)?,
                        })
                    },
                )
                .optional()?;
            let Some(summary) = row else {
                return Err(DbError::NotFound("Artist not found".into()));
            };
            Ok(ArtistDetail { summary })
        })())
    }

    pub fn list_album_tracks(
        &self,
        album_id: &str,
        page: &PageQuery,
    ) -> ApiResult<Page<TrackSummary>> {
        api((|| {
            let album_id = validate_required_id(album_id, "albumId")?;
            let (offset, limit, mut values) = page_bounds(page)?;
            let conn = self.lock()?;
            let exists: Option<i64> = conn
                .query_row("SELECT 1 FROM albums WHERE id = ?1", [album_id], |row| {
                    row.get(0)
                })
                .optional()?;
            if exists.is_none() {
                return Err(DbError::NotFound("Album not found".into()));
            }
            let total: i64 = conn.query_row(
                "SELECT count(*) FROM tracks WHERE album_id = ?1",
                [album_id],
                |row| row.get(0),
            )?;
            let sql = format!(
                "SELECT {TRACK_SELECT} FROM tracks t \
                 LEFT JOIN albums a ON a.id = t.album_id \
                 WHERE t.album_id = ? \
                 ORDER BY t.disc_no IS NULL ASC, t.disc_no ASC, \
                          t.track_no IS NULL ASC, t.track_no ASC, t.id ASC \
                 LIMIT ? OFFSET ?"
            );
            let mut query_values = vec![Value::Text(album_id.to_string())];
            query_values.append(&mut values);
            let (items, has_more) = collect_tracks(&conn, &sql, &query_values, limit)?;
            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }

    pub fn list_artist_tracks(
        &self,
        artist_id: &str,
        page: &PageQuery,
    ) -> ApiResult<Page<TrackSummary>> {
        api((|| {
            let artist_id = validate_required_id(artist_id, "artistId")?;
            let (offset, limit, mut values) = page_bounds(page)?;
            let conn = self.lock()?;
            let exists: Option<i64> = conn
                .query_row("SELECT 1 FROM artists WHERE id = ?1", [artist_id], |row| {
                    row.get(0)
                })
                .optional()?;
            if exists.is_none() {
                return Err(DbError::NotFound("Artist not found".into()));
            }
            let total: i64 = conn.query_row(
                "SELECT count(DISTINCT ta.track_id) FROM track_artists ta WHERE ta.artist_id = ?1",
                [artist_id],
                |row| row.get(0),
            )?;
            let sql = format!(
                "SELECT {TRACK_SELECT} FROM tracks t \
                 JOIN track_artists ta ON ta.track_id = t.id \
                 LEFT JOIN albums a ON a.id = t.album_id \
                 WHERE ta.artist_id = ? \
                 ORDER BY COALESCE(a.sort_title, '') ASC, COALESCE(t.year, 0) ASC, \
                          COALESCE(t.disc_no, 0) ASC, COALESCE(t.track_no, 0) ASC, t.id ASC \
                 LIMIT ? OFFSET ?"
            );
            let mut query_values = vec![Value::Text(artist_id.to_string())];
            query_values.append(&mut values);
            let (items, has_more) = collect_tracks(&conn, &sql, &query_values, limit)?;
            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }

    pub fn list_playlists(&self) -> ApiResult<Vec<PlaylistSummary>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT p.id, p.name, p.description, p.updated_at, \
                        (SELECT count(*) FROM playlist_tracks pt WHERE pt.playlist_id = p.id), \
                        (SELECT sum(t.duration_ms) FROM playlist_tracks pt \
                         JOIN tracks t ON t.id = pt.track_id WHERE pt.playlist_id = p.id) \
                 FROM playlists p ORDER BY p.name ASC, p.id ASC",
            )?;
            let rows = stmt.query_map([], playlist_summary_from_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })())
    }

    pub fn get_playlist(&self, id: &str) -> ApiResult<PlaylistDetail> {
        api((|| {
            let id = validate_required_id(id, "id")?;
            let conn = self.lock()?;
            let summary = conn
                .query_row(
                    "SELECT p.id, p.name, p.description, p.updated_at, \
                            (SELECT count(*) FROM playlist_tracks pt WHERE pt.playlist_id = p.id), \
                            (SELECT sum(t.duration_ms) FROM playlist_tracks pt \
                             JOIN tracks t ON t.id = pt.track_id WHERE pt.playlist_id = p.id) \
                     FROM playlists p WHERE p.id = ?1",
                    [id],
                    playlist_summary_from_row,
                )
                .optional()?;
            let Some(summary) = summary else {
                return Err(DbError::NotFound("Playlist not found".into()));
            };
            Ok(PlaylistDetail {
                summary,
                entries_preview: None,
            })
        })())
    }

    pub fn list_playlist_tracks(
        &self,
        playlist_id: &str,
        page: &PageQuery,
    ) -> ApiResult<Page<PlaylistTrackItem>> {
        api((|| {
            let playlist_id = validate_required_id(playlist_id, "playlistId")?;
            let (offset, limit, mut values) = page_bounds(page)?;
            let conn = self.lock()?;
            let exists: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM playlists WHERE id = ?1",
                    [playlist_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(DbError::NotFound("Playlist not found".into()));
            }
            let total: i64 = conn.query_row(
                "SELECT count(*) FROM playlist_tracks WHERE playlist_id = ?1",
                [playlist_id],
                |row| row.get(0),
            )?;
            let sql = format!(
                "SELECT pt.position, {TRACK_SELECT} \
                 FROM playlist_tracks pt \
                 JOIN tracks t ON t.id = pt.track_id \
                 LEFT JOIN albums a ON a.id = t.album_id \
                 WHERE pt.playlist_id = ? \
                 ORDER BY pt.position ASC \
                 LIMIT ? OFFSET ?"
            );
            let mut query_values = vec![Value::Text(playlist_id.to_string())];
            query_values.append(&mut values);
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(query_values.iter()), |row| {
                let position: i64 = row.get(0)?;
                let mut track = track_summary_from_row_offset(row, 1)?;
                track.artists = Vec::new();
                Ok((position, track))
            })?;
            let mut items = Vec::new();
            for row in rows {
                let (position, mut track) = row?;
                track.artists = load_artists(&conn, &track.id)?;
                items.push(PlaylistTrackItem { position, track });
            }
            let has_more = items.len() > limit as usize;
            if has_more {
                items.truncate(limit as usize);
            }
            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }

    pub fn list_history(&self, page: &PageQuery) -> ApiResult<Page<HistoryEntry>> {
        api((|| {
            let (offset, limit, values) = page_bounds(page)?;
            let conn = self.lock()?;
            let total: i64 =
                conn.query_row("SELECT count(*) FROM playback_history", [], |row| {
                    row.get(0)
                })?;
            let sql = "SELECT id, track_id, track_title, artist_display, album_title, provider_id, \
                              started_at, ended_at, played_ms, completed, skipped, context_kind, context_id \
                       FROM playback_history \
                       ORDER BY started_at DESC, id DESC LIMIT ? OFFSET ?";
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                let context_kind: Option<String> = row.get(11)?;
                let context_id: Option<String> = row.get(12)?;
                let context = context_kind
                    .as_deref()
                    .and_then(HistoryContextKind::parse)
                    .map(|kind| HistoryContext {
                        kind,
                        id: context_id.clone(),
                    });
                Ok(HistoryEntry {
                    id: row.get::<_, i64>(0)?.to_string(),
                    track_id: row.get(1)?,
                    track_snapshot: Some(HistoryTrackSnapshot {
                        title: row.get(2)?,
                        artist_display: row.get(3)?,
                        album_title: row.get(4)?,
                    }),
                    provider_id: row.get(5)?,
                    started_at: row.get(6)?,
                    ended_at: row.get(7)?,
                    played_ms: row.get(8)?,
                    completed: row.get::<_, i64>(9)? != 0,
                    skipped: row.get::<_, i64>(10)? != 0,
                    context,
                })
            })?;
            let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            let has_more = items.len() > limit as usize;
            if has_more {
                items.truncate(limit as usize);
            }
            Ok(Page {
                items,
                offset,
                limit,
                has_more,
                total: Some(total.max(0) as u64),
            })
        })())
    }
}

fn playlist_summary_from_row(row: &Row<'_>) -> rusqlite::Result<PlaylistSummary> {
    Ok(PlaylistSummary {
        id: row.get(0)?,
        provider_id: None,
        name: row.get(1)?,
        description: row.get(2)?,
        track_count: row.get(4)?,
        duration_ms: row.get(5)?,
        updated_at: row.get(3)?,
        is_local: true,
    })
}

/// Map a `TrackSummary` starting at `offset` (used when a query prepends
/// columns such as `playlist_tracks.position`).
fn track_summary_from_row_offset(row: &Row<'_>, offset: usize) -> rusqlite::Result<TrackSummary> {
    let provider_id: Option<String> = row.get(offset + 1)?;
    let availability_raw: String = row.get(offset + 12)?;
    Ok(TrackSummary {
        id: row.get(offset)?,
        is_local: provider_id.as_deref() == Some("local"),
        provider_id,
        title: row.get(offset + 2)?,
        artist_display: row.get(offset + 3)?,
        artists: Vec::new(),
        album_id: row.get(offset + 4)?,
        album_title: row.get(offset + 5)?,
        track_no: row.get(offset + 6)?,
        disc_no: row.get(offset + 7)?,
        duration_ms: row.get(offset + 8)?,
        year: row.get(offset + 9)?,
        format: row.get(offset + 10)?,
        cover_key: row.get(offset + 11)?,
        availability: parse_availability(&availability_raw),
        availability_reason: row.get(offset + 13)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    fn seed(db: &Db) {
        let conn = db.lock().unwrap();
        conn.execute_batch(
            "INSERT INTO albums(id, provider_id, external_id, title, sort_title, artist_display, year, created_at, updated_at) VALUES
               ('alb1','local','a1','Alpha','alpha','Artist A',2020,10,10),
               ('alb2','local','a2','Beta','beta','Artist B',2021,20,20);
             INSERT INTO artists(id, provider_id, external_id, name, sort_name, created_at, updated_at) VALUES
               ('ar1','local','ar1','Artist A','artist a',10,10),
               ('ar2','local','ar2','Artist B','artist b',20,20);
             INSERT INTO tracks(id, provider_id, external_id, title, sort_title, artist_display, album_id,
                                search_text, track_no, disc_no, duration_ms, year, genre, format,
                                availability, added_at, updated_at) VALUES
               ('t1','local','e1','One','one','Artist A','alb1','one artist a alpha',2,1,3000,2020,'Rock','flac','playable',100,100),
               ('t2','local','e2','Two','two','Artist A','alb1','two artist a alpha',1,1,1000,2020,'Pop','flac','playable',200,200),
               ('t3','local','e3','Three','three','Artist B','alb2','three artist b beta',1,1,2000,2021,'Jazz','flac','missing',300,300),
               ('t4','local','e4','Four','four','Artist B','alb2','four artist b beta',1,2,4000,2021,'Jazz','flac','playable',400,400);
             INSERT INTO track_artists(track_id, artist_id, provider_id, role, position) VALUES
               ('t1','ar1','local','artist',0),('t2','ar1','local','artist',0),
               ('t3','ar2','local','artist',0),('t4','ar2','local','artist',0);
             INSERT INTO album_artists(album_id, artist_id, provider_id, role, position) VALUES
               ('alb1','ar1','local','album_artist',0),('alb2','ar2','local','album_artist',0);
             INSERT INTO playlists(id, name, description, created_at, updated_at) VALUES
               ('p1','Favorites','desc',10,20);
             INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES
               ('p1','t2',0,1),('p1','t1',1,1);
             INSERT INTO playback_history(track_id, track_title, artist_display, album_title, provider_id,
                                          started_at, ended_at, played_ms, completed, skipped, context_kind, context_id) VALUES
               ('t1','One','Artist A','Alpha','local',100,200,1000,1,0,'album','alb1'),
               ('t2','Two','Artist A','Alpha','local',300,NULL,500,0,1,'playlist','p1');",
        )
        .unwrap();
    }

    #[test]
    fn list_tracks_defaults_to_playable_paginates_and_searches() {
        let db = Db::open_in_memory().unwrap();
        seed(&db);

        let page = db.list_tracks(&TrackQuery::default()).unwrap();
        assert_eq!(page.offset, 0);
        assert_eq!(page.limit, 50);
        assert_eq!(page.total, Some(3));
        assert!(!page.has_more);
        let ids: Vec<_> = page.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t4", "t1", "t2"]);
        assert_eq!(page.items[0].artists, vec!["Artist B".to_string()]);
        assert_eq!(page.items[0].album_title.as_deref(), Some("Beta"));
        assert!(page.items.iter().all(|t| t.is_local));

        let first = db
            .list_tracks(&TrackQuery {
                page: PageQuery {
                    offset: None,
                    limit: Some(1),
                },
                ..TrackQuery::default()
            })
            .unwrap();
        assert_eq!(first.items.len(), 1);
        assert!(first.has_more);
        assert_eq!(first.items[0].id, "t4");

        let second = db
            .list_tracks(&TrackQuery {
                page: PageQuery {
                    offset: Some(1),
                    limit: Some(1),
                },
                ..TrackQuery::default()
            })
            .unwrap();
        assert_eq!(second.items[0].id, "t1");
        assert!(second.has_more);

        let all = db
            .list_tracks(&TrackQuery {
                availability: Some(TrackAvailabilityFilter::All),
                q: Some("ARTIST B".into()),
                ..TrackQuery::default()
            })
            .unwrap();
        let all_ids: Vec<_> = all.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(all_ids, vec!["t4", "t3"]);

        let by_artist = db
            .list_tracks(&TrackQuery {
                artist_id: Some("ar1".into()),
                sort: Some(TrackSort::Duration),
                ..TrackQuery::default()
            })
            .unwrap();
        let artist_ids: Vec<_> = by_artist.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(artist_ids, vec!["t2", "t1"]);

        let by_album = db
            .list_tracks(&TrackQuery {
                album_id: Some("alb1".into()),
                ..TrackQuery::default()
            })
            .unwrap();
        assert_eq!(by_album.total, Some(2));

        let by_playlist = db
            .list_tracks(&TrackQuery {
                playlist_id: Some("p1".into()),
                ..TrackQuery::default()
            })
            .unwrap();
        assert_eq!(by_playlist.total, Some(2));

        let invalid = db
            .list_tracks(&TrackQuery {
                page: PageQuery {
                    offset: None,
                    limit: Some(0),
                },
                ..TrackQuery::default()
            })
            .unwrap_err();
        assert_eq!(invalid.code, lyrion_core::ApiErrorCode::Validation);
    }

    #[test]
    fn get_track_returns_detail_and_not_found() {
        let db = Db::open_in_memory().unwrap();
        seed(&db);
        let detail = db.get_track("t1").unwrap();
        assert_eq!(detail.summary.title, "One");
        assert_eq!(detail.summary.artists, vec!["Artist A".to_string()]);
        assert!(!detail.has_lyrics);
        assert_eq!(
            db.get_track("missing").unwrap_err().code,
            lyrion_core::ApiErrorCode::NotFound
        );
        assert_eq!(
            db.get_track("  ").unwrap_err().code,
            lyrion_core::ApiErrorCode::Validation
        );
    }

    #[test]
    fn albums_list_detail_and_tracks_order() {
        let db = Db::open_in_memory().unwrap();
        seed(&db);

        let page = db.list_albums(&AlbumQuery::default()).unwrap();
        assert_eq!(page.total, Some(2));
        let ids: Vec<_> = page.items.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["alb1", "alb2"]);
        assert_eq!(page.items[0].track_count, 2);
        assert_eq!(page.items[0].release_year, Some(2020));

        let search = db
            .list_albums(&AlbumQuery {
                q: Some("beta".into()),
                ..AlbumQuery::default()
            })
            .unwrap();
        assert_eq!(search.items.len(), 1);
        assert_eq!(search.items[0].id, "alb2");

        let detail = db.get_album("alb1").unwrap();
        assert_eq!(detail.summary.title, "Alpha");
        assert_eq!(detail.genres, vec!["Pop".to_string(), "Rock".to_string()]);
        assert_eq!(detail.duration_ms, Some(4000));
        assert_eq!(
            db.get_album("missing").unwrap_err().code,
            lyrion_core::ApiErrorCode::NotFound
        );

        let tracks = db
            .list_album_tracks(
                "alb1",
                &PageQuery {
                    offset: None,
                    limit: None,
                },
            )
            .unwrap();
        let track_ids: Vec<_> = tracks.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(track_ids, vec!["t2", "t1"]);
        assert_eq!(tracks.items[0].track_no, Some(1));
        assert_eq!(tracks.items[1].artists, vec!["Artist A".to_string()]);

        assert_eq!(
            db.list_album_tracks("missing", &PageQuery::default())
                .unwrap_err()
                .code,
            lyrion_core::ApiErrorCode::NotFound
        );
    }

    #[test]
    fn artists_list_detail_and_tracks_order() {
        let db = Db::open_in_memory().unwrap();
        seed(&db);

        let page = db.list_artists(&ArtistQuery::default()).unwrap();
        assert_eq!(page.total, Some(2));
        assert_eq!(page.items[0].id, "ar1");
        assert_eq!(page.items[0].album_count, 1);
        assert_eq!(page.items[0].track_count, 2);

        let search = db
            .list_artists(&ArtistQuery {
                q: Some("artist b".into()),
                ..ArtistQuery::default()
            })
            .unwrap();
        assert_eq!(search.items.len(), 1);
        assert_eq!(search.items[0].id, "ar2");

        let detail = db.get_artist("ar2").unwrap();
        assert_eq!(detail.summary.name, "Artist B");
        assert_eq!(detail.summary.track_count, 2);
        assert_eq!(
            db.get_artist("missing").unwrap_err().code,
            lyrion_core::ApiErrorCode::NotFound
        );

        let tracks = db.list_artist_tracks("ar2", &PageQuery::default()).unwrap();
        let track_ids: Vec<_> = tracks.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(track_ids, vec!["t3", "t4"]);
        assert_eq!(tracks.total, Some(2));
    }

    #[test]
    fn playlists_and_playlist_tracks_are_readable() {
        let db = Db::open_in_memory().unwrap();
        seed(&db);

        let playlists = db.list_playlists().unwrap();
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].id, "p1");
        assert_eq!(playlists[0].name, "Favorites");
        assert_eq!(playlists[0].track_count, 2);
        assert_eq!(playlists[0].duration_ms, Some(4000));
        assert!(playlists[0].is_local);

        let detail = db.get_playlist("p1").unwrap();
        assert_eq!(detail.summary.track_count, 2);
        assert!(detail.entries_preview.is_none());
        assert_eq!(
            db.get_playlist("missing").unwrap_err().code,
            lyrion_core::ApiErrorCode::NotFound
        );

        let tracks = db
            .list_playlist_tracks("p1", &PageQuery::default())
            .unwrap();
        assert_eq!(tracks.total, Some(2));
        assert_eq!(tracks.items[0].position, 0);
        assert_eq!(tracks.items[0].track.id, "t2");
        assert_eq!(tracks.items[1].position, 1);
        assert_eq!(tracks.items[1].track.id, "t1");
        assert_eq!(tracks.items[0].track.artists, vec!["Artist A".to_string()]);
        assert_eq!(
            db.list_playlist_tracks("missing", &PageQuery::default())
                .unwrap_err()
                .code,
            lyrion_core::ApiErrorCode::NotFound
        );
    }

    #[test]
    fn history_is_paginated_newest_first_with_snapshots_and_context() {
        let db = Db::open_in_memory().unwrap();
        seed(&db);

        let page = db.list_history(&PageQuery::default()).unwrap();
        assert_eq!(page.total, Some(2));
        assert_eq!(page.items[0].track_id.as_deref(), Some("t2"));
        assert_eq!(page.items[0].started_at, 300);
        assert!(!page.items[0].completed);
        assert!(page.items[0].skipped);
        assert_eq!(
            page.items[0].context.as_ref().map(|c| c.kind),
            Some(HistoryContextKind::Playlist)
        );
        assert_eq!(
            page.items[0]
                .track_snapshot
                .as_ref()
                .map(|s| s.title.as_str()),
            Some("Two")
        );
        assert_eq!(page.items[1].track_id.as_deref(), Some("t1"));
        assert!(page.items[1].completed);

        let limited = db
            .list_history(&PageQuery {
                offset: Some(1),
                limit: Some(1),
            })
            .unwrap();
        assert_eq!(limited.items.len(), 1);
        assert_eq!(limited.items[0].track_id.as_deref(), Some("t1"));
        assert!(!limited.has_more);
    }
}
