//! SQLite persistence (schema migrations via `PRAGMA user_version`).

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::*;

pub fn now_ts() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Storage operations used by `Library` for optimistic updates. Tests inject
/// failing implementations to verify rollback.
pub trait LibraryStore: Send + Sync {
    fn save_favorites(&self, favorites: &[String]) -> Result<(), String>;
    fn save_playlists(&self, playlists: &[Playlist]) -> Result<(), String>;
    fn save_recent(&self, recent: &[RecentEntry]) -> Result<(), String>;
    fn save_search_history(&self, history: &[SearchHistory]) -> Result<(), String>;
    fn save_queue(&self, queue: &[QueueItem]) -> Result<(), String>;
    fn save_playback(&self, snapshot: &PlaybackSnapshot) -> Result<(), String>;
}

#[derive(Debug, Default, Clone)]
pub struct LoadedState {
    pub favorites: Vec<String>,
    pub playlists: Vec<Playlist>,
    pub recent: Vec<RecentEntry>,
    pub search_history: Vec<SearchHistory>,
    pub queue: Vec<QueueItem>,
    pub playback: Option<PlaybackSnapshot>,
}

const MIGRATIONS: &[&str] = &[
    // v1
    r#"
    CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS songs (id TEXT PRIMARY KEY, payload TEXT NOT NULL, updated_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS playlists (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        tags TEXT NOT NULL DEFAULT '[]',
        cover_color TEXT NOT NULL DEFAULT '#2563eb',
        emoji TEXT NOT NULL DEFAULT '🎵',
        pinned INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL DEFAULT 0,
        origin TEXT NOT NULL DEFAULT 'local'
    );
    CREATE TABLE IF NOT EXISTS playlist_songs (
        playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        song_id TEXT NOT NULL,
        position INTEGER NOT NULL,
        PRIMARY KEY (playlist_id, position)
    );
    CREATE TABLE IF NOT EXISTS favorites (song_id TEXT PRIMARY KEY, created_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS recent_plays (song_id TEXT PRIMARY KEY, played_at INTEGER NOT NULL, play_count INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS search_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        query TEXT NOT NULL,
        kind TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        UNIQUE(query, kind)
    );
    CREATE TABLE IF NOT EXISTS queue (
        position INTEGER PRIMARY KEY,
        uid TEXT UNIQUE NOT NULL,
        song_id TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS playback_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        current_uid TEXT,
        position_ms INTEGER NOT NULL DEFAULT 0,
        volume INTEGER NOT NULL DEFAULT 70,
        muted INTEGER NOT NULL DEFAULT 0,
        mode TEXT NOT NULL DEFAULT 'repeat_all',
        speed REAL NOT NULL DEFAULT 1.0,
        quality TEXT NOT NULL DEFAULT 'high',
        updated_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS downloads (
        id TEXT PRIMARY KEY,
        song_id TEXT NOT NULL,
        quality TEXT NOT NULL,
        status TEXT NOT NULL,
        bytes_done INTEGER NOT NULL DEFAULT 0,
        bytes_total INTEGER,
        file_path TEXT,
        error TEXT,
        retries INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL DEFAULT 0
    );
    "#,
];

pub struct SqliteStorage {
    conn: Mutex<Connection>,
}

impl SqliteStorage {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败: {e}"))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("打开数据库失败: {e}"))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("打开内存数据库失败: {e}"))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        conn.pragma_update(None, "foreign_keys", "ON").ok();
        conn.busy_timeout(std::time::Duration::from_millis(1500)).ok();
        let current: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| format!("读取数据库版本失败: {e}"))?;
        for (idx, sql) in MIGRATIONS.iter().enumerate() {
            let ver = (idx + 1) as i64;
            if current < ver {
                conn.execute_batch(sql).map_err(|e| format!("数据库迁移 v{ver} 失败: {e}"))?;
                conn.pragma_update(None, "user_version", ver)
                    .map_err(|e| format!("写入数据库版本失败: {e}"))?;
            }
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn load_state(&self) -> Result<LoadedState, String> {
        let conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let mut state = LoadedState::default();

        {
            let mut stmt = conn.prepare("SELECT song_id FROM favorites ORDER BY created_at ASC").map_err(err)?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
            for row in rows {
                state.favorites.push(row.map_err(err)?);
            }
        }

        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, description, tags, cover_color, emoji, pinned, created_at, updated_at, origin
                     FROM playlists ORDER BY pinned DESC, created_at ASC",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                })
                .map_err(err)?;
            let mut playlists = Vec::new();
            for row in rows {
                let (id, name, description, tags_json, cover_color, emoji, pinned, created_at, updated_at, origin) =
                    row.map_err(err)?;
                let mut song_stmt = conn
                    .prepare("SELECT song_id FROM playlist_songs WHERE playlist_id = ?1 ORDER BY position ASC")
                    .map_err(err)?;
                let song_ids: Vec<String> = song_stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .filter_map(Result::ok)
                    .collect();
                playlists.push(Playlist {
                    id,
                    name,
                    description,
                    tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                    cover_color,
                    emoji,
                    song_ids,
                    pinned: pinned != 0,
                    created_at,
                    updated_at,
                    origin,
                });
            }
            state.playlists = playlists;
        }

        {
            let mut stmt = conn
                .prepare("SELECT song_id, played_at, play_count FROM recent_plays ORDER BY played_at DESC")
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(RecentEntry {
                        song_id: r.get(0)?,
                        played_at: r.get(1)?,
                        play_count: r.get::<_, i64>(2)? as u32,
                    })
                })
                .map_err(err)?;
            for row in rows {
                state.recent.push(row.map_err(err)?);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT query, kind, created_at FROM search_history ORDER BY created_at DESC LIMIT 30")
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| {
                    let kind_str: String = r.get(1)?;
                    Ok(SearchHistory {
                        query: r.get(0)?,
                        kind: serde_json::from_value(serde_json::Value::String(kind_str)).unwrap_or(SearchKind::All),
                        at: r.get(2)?,
                    })
                })
                .map_err(err)?;
            for row in rows {
                state.search_history.push(row.map_err(err)?);
            }
        }

        {
            let mut stmt = conn.prepare("SELECT uid, song_id FROM queue ORDER BY position ASC").map_err(err)?;
            let rows = stmt
                .query_map([], |r| Ok(QueueItem { uid: r.get(0)?, song_id: r.get(1)? }))
                .map_err(err)?;
            for row in rows {
                state.queue.push(row.map_err(err)?);
            }
        }

        {
            let row = conn
                .query_row(
                    "SELECT current_uid, position_ms, volume, muted, mode, speed, quality FROM playback_state WHERE id = 1",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, f64>(5)?,
                            r.get::<_, String>(6)?,
                        ))
                    },
                )
                .optional()
                .map_err(err)?;
            if let Some((current_uid, position_ms, volume, muted, mode, speed, quality)) = row {
                state.playback = Some(PlaybackSnapshot {
                    current_uid,
                    position_ms: position_ms.max(0) as u64,
                    volume: volume.clamp(0, 100) as u8,
                    muted: muted != 0,
                    mode: serde_json::from_value(serde_json::Value::String(mode)).unwrap_or_default(),
                    speed: (speed as f32).clamp(0.5, 2.0),
                    quality: serde_json::from_value(serde_json::Value::String(quality)).unwrap_or_default(),
                });
            }
        }

        Ok(state)
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
            .optional()
            .map_err(err)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(err)?;
        Ok(())
    }

    pub fn load_vip_persisted(&self) -> VipPersisted {
        self.get_meta("vip_persisted")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_vip_persisted(&self, p: &VipPersisted) -> Result<(), String> {
        let s = serde_json::to_string(p).map_err(|e| e.to_string())?;
        self.set_meta("vip_persisted", &s)
    }

    pub fn load_mock_vip_records(&self) -> Vec<VipRecord> {
        self.get_meta("mock_vip_records")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_mock_vip_records(&self, records: &[VipRecord]) -> Result<(), String> {
        let s = serde_json::to_string(records).map_err(|e| e.to_string())?;
        self.set_meta("mock_vip_records", &s)
    }
}

impl SqliteStorage {
    /// Load persisted song metadata (online search/cloud songs survive restarts).
    pub fn load_songs(&self) -> Vec<Song> {
        let Ok(conn) = self.conn.lock() else { return vec![] };
        let mut out = Vec::new();
        let Ok(mut stmt) = conn.prepare("SELECT payload FROM songs") else { return out };
        let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else { return out };
        for payload in rows.flatten() {
            if let Ok(song) = serde_json::from_str::<Song>(&payload) {
                out.push(song);
            }
        }
        out
    }

    /// Upsert song metadata rows in a single transaction.
    pub fn save_songs(&self, songs: &[Song]) -> Result<(), String> {
        if songs.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let tx = conn.transaction().map_err(err)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO songs(id, payload, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(id) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at",
                )
                .map_err(err)?;
            let now = now_ts();
            for song in songs {
                let payload = serde_json::to_string(song).map_err(|e| e.to_string())?;
                stmt.execute(params![song.id, payload, now]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }
}

impl SqliteStorage {
    pub fn load_downloads(&self) -> Vec<DownloadTask> {
        let Ok(conn) = self.conn.lock() else { return vec![] };
        let mut out = Vec::new();
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, song_id, quality, status, bytes_done, bytes_total, file_path, error, retries, created_at, updated_at
             FROM downloads ORDER BY created_at ASC",
        ) else {
            return out;
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, i64>(10)?,
            ))
        }) else {
            return out;
        };
        for row in rows.flatten() {
            let (id, song_id, quality, status, bytes_done, bytes_total, file_path, error, retries, created_at, updated_at) = row;
            out.push(DownloadTask {
                id,
                song_id,
                quality: serde_json::from_value(serde_json::Value::String(quality)).unwrap_or_default(),
                status: serde_json::from_value(serde_json::Value::String(status)).unwrap_or_default(),
                bytes_done: bytes_done.max(0) as u64,
                bytes_total: bytes_total.map(|v| v.max(0) as u64),
                file_path,
                error,
                retries: retries.max(0) as u8,
                created_at,
                updated_at,
            });
        }
        out
    }

    pub fn save_download(&self, t: &DownloadTask) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let quality = serde_json::to_value(t.quality).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "high".into());
        let status = serde_json::to_value(t.status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "queued".into());
        conn.execute(
            "INSERT INTO downloads(id, song_id, quality, status, bytes_done, bytes_total, file_path, error, retries, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                song_id = excluded.song_id, quality = excluded.quality, status = excluded.status,
                bytes_done = excluded.bytes_done, bytes_total = excluded.bytes_total,
                file_path = excluded.file_path, error = excluded.error, retries = excluded.retries,
                updated_at = excluded.updated_at",
            params![
                t.id,
                t.song_id,
                quality,
                status,
                t.bytes_done as i64,
                t.bytes_total.map(|v| v as i64),
                t.file_path,
                t.error,
                t.retries as i64,
                t.created_at,
                t.updated_at
            ],
        )
        .map_err(err)?;
        Ok(())
    }

    pub fn delete_download(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        conn.execute("DELETE FROM downloads WHERE id = ?1", params![id]).map_err(err)?;
        Ok(())
    }
}

fn err(e: rusqlite::Error) -> String {
    format!("数据库错误: {e}")
}

impl LibraryStore for SqliteStorage {
    fn save_favorites(&self, favorites: &[String]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let tx = conn.transaction().map_err(err)?;
        tx.execute("DELETE FROM favorites", []).map_err(err)?;
        {
            let mut stmt = tx
                .prepare("INSERT INTO favorites(song_id, created_at) VALUES (?1, ?2)")
                .map_err(err)?;
            for (i, id) in favorites.iter().enumerate() {
                stmt.execute(params![id, now_ts() + i as i64]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }

    fn save_playlists(&self, playlists: &[Playlist]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let tx = conn.transaction().map_err(err)?;
        tx.execute("DELETE FROM playlist_songs", []).map_err(err)?;
        tx.execute("DELETE FROM playlists", []).map_err(err)?;
        {
            let mut pstmt = tx
                .prepare(
                    "INSERT INTO playlists(id, name, description, tags, cover_color, emoji, pinned, created_at, updated_at, origin)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .map_err(err)?;
            let mut sstmt = tx
                .prepare("INSERT INTO playlist_songs(playlist_id, song_id, position) VALUES (?1, ?2, ?3)")
                .map_err(err)?;
            for p in playlists {
                let tags = serde_json::to_string(&p.tags).unwrap_or_else(|_| "[]".into());
                pstmt
                    .execute(params![
                        p.id,
                        p.name,
                        p.description,
                        tags,
                        p.cover_color,
                        p.emoji,
                        p.pinned as i64,
                        p.created_at,
                        p.updated_at,
                        p.origin
                    ])
                    .map_err(err)?;
                for (i, sid) in p.song_ids.iter().enumerate() {
                    sstmt.execute(params![p.id, sid, i as i64]).map_err(err)?;
                }
            }
        }
        tx.commit().map_err(err)
    }

    fn save_recent(&self, recent: &[RecentEntry]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let tx = conn.transaction().map_err(err)?;
        tx.execute("DELETE FROM recent_plays", []).map_err(err)?;
        {
            let mut stmt = tx
                .prepare("INSERT INTO recent_plays(song_id, played_at, play_count) VALUES (?1, ?2, ?3)")
                .map_err(err)?;
            for r in recent {
                stmt.execute(params![r.song_id, r.played_at, r.play_count as i64]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }

    fn save_search_history(&self, history: &[SearchHistory]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let tx = conn.transaction().map_err(err)?;
        tx.execute("DELETE FROM search_history", []).map_err(err)?;
        {
            let mut stmt = tx
                .prepare("INSERT INTO search_history(query, kind, created_at) VALUES (?1, ?2, ?3)")
                .map_err(err)?;
            for h in history {
                let kind = serde_json::to_value(h.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "all".into());
                stmt.execute(params![h.query, kind, h.at]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }

    fn save_queue(&self, queue: &[QueueItem]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let tx = conn.transaction().map_err(err)?;
        tx.execute("DELETE FROM queue", []).map_err(err)?;
        {
            let mut stmt = tx
                .prepare("INSERT INTO queue(position, uid, song_id) VALUES (?1, ?2, ?3)")
                .map_err(err)?;
            for (i, q) in queue.iter().enumerate() {
                stmt.execute(params![i as i64, q.uid, q.song_id]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }

    fn save_playback(&self, snap: &PlaybackSnapshot) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "数据库锁异常".to_string())?;
        let mode = serde_json::to_value(snap.mode).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "repeat_all".into());
        let quality = serde_json::to_value(snap.quality).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "high".into());
        conn.execute(
            "INSERT INTO playback_state(id, current_uid, position_ms, volume, muted, mode, speed, quality, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                current_uid = excluded.current_uid, position_ms = excluded.position_ms,
                volume = excluded.volume, muted = excluded.muted, mode = excluded.mode,
                speed = excluded.speed, quality = excluded.quality, updated_at = excluded.updated_at",
            params![
                snap.current_uid,
                snap.position_ms as i64,
                snap.volume as i64,
                snap.muted as i64,
                mode,
                snap.speed as f64,
                quality,
                now_ts()
            ],
        )
        .map_err(err)?;
        Ok(())
    }
}
