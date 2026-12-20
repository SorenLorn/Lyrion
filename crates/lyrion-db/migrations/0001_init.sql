-- Lyrion v1 schema (DATABASE_SCHEMA.md §3). 14 tables, no FTS5, no triggers.
-- PRAGMAs are applied per-connection by lyrion-db::Db; migration runs inside a transaction.

-- 1) Provider configuration (no secrets; disconnect keeps a tombstone row)
CREATE TABLE providers (
  id            TEXT PRIMARY KEY,
  kind          TEXT NOT NULL,
  display_name  TEXT NOT NULL,
  base_url      TEXT,
  username      TEXT,
  secret_ref    TEXT,
  enabled       INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0,1)),
  config_json   TEXT NOT NULL DEFAULT '{}',
  removed_at    INTEGER,
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL,
  CHECK (kind <> 'local' OR id = 'local'),
  CHECK (kind <> 'local' OR removed_at IS NULL)
);
CREATE UNIQUE INDEX uq_providers_kind_base_url
  ON providers(kind, base_url) WHERE base_url IS NOT NULL;

-- 2) Local library roots (per-root scan completeness)
CREATE TABLE library_roots (
  id            TEXT PRIMARY KEY,
  provider_id   TEXT NOT NULL DEFAULT 'local' REFERENCES providers(id) ON DELETE RESTRICT,
  path          TEXT NOT NULL,
  path_key      TEXT NOT NULL,
  enabled       INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  last_scan_id  TEXT,
  last_scan_status TEXT NOT NULL DEFAULT 'never'
                  CHECK (last_scan_status IN ('never','running','completed','failed','cancelled')),
  last_complete_scan_at INTEGER,
  last_scan_error TEXT,
  created_at    INTEGER NOT NULL,
  UNIQUE (provider_id, path_key),
  UNIQUE (id, provider_id)
);

-- 3) Cover cache
CREATE TABLE cover_assets (
  key             TEXT PRIMARY KEY,
  provider_id     TEXT REFERENCES providers(id) ON DELETE SET NULL,
  origin          TEXT NOT NULL,
  relative_path   TEXT NOT NULL,
  mime            TEXT NOT NULL CHECK (mime IN ('image/jpeg','image/png','image/webp')),
  bytes           INTEGER NOT NULL CHECK (bytes >= 0),
  width           INTEGER CHECK (width IS NULL OR width > 0),
  height          INTEGER CHECK (height IS NULL OR height > 0),
  created_at      INTEGER NOT NULL,
  last_accessed_at INTEGER NOT NULL
);
CREATE INDEX idx_cover_assets_accessed ON cover_assets(last_accessed_at);

-- 4) Artists
CREATE TABLE artists (
  id            TEXT PRIMARY KEY,
  provider_id   TEXT NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
  external_id   TEXT NOT NULL,
  name          TEXT NOT NULL,
  sort_name     TEXT NOT NULL,
  image_key     TEXT REFERENCES cover_assets(key) ON DELETE SET NULL,
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL,
  UNIQUE (provider_id, external_id),
  UNIQUE (id, provider_id)
);
CREATE INDEX idx_artists_sort ON artists(sort_name, id);
CREATE INDEX idx_artists_provider ON artists(provider_id, name);

-- 5) Albums
CREATE TABLE albums (
  id            TEXT PRIMARY KEY,
  provider_id   TEXT NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
  external_id   TEXT NOT NULL,
  title         TEXT NOT NULL,
  sort_title    TEXT NOT NULL,
  artist_display TEXT NOT NULL DEFAULT '',
  cover_key     TEXT REFERENCES cover_assets(key) ON DELETE SET NULL,
  year          INTEGER,
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL,
  UNIQUE (provider_id, external_id),
  UNIQUE (id, provider_id)
);
CREATE INDEX idx_albums_sort ON albums(sort_title, id);
CREATE INDEX idx_albums_provider ON albums(provider_id, title);

-- 6) Tracks
CREATE TABLE tracks (
  id              TEXT PRIMARY KEY,
  provider_id     TEXT NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
  external_id     TEXT NOT NULL,
  library_root_id TEXT,
  title           TEXT NOT NULL,
  sort_title      TEXT NOT NULL,
  artist_display  TEXT NOT NULL DEFAULT '',
  album_id        TEXT,
  search_text     TEXT NOT NULL DEFAULT '',
  track_no        INTEGER CHECK (track_no IS NULL OR track_no >= 0),
  disc_no         INTEGER CHECK (disc_no IS NULL OR disc_no >= 0),
  duration_ms     INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
  year            INTEGER,
  genre           TEXT,
  format          TEXT,
  sample_rate     INTEGER CHECK (sample_rate IS NULL OR sample_rate > 0),
  bit_depth       INTEGER CHECK (bit_depth IS NULL OR bit_depth > 0),
  channels        INTEGER CHECK (channels IS NULL OR channels > 0),
  bitrate_kbps    INTEGER CHECK (bitrate_kbps IS NULL OR bitrate_kbps >= 0),
  file_size_bytes INTEGER CHECK (file_size_bytes IS NULL OR file_size_bytes >= 0),
  file_mtime_ms   INTEGER,
  file_path       TEXT,
  file_fingerprint TEXT,
  cover_key       TEXT REFERENCES cover_assets(key) ON DELETE SET NULL,
  availability    TEXT NOT NULL DEFAULT 'playable'
                  CHECK (availability IN ('playable','unsupported','missing','unavailable')),
  availability_reason TEXT,
  metadata_overrides_json TEXT,
  extra_json      TEXT,
  added_at        INTEGER NOT NULL,
  updated_at      INTEGER NOT NULL,
  last_scanned_at INTEGER,
  missing_since   INTEGER,
  UNIQUE (provider_id, external_id),
  UNIQUE (id, provider_id),
  FOREIGN KEY (album_id, provider_id) REFERENCES albums(id, provider_id) ON DELETE RESTRICT,
  FOREIGN KEY (library_root_id, provider_id) REFERENCES library_roots(id, provider_id) ON DELETE RESTRICT
);
CREATE INDEX idx_tracks_album ON tracks(album_id, disc_no, track_no, id);
CREATE INDEX idx_tracks_provider_root ON tracks(provider_id, library_root_id);
CREATE INDEX idx_tracks_sort ON tracks(sort_title, id);
CREATE INDEX idx_tracks_artist_display ON tracks(artist_display);
CREATE INDEX idx_tracks_search_text ON tracks(search_text);
CREATE INDEX idx_tracks_availability ON tracks(availability) WHERE availability <> 'playable';
CREATE INDEX idx_tracks_updated ON tracks(updated_at);

-- 7) Track-artist associations (same provider enforced by composite FKs)
CREATE TABLE track_artists (
  track_id   TEXT NOT NULL,
  artist_id  TEXT NOT NULL,
  provider_id TEXT NOT NULL,
  role       TEXT NOT NULL DEFAULT 'artist',
  position   INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
  PRIMARY KEY (track_id, artist_id, role),
  FOREIGN KEY (track_id, provider_id) REFERENCES tracks(id, provider_id) ON DELETE CASCADE,
  FOREIGN KEY (artist_id, provider_id) REFERENCES artists(id, provider_id) ON DELETE CASCADE
);
CREATE INDEX idx_track_artists_artist ON track_artists(artist_id, track_id);

-- 8) Album-artist associations
CREATE TABLE album_artists (
  album_id  TEXT NOT NULL,
  artist_id TEXT NOT NULL,
  provider_id TEXT NOT NULL,
  role      TEXT NOT NULL DEFAULT 'album_artist',
  position  INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
  PRIMARY KEY (album_id, artist_id, role),
  FOREIGN KEY (album_id, provider_id) REFERENCES albums(id, provider_id) ON DELETE CASCADE,
  FOREIGN KEY (artist_id, provider_id) REFERENCES artists(id, provider_id) ON DELETE CASCADE
);
CREATE INDEX idx_album_artists_artist ON album_artists(artist_id, album_id);

-- 9) Lyrics (one primary record per track)
CREATE TABLE lyrics (
  track_id            TEXT PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
  source              TEXT NOT NULL CHECK (source IN ('sidecar','embedded','manual','provider')),
  format              TEXT NOT NULL CHECK (format IN ('lrc','enhanced_lrc','plain')),
  content             TEXT NOT NULL,
  translation_content TEXT,
  romanization_content TEXT,
  offset_ms           INTEGER NOT NULL DEFAULT 0,
  updated_at          INTEGER NOT NULL
);

-- 10) Local user playlists
CREATE TABLE playlists (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL CHECK (length(trim(name)) BETWEEN 1 AND 120),
  description TEXT,
  cover_key   TEXT REFERENCES cover_assets(key) ON DELETE SET NULL,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);
CREATE INDEX idx_playlists_name ON playlists(name);

-- 11) Playlist tracks (no duplicate track in a playlist; no entryId)
CREATE TABLE playlist_tracks (
  playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  track_id    TEXT NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
  position    INTEGER NOT NULL CHECK (position >= 0),
  added_at    INTEGER NOT NULL,
  PRIMARY KEY (playlist_id, track_id),
  UNIQUE (playlist_id, position)
);
CREATE INDEX idx_playlist_tracks_order ON playlist_tracks(playlist_id, position);
CREATE INDEX idx_playlist_tracks_track ON playlist_tracks(track_id);

-- 12) Playback history (append-only; snapshot columns survive track deletion)
CREATE TABLE playback_history (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  track_id      TEXT REFERENCES tracks(id) ON DELETE SET NULL,
  track_title   TEXT NOT NULL,
  artist_display TEXT,
  album_title   TEXT,
  provider_id   TEXT,
  started_at    INTEGER NOT NULL,
  ended_at      INTEGER,
  played_ms     INTEGER NOT NULL DEFAULT 0 CHECK (played_ms >= 0),
  completed     INTEGER NOT NULL DEFAULT 0 CHECK (completed IN (0,1)),
  skipped       INTEGER NOT NULL DEFAULT 0 CHECK (skipped IN (0,1)),
  context_kind  TEXT CHECK (context_kind IS NULL OR context_kind IN ('queue','album','artist','playlist','search','provider','single')),
  context_id    TEXT
);
CREATE INDEX idx_history_started ON playback_history(started_at DESC);
CREATE INDEX idx_history_track ON playback_history(track_id, started_at DESC);

-- 13) Application settings (KV, JSON values)
CREATE TABLE app_settings (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

-- 14) Scan tasks (fields map to ScanInfo, see DATABASE_SCHEMA §3.1)
CREATE TABLE scan_tasks (
  id              TEXT PRIMARY KEY,
  provider_id     TEXT NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
  root_ids_json   TEXT NOT NULL,
  mode            TEXT NOT NULL CHECK (mode IN ('full','incremental')),
  status          TEXT NOT NULL CHECK (status IN ('queued','running','completed','failed','cancelled')),
  phase           TEXT CHECK (phase IS NULL OR phase IN ('traverse','parse','persist','finalize')),
  total_files     INTEGER NOT NULL DEFAULT 0 CHECK (total_files >= 0),
  processed_files INTEGER NOT NULL DEFAULT 0 CHECK (processed_files >= 0),
  added_count     INTEGER NOT NULL DEFAULT 0 CHECK (added_count >= 0),
  updated_count   INTEGER NOT NULL DEFAULT 0 CHECK (updated_count >= 0),
  moved_count     INTEGER NOT NULL DEFAULT 0 CHECK (moved_count >= 0),
  missing_marked_count INTEGER NOT NULL DEFAULT 0 CHECK (missing_marked_count >= 0),
  skipped_count   INTEGER NOT NULL DEFAULT 0 CHECK (skipped_count >= 0),
  error_count     INTEGER NOT NULL DEFAULT 0 CHECK (error_count >= 0),
  error_message   TEXT,
  root_results_json TEXT NOT NULL DEFAULT '[]',
  created_at      INTEGER NOT NULL,
  started_at      INTEGER,
  finished_at     INTEGER,
  updated_at      INTEGER NOT NULL
);
CREATE INDEX idx_scan_tasks_provider_status ON scan_tasks(provider_id, status, created_at DESC);
