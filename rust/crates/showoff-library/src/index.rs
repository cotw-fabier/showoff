//! The SQLite index. It is a cache: every row can be rebuilt from a
//! manifest, and the whole file is thrown away when it cannot be trusted.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::manifest::{Manifest, MediaRef};
use crate::types::{Kind, Query, Source, SourceKind, Tracks, VideoState};

/// Bumped when the table layout changes. Versions 2 (M1), 3 (M2), 4 (M3)
/// and 5 (M4) are migrated in place; any other mismatch empties the index, which is then
/// refilled from the bundles.
pub(crate) const SCHEMA_VERSION: i64 = 6;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS captures (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL,
    created_unix_ms  INTEGER NOT NULL,
    width_px         INTEGER NOT NULL,
    height_px        INTEGER NOT NULL,
    scale            REAL NOT NULL,
    title            TEXT NOT NULL,
    source_kind      TEXT NOT NULL,
    app              TEXT,
    window_title     TEXT,
    display          INTEGER,
    edited           INTEGER NOT NULL,
    media_file       TEXT NOT NULL,
    bytes            INTEGER NOT NULL,
    edited_file      TEXT,
    edited_width_px  INTEGER,
    edited_height_px INTEGER,
    search           TEXT NOT NULL,
    manifest_mtime_ns INTEGER NOT NULL,
    manifest_len     INTEGER NOT NULL,
    state            TEXT,
    duration_ms      INTEGER,
    recovered        INTEGER NOT NULL DEFAULT 0,
    track_system_audio INTEGER,
    track_mic        INTEGER,
    track_input      INTEGER,
    markers          TEXT,
    edited_unix_ms   INTEGER,
    exported_path    TEXT,
    exported_unix_ms INTEGER,
    original_name    TEXT,
    slides           INTEGER,
    scenes           INTEGER
);
CREATE INDEX IF NOT EXISTS captures_newest ON captures (created_unix_ms DESC, id DESC);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

/// Version 2 to 3: the video columns. Every version 2 row is a still, for
/// which their defaults are right.
const MIGRATE_2_TO_3: &str = "
ALTER TABLE captures ADD COLUMN state TEXT;
ALTER TABLE captures ADD COLUMN duration_ms INTEGER;
ALTER TABLE captures ADD COLUMN recovered INTEGER NOT NULL DEFAULT 0;
ALTER TABLE captures ADD COLUMN track_system_audio INTEGER;
ALTER TABLE captures ADD COLUMN track_mic INTEGER;
ALTER TABLE captures ADD COLUMN track_input INTEGER;
ALTER TABLE captures ADD COLUMN markers TEXT;
";

/// Version 3 to 4: the edit and export times (M3).
const MIGRATE_3_TO_4: &str = "
ALTER TABLE captures ADD COLUMN edited_unix_ms INTEGER;
ALTER TABLE captures ADD COLUMN exported_path TEXT;
ALTER TABLE captures ADD COLUMN exported_unix_ms INTEGER;
";

/// Version 4 to 5: imports and storyboards (M4).
const MIGRATE_4_TO_5: &str = "
ALTER TABLE captures ADD COLUMN original_name TEXT;
ALTER TABLE captures ADD COLUMN slides INTEGER;
";

/// Version 5 to 6: shows (M5).
const MIGRATE_5_TO_6: &str = "
ALTER TABLE captures ADD COLUMN scenes INTEGER;
";

const COLUMNS: &str = "id, kind, created_unix_ms, width_px, height_px, scale, title, \
     source_kind, app, window_title, display, edited, media_file, bytes, \
     edited_file, edited_width_px, edited_height_px, state, duration_ms, recovered, \
     track_system_audio, track_mic, track_input, markers, edited_unix_ms, exported_path, \
     exported_unix_ms, original_name, slides, scenes";

/// Rows a list shows: everything but recordings in progress.
const LISTED: &str = "state IS NOT 'recording'";

/// One indexed capture: the manifest's fields.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub id: String,
    pub kind: Kind,
    pub created_unix_ms: i64,
    pub width_px: u32,
    pub height_px: u32,
    pub scale: f64,
    pub title: String,
    pub source: Source,
    pub edited: bool,
    pub media_file: String,
    pub bytes: u64,
    /// The edited picture's file name and size in pixels, when the capture
    /// is edited and has one.
    pub edited_media: Option<(String, u32, u32)>,
    pub state: Option<VideoState>,
    pub duration_ms: Option<u64>,
    pub recovered: bool,
    pub tracks: Option<Tracks>,
    pub markers: Option<Vec<u64>>,
    pub edited_unix_ms: Option<i64>,
    /// The latest export: absolute path and when.
    pub exported: Option<(String, i64)>,
    pub slides: Option<u32>,
    pub scenes: Option<u32>,
}

impl Row {
    pub fn from_manifest(manifest: &Manifest) -> Self {
        let MediaRef { file, bytes } = manifest.media.clone();
        Self {
            id: manifest.id.clone(),
            kind: manifest.kind,
            created_unix_ms: manifest.created_unix_ms,
            width_px: manifest.width_px,
            height_px: manifest.height_px,
            scale: manifest.scale,
            title: manifest.title.clone(),
            source: manifest.source.clone(),
            edited: manifest.edited,
            media_file: file,
            bytes,
            edited_media: manifest
                .edited_picture()
                .map(|e| (e.file.clone(), e.width_px, e.height_px)),
            state: manifest.video_state(),
            duration_ms: manifest.duration_ms,
            recovered: manifest.recovered && manifest.kind == Kind::Video,
            tracks: manifest.tracks,
            markers: manifest.markers.clone(),
            edited_unix_ms: manifest.edited_unix_ms,
            exported: manifest
                .exported
                .as_ref()
                .map(|e| (e.path.clone(), e.unix_ms)),
            slides: manifest.slides,
            scenes: manifest.scenes,
        }
    }

    fn search_text(&self) -> String {
        [
            self.title.as_str(),
            self.source.app.as_deref().unwrap_or(""),
            self.source.window_title.as_deref().unwrap_or(""),
            self.source.original_name.as_deref().unwrap_or(""),
        ]
        .join("\n")
        .to_lowercase()
    }

    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let kind: String = row.get(1)?;
        let source_kind: String = row.get(7)?;
        Ok(Self {
            id: row.get(0)?,
            kind: Kind::from_name(&kind).unwrap_or(Kind::Still),
            created_unix_ms: row.get(2)?,
            width_px: row.get(3)?,
            height_px: row.get(4)?,
            scale: row.get(5)?,
            title: row.get(6)?,
            source: Source {
                kind: SourceKind::from_name(&source_kind).unwrap_or(SourceKind::Region),
                app: row.get(8)?,
                window_title: row.get(9)?,
                display: row.get(10)?,
                original_name: row.get(27)?,
            },
            edited: row.get(11)?,
            media_file: row.get(12)?,
            bytes: u64::try_from(row.get::<_, i64>(13)?).unwrap_or(0),
            edited_media: match (row.get(14)?, row.get(15)?, row.get(16)?) {
                (Some(file), Some(width_px), Some(height_px)) => Some((file, width_px, height_px)),
                _ => None,
            },
            state: row
                .get::<_, Option<String>>(17)?
                .as_deref()
                .and_then(VideoState::from_name),
            duration_ms: row
                .get::<_, Option<i64>>(18)?
                .map(|v| u64::try_from(v).unwrap_or(0)),
            recovered: row.get(19)?,
            tracks: match (row.get(20)?, row.get(21)?, row.get(22)?) {
                (Some(system_audio), Some(mic), Some(input)) => Some(Tracks {
                    system_audio,
                    mic,
                    input,
                }),
                _ => None,
            },
            markers: row
                .get::<_, Option<String>>(23)?
                .and_then(|json| serde_json::from_str(&json).ok()),
            edited_unix_ms: row.get(24)?,
            exported: match (row.get(25)?, row.get(26)?) {
                (Some(path), Some(at)) => Some((path, at)),
                _ => None,
            },
            slides: row.get(28)?,
            scenes: row.get(29)?,
        })
    }
}

/// What a row was built from, for telling whether its bundle has changed.
pub(crate) struct Indexed {
    /// Modification time (ns) and size of the manifest.
    pub stamp: (i64, i64),
    /// The media file's name inside the bundle.
    pub media_file: String,
    /// The media file's size.
    pub bytes: u64,
    /// The video state, for telling a growing recording from a damaged one.
    pub state: Option<VideoState>,
}

/// True when the error means the database file itself is unusable.
pub(crate) fn is_corruption(error: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    matches!(
        error,
        rusqlite::Error::SqliteFailure(e, _) if matches!(e.code, DatabaseCorrupt | NotADatabase)
    )
}

pub(crate) struct Index {
    conn: Connection,
}

fn remove_database(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let _ = fs::remove_file(PathBuf::from(name));
    }
}

impl Index {
    /// Opens the index at `path` for the bundles in `library_dir`. A file
    /// that will not open, fails SQLite's consistency check, has another
    /// schema version or was built for another library directory is
    /// replaced by an empty index. The flag says whether that happened (or
    /// the file was new), in which case the caller fills it from the bundles.
    pub fn open(path: &Path, library_dir: &Path) -> rusqlite::Result<(Self, bool)> {
        match Self::try_open(path, library_dir) {
            Ok(opened) => Ok(opened),
            Err(first) => {
                log::warn!(
                    "index {} unusable ({first}); starting a new one",
                    path.display()
                );
                remove_database(path);
                Self::try_open(path, library_dir).map(|(index, _)| (index, true))
            }
        }
    }

    /// Deletes the file and starts an empty index.
    pub fn recreate(path: &Path, library_dir: &Path) -> rusqlite::Result<Self> {
        remove_database(path);
        Self::try_open(path, library_dir).map(|(index, _)| index)
    }

    fn try_open(path: &Path, library_dir: &Path) -> rusqlite::Result<(Self, bool)> {
        let existed = path.exists();
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        // A cache needs no durability beyond surviving a process crash.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if check != "ok" {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                Some(check),
            ));
        }
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let mut fresh = !existed;
        if (2..SCHEMA_VERSION).contains(&version) {
            let steps = match version {
                2 => format!("{MIGRATE_2_TO_3}{MIGRATE_3_TO_4}{MIGRATE_4_TO_5}{MIGRATE_5_TO_6}"),
                3 => format!("{MIGRATE_3_TO_4}{MIGRATE_4_TO_5}{MIGRATE_5_TO_6}"),
                4 => format!("{MIGRATE_4_TO_5}{MIGRATE_5_TO_6}"),
                _ => MIGRATE_5_TO_6.to_owned(),
            };
            conn.execute_batch(&format!(
                "BEGIN; {steps} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))
            .inspect_err(|_| {
                let _ = conn.execute_batch("ROLLBACK");
            })?;
            log::info!(
                "index {} migrated from schema {version} to {SCHEMA_VERSION}",
                path.display()
            );
        } else if version != SCHEMA_VERSION {
            conn.execute_batch("DROP TABLE IF EXISTS captures; DROP TABLE IF EXISTS meta;")?;
            fresh = true;
        }
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        let dir = library_dir.to_string_lossy().into_owned();
        let built_for: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'library_dir'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if built_for.as_deref() != Some(dir.as_str()) {
            conn.execute("DELETE FROM captures", [])?;
            conn.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('library_dir', ?1)",
                params![dir],
            )?;
            fresh = true;
        }
        Ok((Self { conn }, fresh))
    }

    /// Inserts or replaces a capture.
    pub fn upsert(&self, row: &Row, stamp: (i64, i64)) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO captures (id, kind, created_unix_ms, width_px, height_px, \
             scale, title, source_kind, app, window_title, display, edited, media_file, bytes, \
             search, manifest_mtime_ns, manifest_len, edited_file, edited_width_px, \
             edited_height_px, state, duration_ms, recovered, track_system_audio, track_mic, \
             track_input, markers, edited_unix_ms, exported_path, exported_unix_ms, \
             original_name, slides, scenes) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
             ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33)",
            params![
                row.id,
                row.kind.as_str(),
                row.created_unix_ms,
                row.width_px,
                row.height_px,
                row.scale,
                row.title,
                row.source.kind.as_str(),
                row.source.app,
                row.source.window_title,
                row.source.display,
                row.edited,
                row.media_file,
                i64::try_from(row.bytes).unwrap_or(i64::MAX),
                row.search_text(),
                stamp.0,
                stamp.1,
                row.edited_media.as_ref().map(|e| e.0.as_str()),
                row.edited_media.as_ref().map(|e| e.1),
                row.edited_media.as_ref().map(|e| e.2),
                row.state.map(VideoState::as_str),
                row.duration_ms
                    .map(|d| i64::try_from(d).unwrap_or(i64::MAX)),
                row.recovered,
                row.tracks.map(|t| t.system_audio),
                row.tracks.map(|t| t.mic),
                row.tracks.map(|t| t.input),
                row.markers
                    .as_ref()
                    .and_then(|m| serde_json::to_string(m).ok()),
                row.edited_unix_ms,
                row.exported.as_ref().map(|e| e.0.as_str()),
                row.exported.as_ref().map(|e| e.1),
                row.source.original_name,
                row.slides,
                row.scenes,
            ],
        )?;
        Ok(())
    }

    /// Drops a capture; true if it was there.
    pub fn remove(&self, id: &str) -> rusqlite::Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM captures WHERE id = ?1", params![id])?
            > 0)
    }

    pub fn get(&self, id: &str) -> rusqlite::Result<Option<Row>> {
        self.conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM captures WHERE id = ?1"),
                params![id],
                Row::read,
            )
            .optional()
    }

    /// Every id with what it was indexed from: the manifest's stamp and the
    /// media file's name and size.
    pub fn stamps(&self) -> rusqlite::Result<HashMap<String, Indexed>> {
        let mut statement = self.conn.prepare(
            "SELECT id, manifest_mtime_ns, manifest_len, media_file, bytes, state FROM captures",
        )?;
        let rows = statement.query_map([], |row| {
            let indexed = Indexed {
                stamp: (row.get(1)?, row.get(2)?),
                media_file: row.get(3)?,
                bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                state: row
                    .get::<_, Option<String>>(5)?
                    .as_deref()
                    .and_then(VideoState::from_name),
            };
            Ok((row.get(0)?, indexed))
        })?;
        rows.collect()
    }

    pub fn count(&self) -> rusqlite::Result<u32> {
        self.conn
            .query_row("SELECT COUNT(*) FROM captures", [], |row| row.get(0))
    }

    /// Unedited captures made before `cutoff_unix_ms`, oldest first, never
    /// a recording in progress or a storyboard.
    pub fn prunable(&self, cutoff_unix_ms: i64) -> rusqlite::Result<Vec<String>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT id FROM captures WHERE edited = 0 AND created_unix_ms < ?1 AND {LISTED} \
             AND kind IS NOT 'storyboard' \
             ORDER BY created_unix_ms, id"
        ))?;
        let rows = statement.query_map(params![cutoff_unix_ms], |row| row.get(0))?;
        rows.collect()
    }

    /// One page, newest first, and the number of matches in all.
    pub fn list(&self, query: &Query) -> rusqlite::Result<(Vec<Row>, u32)> {
        let mut clauses: Vec<&str> = vec![LISTED];
        let mut values: Vec<Value> = Vec::new();
        if let Some(kind) = query.kind {
            clauses.push("kind = ?");
            values.push(Value::Text(kind.as_str().to_owned()));
        }
        for term in query
            .text
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .split_whitespace()
        {
            clauses.push("search LIKE ? ESCAPE '\\'");
            values.push(Value::Text(format!("%{}%", escape_like(term))));
        }
        let filter = format!(" WHERE {}", clauses.join(" AND "));
        let total: u32 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM captures{filter}"),
            params_from_iter(values.iter()),
            |row| row.get(0),
        )?;
        values.push(Value::Integer(i64::from(query.limit)));
        values.push(Value::Integer(i64::from(query.offset)));
        let mut statement = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM captures{filter} \
             ORDER BY created_unix_ms DESC, id DESC LIMIT ? OFFSET ?"
        ))?;
        let rows = statement.query_map(params_from_iter(values.iter()), Row::read)?;
        Ok((rows.collect::<rusqlite::Result<Vec<_>>>()?, total))
    }

    /// Runs `work` inside one transaction.
    pub fn transaction<T>(
        &mut self,
        work: impl FnOnce(&Index) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match work(self) {
            Ok(value) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(value)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}

fn escape_like(term: &str) -> String {
    let mut out = String::with_capacity(term.len());
    for c in term.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
