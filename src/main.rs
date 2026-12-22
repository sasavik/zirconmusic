#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod integrations;

use integrations::{DiscordState, LocalTrackMeta};
use regex::Regex;
use reqwest::{Client, Proxy};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, State,
};
use tokio::process::Command;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: u32,
    pub cover_url: String,
    pub stream_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtistSearchHit {
    pub id: Option<i64>,
    pub name: String,
    pub genre: String,
    pub avatar_url: String,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowRecommendation {
    pub track: Track,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsResult {
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FavoriteArtist {
    pub name: String,
    pub avatar_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FavoriteAlbum {
    pub title: String,
    pub artist: String,
    pub cover_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseItem {
    pub title: String,
    pub cover_url: String,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtistPageData {
    pub name: String,
    pub genre: String,
    pub avatar_url: String,
    pub is_favorite: bool,
    pub top_tracks: Vec<Track>,
    pub releases: Vec<ReleaseItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPlaylist {
    pub id: i64,
    pub name: String,
    pub cover_url: String,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheInfo {
    pub total_bytes: u64,
    pub track_count: usize,
    pub limit_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApiTokens {
    pub spotify_token: String,
    pub custom_proxy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub nickname: String,
    pub bio: String,
    pub avatar_url: String,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            nickname: "Слушатель Zircon".to_string(),
            bio: "Музыка без лишнего шума".to_string(),
            avatar_url: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrappedArtistStat {
    pub name: String,
    pub plays: u32,
    pub cover_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrappedTrackStat {
    pub title: String,
    pub artist: String,
    pub plays: u32,
    pub cover_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrappedStats {
    pub total_plays: u32,
    pub total_minutes: u32,
    pub top_artists: Vec<WrappedArtistStat>,
    pub top_tracks: Vec<WrappedTrackStat>,
}

pub struct AppState {
    pub db: Mutex<Connection>,
    pub tokens: Mutex<ApiTokens>,
    pub config_path: PathBuf,
    pub offline_dir: PathBuf,
    pub yt_dlp_path: PathBuf,
    pub active_proxy: Mutex<Option<String>>,
}

fn current_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn create_hidden_tokio_command_path(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn decode_basic_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn build_http_client(proxy_url: Option<&str>) -> Client {
    let mut builder = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .timeout(Duration::from_secs(18));

    if let Some(p) = proxy_url {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            if let Ok(proxy) = Proxy::all(trimmed) {
                builder = builder.proxy(proxy);
            }
        }
    }
    builder.build().unwrap_or_else(|_| Client::new())
}

fn detect_working_proxy(saved_proxy: &str) -> Option<String> {
    if !saved_proxy.trim().is_empty() {
        return Some(saved_proxy.trim().to_string());
    }
    let test_client = Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .ok()?;
    let direct_ok = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async {
            test_client
                .get("https://www.youtube.com/generate_204")
                .send()
                .await
                .is_ok()
        })
        .into()
    })
    .join()
    .ok()
    .flatten()
    .unwrap_or(false);

    if direct_ok {
        return None;
    }

    let common_ports = [10809, 10808, 7890, 2080, 1080, 8080, 9050];
    for port in common_ports {
        let addr = format!("127.0.0.1:{}", port);
        if std::net::TcpStream::connect_timeout(
            &addr.parse().unwrap(),
            Duration::from_millis(180),
        )
        .is_ok()
        {
            return Some(format!("http://{}", addr));
        }
    }
    None
}

fn table_has_column(conn: &Connection, schema: &str, table: &str, col: &str) -> bool {
    let sql = format!("PRAGMA {}.table_info({})", schema, table);
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .ok()
        .map(|rows| rows.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();
    cols.iter().any(|c| c.eq_ignore_ascii_case(col))
}

fn table_exists(conn: &Connection, schema: &str, table: &str) -> bool {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM {}.sqlite_master WHERE type='table' AND name=?1)",
        schema
    );
    conn.query_row(&sql, params![table], |r| r.get::<_, bool>(0))
        .unwrap_or(false)
}

fn find_old_omnimusic_dbs() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut candidates = Vec::new();

    for base in [dirs::data_dir(), dirs::data_local_dir(), dirs::cache_dir()]
        .into_iter()
        .flatten()
    {
        candidates.push(base.clone());
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if path.is_dir()
                    && (name.contains("omnimusic")
                        || name.contains("zirconmusic")
                        || name == "com.tauri.dev"
                        || name == "com.omnimusic.app")
                {
                    candidates.push(path);
                }
            }
        }
    }

    let mut seen = HashSet::new();
    for dir in candidates {
        if !dir.is_dir() {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_lowercase();
            if path.is_file()
                && (ext.eq_ignore_ascii_case("db")
                    || ext.eq_ignore_ascii_case("sqlite")
                    || ext.eq_ignore_ascii_case("sqlite3"))
                && (name.contains("omni") || name.contains("zircon") || name.contains("music"))
                && seen.insert(path.clone())
            {
                found.push(path);
            }
        }
    }
    found
}

fn migrate_liked_table_sql(
    conn: &Connection,
    src_schema: &str,
    src_table: &str,
    dst_table: &str,
) -> usize {
    let has_id = table_has_column(conn, src_schema, src_table, "id");
    let has_tid = table_has_column(conn, src_schema, src_table, "track_id");
    let has_uid = table_has_column(conn, src_schema, src_table, "uid");
    let has_src = table_has_column(conn, src_schema, src_table, "source");

    let src_expr = if has_src {
        "COALESCE(NULLIF(source, ''), 'youtube')"
    } else if has_uid {
        "CASE WHEN instr(uid, ':') > 0 THEN substr(uid, 1, instr(uid, ':') - 1) ELSE 'youtube' END"
    } else {
        "'youtube'"
    };

    let id_expr = if has_id {
        "COALESCE(NULLIF(id, ''), '')"
    } else if has_tid {
        "COALESCE(NULLIF(track_id, ''), '')"
    } else if has_uid {
        "CASE WHEN instr(uid, ':') > 0 THEN substr(uid, instr(uid, ':') + 1) ELSE uid END"
    } else {
        "''"
    };

    let uid_expr = if has_uid {
        format!("COALESCE(NULLIF(uid, ''), ({}) || ':' || ({}))", src_expr, id_expr)
    } else {
        format!("({}) || ':' || ({})", src_expr, id_expr)
    };

    let alb_col = if table_has_column(conn, src_schema, src_table, "album") {
        "COALESCE(album, '')"
    } else {
        "''"
    };
    let dur_col = if table_has_column(conn, src_schema, src_table, "duration_sec") {
        "COALESCE(duration_sec, 0)"
    } else {
        "0"
    };
    let cov_col = if table_has_column(conn, src_schema, src_table, "cover_url") {
        "COALESCE(cover_url, '')"
    } else {
        "''"
    };
    let add_col = if table_has_column(conn, src_schema, src_table, "added_at") {
        "COALESCE(added_at, 0)"
    } else {
        "0"
    };

    let q = format!(
        "INSERT OR IGNORE INTO {} (uid, id, source, title, artist, album, duration_sec, cover_url, added_at)
         SELECT {}, {}, {}, COALESCE(title, ''), COALESCE(artist, ''), {}, {}, {}, {} FROM {}.{}",
        dst_table, uid_expr, id_expr, src_expr, alb_col, dur_col, cov_col, add_col, src_schema, src_table
    );
    conn.execute(&q, []).unwrap_or(0)
}

fn merge_sqlite_from_path(conn: &Connection, old_db: &Path) -> Result<(usize, String), String> {
    let path_str = old_db
        .to_str()
        .ok_or_else(|| "Некорректный путь к файлу базы".to_string())?;
    let escaped = path_str.replace('\'', "''");

    conn.execute(&format!("ATTACH DATABASE '{}' AS old_db", escaped), [])
        .map_err(|e| format!("Не удалось открыть SQLite файл: {}", e))?;

    let mut liked_n = 0usize;
    let mut art_n = 0usize;
    let mut alb_n = 0usize;
    let mut pl_n = 0usize;
    let mut hist_n = 0usize;

    // 1. Понравившиеся треки
    if table_exists(conn, "old_db", "liked_tracks") {
        liked_n = migrate_liked_table_sql(conn, "old_db", "liked_tracks", "main.liked_tracks");
    }

    // 2. Избранные артисты
    if table_exists(conn, "old_db", "favorite_artists") {
        let av_col = if table_has_column(conn, "old_db", "favorite_artists", "avatar_url") {
            "COALESCE(avatar_url, '')"
        } else {
            "''"
        };
        let add_col = if table_has_column(conn, "old_db", "favorite_artists", "added_at") {
            "COALESCE(added_at, 0)"
        } else {
            "0"
        };
        let q = format!(
            "INSERT OR IGNORE INTO main.favorite_artists (name, avatar_url, added_at)
             SELECT name, {}, {} FROM old_db.favorite_artists",
            av_col, add_col
        );
        art_n = conn.execute(&q, []).unwrap_or(0);
    }

    // 3. Избранные альбомы
    if table_exists(conn, "old_db", "favorite_albums") {
        let key_col = if table_has_column(conn, "old_db", "favorite_albums", "key") {
            "COALESCE(key, LOWER(artist) || '::' || LOWER(title))"
        } else {
            "LOWER(artist) || '::' || LOWER(title)"
        };
        let q = format!(
            "INSERT OR IGNORE INTO main.favorite_albums (key, title, artist, cover_url, added_at)
             SELECT {}, COALESCE(title, ''), COALESCE(artist, ''), COALESCE(cover_url, ''), COALESCE(added_at, 0) FROM old_db.favorite_albums",
            key_col
        );
        alb_n = conn.execute(&q, []).unwrap_or(0);
    }

    // 4. Плейлисты и треки в них
    if table_exists(conn, "old_db", "playlists") {
        let q = "INSERT OR IGNORE INTO main.playlists (id, name, cover_url, created_at)
                 SELECT id, COALESCE(name, 'Плейлист'), COALESCE(cover_url, ''), COALESCE(created_at, 0) FROM old_db.playlists";
        pl_n = conn.execute(q, []).unwrap_or(0);
    }

    if table_exists(conn, "old_db", "playlist_tracks") {
        let tid_col = if table_has_column(conn, "old_db", "playlist_tracks", "track_id") {
            "track_id"
        } else if table_has_column(conn, "old_db", "playlist_tracks", "id") {
            "id"
        } else if table_has_column(conn, "old_db", "playlist_tracks", "uid") {
            "CASE WHEN instr(uid, ':') > 0 THEN substr(uid, instr(uid, ':') + 1) ELSE uid END"
        } else {
            "''"
        };
        let src_col = if table_has_column(conn, "old_db", "playlist_tracks", "source") {
            "COALESCE(NULLIF(source, ''), 'youtube')"
        } else {
            "'youtube'"
        };
        let uid_col = if table_has_column(conn, "old_db", "playlist_tracks", "uid") {
            format!("COALESCE(NULLIF(uid, ''), {} || ':' || ({}))", src_col, tid_col)
        } else {
            format!("{} || ':' || ({})", src_col, tid_col)
        };
        let q = format!(
            "INSERT OR IGNORE INTO main.playlist_tracks (playlist_id, uid, track_id, source, title, artist, album, duration_sec, cover_url, position, added_at)
             SELECT playlist_id, {}, {}, {}, COALESCE(title, ''), COALESCE(artist, ''), COALESCE(album, ''), COALESCE(duration_sec, 0), COALESCE(cover_url, ''), 0, COALESCE(added_at, 0) FROM old_db.playlist_tracks",
            uid_col, tid_col, src_col
        );
        let _ = conn.execute(&q, []);
    }

    // 5. История прослушиваний
    if table_exists(conn, "old_db", "play_history") {
        let tid_col = if table_has_column(conn, "old_db", "play_history", "track_id") {
            "track_id"
        } else if table_has_column(conn, "old_db", "play_history", "id") {
            "id"
        } else if table_has_column(conn, "old_db", "play_history", "uid") {
            "CASE WHEN instr(uid, ':') > 0 THEN substr(uid, instr(uid, ':') + 1) ELSE uid END"
        } else {
            "''"
        };
        let src_col = if table_has_column(conn, "old_db", "play_history", "source") {
            "COALESCE(NULLIF(source, ''), 'youtube')"
        } else {
            "'youtube'"
        };
        let uid_col = if table_has_column(conn, "old_db", "play_history", "uid") {
            format!("COALESCE(NULLIF(uid, ''), {} || ':' || ({}))", src_col, tid_col)
        } else {
            format!("{} || ':' || ({})", src_col, tid_col)
        };
        let q = format!(
            "INSERT OR IGNORE INTO main.play_history (uid, track_id, source, title, artist, album, duration_sec, cover_url, qualified, play_count, played_at)
             SELECT {}, {}, {}, COALESCE(title, ''), COALESCE(artist, ''), COALESCE(album, ''), COALESCE(duration_sec, 0), COALESCE(cover_url, ''), 1, 1, COALESCE(played_at, 0) FROM old_db.play_history",
            uid_col, tid_col, src_col
        );
        hist_n = conn.execute(&q, []).unwrap_or(0);
    }

    let _ = conn.execute("DETACH DATABASE old_db", []);

    let total = liked_n + art_n + alb_n + pl_n + hist_n;
    let report = format!(
        "Лайков: {}, артистов: {}, альбомов: {}, плейлистов: {}, истории: {}",
        liked_n, art_n, alb_n, pl_n, hist_n
    );
    Ok((total, report))
}

fn migrate_from_omnimusic(new_data_dir: &Path) {
    let db_path = new_data_dir.join("zirconmusic.db");
    if let Ok(conn) = init_database(&db_path) {
        let already_migrated: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM app_settings WHERE key = 'omnimusic_migrated_v2')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);

        if !already_migrated {
            for old_db in find_old_omnimusic_dbs() {
                let _ = merge_sqlite_from_path(&conn, &old_db);
                if let Some(parent) = old_db.parent() {
                    let old_tok = parent.join("tokens.json");
                    if old_tok.exists() && !new_data_dir.join("tokens.json").exists() {
                        let _ = fs::copy(&old_tok, new_data_dir.join("tokens.json"));
                    }
                    let old_cache = parent.join("offline_cache");
                    let new_cache = new_data_dir.join("offline_cache");
                    if old_cache.is_dir() {
                        let _ = fs::create_dir_all(&new_cache);
                        if let Ok(items) = fs::read_dir(&old_cache) {
                            for it in items.flatten() {
                                let dst = new_cache.join(it.file_name());
                                if !dst.exists() {
                                    let _ = fs::copy(it.path(), dst);
                                }
                            }
                        }
                    }
                }
            }
            let _ = conn.execute(
                "INSERT OR REPLACE INTO app_settings (key, value) VALUES ('omnimusic_migrated_v2', '1')",
                [],
            );
        }
    }
}

#[tauri::command]
fn force_migrate_omnimusic(state: State<'_, AppState>) -> Result<String, String> {
    let conn = state.db.lock().unwrap();
    let dbs = find_old_omnimusic_dbs();
    if dbs.is_empty() {
        return Err("Автопоиск не нашёл файл .db в AppData. Выберите файл вручную кнопкой ниже.".to_string());
    }
    let mut reports = Vec::new();
    for old_db in dbs {
        if let Ok((_, rep)) = merge_sqlite_from_path(&conn, &old_db) {
            reports.push(format!("{} -> {}", old_db.display(), rep));
        }
    }
    Ok(reports.join("\n"))
}

#[tauri::command]
fn import_sqlite_bytes(state: State<'_, AppState>, bytes: Vec<u8>) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Выбран пустой файл".to_string());
    }
    let base_dir = state.offline_dir.parent().unwrap_or_else(|| Path::new("."));
    let temp_db = base_dir.join("temp_manual_import.db");
    fs::write(&temp_db, &bytes).map_err(|e| format!("Ошибка записи временного файла: {}", e))?;

    let conn = state.db.lock().unwrap();
    let res = merge_sqlite_from_path(&conn, &temp_db);
    let _ = fs::remove_file(&temp_db);

    let (_, report) = res?;
    Ok(format!("Импорт завершён! {}", report))
}

#[tauri::command]
fn import_sqlite_path(state: State<'_, AppState>, file_path: String) -> Result<String, String> {
    let clean = file_path.trim().trim_matches('"');
    let p = Path::new(clean);
    if !p.exists() {
        return Err("Файл по указанному пути не найден".to_string());
    }
    let conn = state.db.lock().unwrap();
    let (_, report) = merge_sqlite_from_path(&conn, p)?;
    Ok(format!("Импорт завершён! {}", report))
}

fn init_database(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(db_path)?;

    if table_exists(&conn, "main", "liked_tracks")
        && (!table_has_column(&conn, "main", "liked_tracks", "id")
            || !table_has_column(&conn, "main", "liked_tracks", "uid"))
    {
        let _ = conn.execute("DROP TABLE IF EXISTS liked_tracks_legacy", []);
        conn.execute("ALTER TABLE liked_tracks RENAME TO liked_tracks_legacy", [])?;
    }

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS liked_tracks (
            uid TEXT PRIMARY KEY,
            id TEXT NOT NULL,
            source TEXT NOT NULL,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            album TEXT NOT NULL,
            duration_sec INTEGER NOT NULL,
            cover_url TEXT NOT NULL,
            added_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS offline_tracks (
            uid TEXT PRIMARY KEY,
            id TEXT NOT NULL,
            source TEXT NOT NULL,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            album TEXT NOT NULL,
            duration_sec INTEGER NOT NULL,
            cover_url TEXT NOT NULL,
            file_path TEXT NOT NULL,
            file_size INTEGER NOT NULL DEFAULT 0,
            downloaded_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS play_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            uid TEXT NOT NULL,
            track_id TEXT NOT NULL,
            source TEXT NOT NULL,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            album TEXT NOT NULL,
            duration_sec INTEGER NOT NULL,
            cover_url TEXT NOT NULL,
            qualified INTEGER NOT NULL DEFAULT 0,
            play_count INTEGER NOT NULL DEFAULT 1,
            played_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS favorite_artists (
            name TEXT PRIMARY KEY,
            avatar_url TEXT NOT NULL,
            added_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS favorite_albums (
            key TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            cover_url TEXT NOT NULL,
            added_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS playlists (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            cover_url TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS playlist_tracks (
            playlist_id INTEGER NOT NULL,
            uid TEXT NOT NULL,
            track_id TEXT NOT NULL,
            source TEXT NOT NULL,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            album TEXT NOT NULL,
            duration_sec INTEGER NOT NULL,
            cover_url TEXT NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            added_at INTEGER NOT NULL,
            PRIMARY KEY (playlist_id, uid)
        );

        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        ",
    )?;

    if table_exists(&conn, "main", "liked_tracks_legacy") {
        migrate_liked_table_sql(&conn, "main", "liked_tracks_legacy", "main.liked_tracks");
        let _ = conn.execute("DROP TABLE liked_tracks_legacy", []);
    }

    let _ = conn.execute(
        "ALTER TABLE favorite_artists ADD COLUMN avatar_url TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE favorite_artists ADD COLUMN added_at INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE playlists ADD COLUMN cover_url TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE playlists ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE play_history ADD COLUMN qualified INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE play_history ADD COLUMN play_count INTEGER NOT NULL DEFAULT 1",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE playlist_tracks ADD COLUMN position INTEGER NOT NULL DEFAULT 0",
        [],
    );

    Ok(conn)
}

fn load_tokens_from_disk(path: &Path) -> ApiTokens {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(tok) = serde_json::from_str::<ApiTokens>(&raw) {
            return tok;
        }
    }
    ApiTokens::default()
}

fn parse_duration_str(s: &str) -> u32 {
    let parts: Vec<u32> = s
        .split(':')
        .filter_map(|p| p.trim().parse::<u32>().ok())
        .collect();
    match parts.len() {
        2 => parts[0] * 60 + parts[1],
        3 => parts[0] * 3600 + parts[1] * 60 + parts[2],
        _ => 0,
    }
}

fn is_garbage_artist(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    matches!(
        low.as_str(),
        "" | "video"
            | "song"
            | "episode"
            | "topic"
            | "official"
            | "music"
            | "playlist"
            | "album"
            | "неизвестный исполнитель"
            | "unknown artist"
    )
}

fn clean_artist_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [" - Topic", "VEVO", "Official", "Music"] {
        if s.ends_with(suffix) && s.len() > suffix.len() + 1 {
            s = s[..s.len() - suffix.len()].trim().to_string();
        }
    }
    if is_garbage_artist(&s) {
        "Неизвестный исполнитель".to_string()
    } else {
        s
    }
}

fn clean_track_title_for_search(raw: &str) -> String {
    let re_num = Regex::new(r"^\d{1,3}\s*[\.\-\)]\s*").unwrap();
    let without_num = re_num.replace(raw.trim(), "").to_string();

    let re_tags = Regex::new(
        r"(?i)\s*[\(\[](official\s*(video|audio|lyric|mv)?|remaster(ed)?(\s*\d{4})?|explicit|clean|audio|lyrics?|hd|4k|feat\.?[^\)\]]*|ft\.?[^\)\]]*)[\)\]]",
    )
    .unwrap();
    let cleaned = re_tags.replace_all(&without_num, "").trim().to_string();
    if cleaned.is_empty() {
        without_num.trim().to_string()
    } else {
        cleaned
    }
}

fn normalize_key(artist: &str, title: &str) -> String {
    let clean_t = clean_track_title_for_search(title).to_lowercase();
    let clean_a = clean_artist_name(artist).to_lowercase();
    let norm_a: String = clean_a
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .collect();
    let norm_t: String = clean_t
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .collect();
    format!(
        "{}::{}",
        norm_a.split_whitespace().collect::<Vec<_>>().join(" "),
        norm_t.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

fn is_non_music_title(title: &str) -> bool {
    let low = title.to_lowercase();
    let bad_words = [
        "podcast",
        "episode",
        "interview",
        "audiobook",
        "health tips",
        "doctor plus",
        "full album",
        "подкаст",
        "интервью",
        "аудиокнига",
        "обзор",
    ];
    bad_words.iter().any(|w| low.contains(w))
}

fn extract_yt_initial_data(html: &str) -> Option<Value> {
    let markers = [
        "var ytInitialData = ",
        "window[\"ytInitialData\"] = ",
        "ytInitialData = ",
    ];
    for marker in markers {
        if let Some(start) = html.find(marker) {
            let rest = &html[start + marker.len()..];
            if let Some(end) = rest.find(";</script>") {
                let json_str = rest[..end].trim();
                if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn extract_best_yt_artist(vr: &Value) -> String {
    let paths = [
        "/ownerText/runs",
        "/longBylineText/runs",
        "/shortBylineText/runs",
    ];
    for path in paths {
        if let Some(runs) = vr.pointer(path).and_then(|v| v.as_array()) {
            for r in runs {
                if let Some(txt) = r.get("text").and_then(|v| v.as_str()) {
                    let t = txt.trim();
                    if t == "•" || t == "·" || t == "-" || t.is_empty() {
                        continue;
                    }
                    let cleaned = clean_artist_name(t);
                    if !is_garbage_artist(&cleaned) {
                        return cleaned;
                    }
                }
            }
        }
    }
    "Неизвестный исполнитель".to_string()
}

fn collect_video_renderers(val: &Value, out: &mut Vec<Track>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    match val {
        Value::Object(map) => {
            if let Some(vr) = map.get("videoRenderer") {
                if let Some(id) = vr.get("videoId").and_then(|v| v.as_str()) {
                    let title = vr
                        .pointer("/title/runs/0/text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Без названия")
                        .to_string();
                    let artist = extract_best_yt_artist(vr);
                    let dur_text = vr
                        .pointer("/lengthText/simpleText")
                        .and_then(|v| v.as_str())
                        .unwrap_or("0:00");
                    let duration_sec = parse_duration_str(dur_text);

                    if duration_sec >= 35
                        && duration_sec <= 900
                        && !is_non_music_title(&title)
                    {
                        let cover_url = format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", id);
                        if !out.iter().any(|t| t.id == id) {
                            out.push(Track {
                                id: id.to_string(),
                                source: "youtube".to_string(),
                                title,
                                artist,
                                album: "YouTube Music".to_string(),
                                duration_sec,
                                cover_url,
                                stream_url: None,
                            });
                        }
                    }
                }
            }
            for (_, v) in map {
                collect_video_renderers(v, out, limit);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_video_renderers(item, out, limit);
            }
        }
        _ => {}
    }
}

async fn search_youtube_fast(client: &Client, query: &str, limit: usize) -> Vec<Track> {
    let encoded = urlencoding::encode(query);
    let url = format!(
        "https://www.youtube.com/results?search_query={}&sp=EgIQAQ%253D%253D",
        encoded
    );
    let resp = match client
        .get(&url)
        .header("Accept-Language", "ru-RU,ru;q=0.9,en-US;q=0.8")
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let html = match resp.text().await {
        Ok(h) => h,
        Err(_) => return Vec::new(),
    };
    let mut tracks = Vec::new();
    if let Some(json) = extract_yt_initial_data(&html) {
        collect_video_renderers(&json, &mut tracks, limit);
    }
    tracks
}

async fn search_itunes_catalog(client: &Client, query: &str, limit: usize) -> Vec<Track> {
    let encoded = urlencoding::encode(query);
    let url = format!(
        "https://itunes.apple.com/search?term={}&entity=song&limit={}",
        encoded, limit
    );
    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let json: Value = match resp.json().await {
        Ok(j) => j,
        Err(_) => return Vec::new(),
    };

    let mut tracks = Vec::new();
    if let Some(results) = json.get("results").and_then(|v| v.as_array()) {
        for item in results {
            let track_id = item
                .get("trackId")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .to_string();
            let title = item
                .get("trackName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let artist = item
                .get("artistName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let album = item
                .get("collectionName")
                .and_then(|v| v.as_str())
                .unwrap_or("Spotify / Catalog")
                .to_string();
            let ms = item
                .get("trackTimeMillis")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let art = item
                .get("artworkUrl100")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .replace("100x100bb", "512x512bb");

            if !title.is_empty() && !artist.is_empty() {
                tracks.push(Track {
                    id: format!("sp_{}", track_id),
                    source: "spotify".to_string(),
                    title,
                    artist,
                    album,
                    duration_sec: (ms / 1000) as u32,
                    cover_url: art,
                    stream_url: None,
                });
            }
        }
    }
    tracks
}

async fn resolve_spotify_link(client: &Client, url: &str) -> Result<Vec<Track>, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Ошибка загрузки ссылки Spotify: {}", e))?;
    let html = resp
        .text()
        .await
        .map_err(|e| format!("Ошибка чтения страницы Spotify: {}", e))?;

    let re_title = Regex::new(r#"<meta property="og:title" content="([^"]+)""#).unwrap();
    let re_desc = Regex::new(r#"<meta property="og:description" content="([^"]+)""#).unwrap();

    let title = re_title
        .captures(&html)
        .and_then(|c| c.get(1))
        .map(|m| decode_basic_entities(m.as_str()))
        .unwrap_or_default();

    let desc = re_desc
        .captures(&html)
        .and_then(|c| c.get(1))
        .map(|m| decode_basic_entities(m.as_str()))
        .unwrap_or_default();

    let artist = desc
        .split('·')
        .next()
        .unwrap_or("")
        .replace("Listen to ", "")
        .replace(" on Spotify.", "")
        .trim()
        .to_string();

    if title.is_empty() {
        return Err("Не удалось распознать трек по ссылке Spotify".to_string());
    }

    let query = format!("{} {}", artist, title).trim().to_string();
    let mut found = search_itunes_catalog(client, &query, 5).await;
    if found.is_empty() {
        found = search_youtube_fast(client, &query, 5).await;
    }
    Ok(found)
}

#[tauri::command]
async fn unified_search(state: State<'_, AppState>, query: String) -> Result<Vec<Track>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());

    if trimmed.contains("open.spotify.com/track/") {
        return resolve_spotify_link(&client, trimmed).await;
    }

    let (yt_res, sp_res) = tokio::join!(
        search_youtube_fast(&client, trimmed, 16),
        search_itunes_catalog(&client, trimmed, 16)
    );

    let mut merged: Vec<Track> = Vec::new();
    let mut seen: Vec<(String, u32)> = Vec::new();

    let max_len = sp_res.len().max(yt_res.len());
    for i in 0..max_len {
        for candidate in [sp_res.get(i), yt_res.get(i)].into_iter().flatten() {
            let key = normalize_key(&candidate.artist, &candidate.title);
            let is_dup = seen.iter().any(|(k, dur)| {
                k == &key && (*dur as i32 - candidate.duration_sec as i32).abs() <= 4
            });
            if !is_dup {
                seen.push((key, candidate.duration_sec));
                merged.push(candidate.clone());
            }
        }
    }

    Ok(merged)
}

#[tauri::command]
async fn search_artists(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<ArtistSearchHit>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());

    let fav_set: HashSet<String> = {
        let db = state.db.lock().unwrap();
        let mut stmt = db
            .prepare("SELECT LOWER(name) FROM favorite_artists")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect()
    };

    let url = format!(
        "https://itunes.apple.com/search?term={}&entity=musicArtist&limit=6",
        urlencoding::encode(trimmed)
    );
    let mut hits: Vec<ArtistSearchHit> = Vec::new();

    if let Ok(resp) = client.get(&url).send().await {
        if let Ok(json) = resp.json::<Value>().await {
            if let Some(arr) = json.get("results").and_then(|v| v.as_array()) {
                for item in arr {
                    let name = item
                        .get("artistName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if name.is_empty() || is_garbage_artist(&name) {
                        continue;
                    }
                    let id = item.get("artistId").and_then(|v| v.as_i64());
                    let genre = item
                        .get("primaryGenreName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Исполнитель")
                        .to_string();

                    let avatar_url = if let Some(aid) = id {
                        fetch_artist_avatar_by_id(&client, aid).await
                    } else {
                        String::new()
                    };

                    hits.push(ArtistSearchHit {
                        id,
                        is_favorite: fav_set.contains(&name.to_lowercase()),
                        name,
                        genre,
                        avatar_url,
                    });
                }
            }
        }
    }

    Ok(hits)
}

async fn fetch_artist_avatar_by_id(client: &Client, artist_id: i64) -> String {
    let url = format!(
        "https://itunes.apple.com/lookup?id={}&entity=album&limit=2",
        artist_id
    );
    if let Ok(resp) = client.get(&url).send().await {
        if let Ok(json) = resp.json::<Value>().await {
            if let Some(arr) = json.get("results").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(art) = item.get("artworkUrl100").and_then(|v| v.as_str()) {
                        if !art.is_empty() {
                            return art.replace("100x100bb", "512x512bb");
                        }
                    }
                }
            }
        }
    }
    String::new()
}

#[tauri::command]
async fn resolve_stream_url(state: State<'_, AppState>, track: Track) -> Result<String, String> {
    if track.source == "local" {
        return Ok(track.stream_url.unwrap_or(track.id));
    }

    let uid = format!("{}:{}", track.source, track.id);
    {
        let db = state.db.lock().unwrap();
        let cached_path: Option<String> = db
            .query_row(
                "SELECT file_path FROM offline_tracks WHERE uid = ?1",
                params![uid],
                |row| row.get(0),
            )
            .ok();

        if let Some(p) = cached_path {
            if Path::new(&p).exists() {
                let url = format!("file:///{}", p.replace('\\', "/"));
                return Ok(url);
            }
        }
    }

    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());

    let video_id = if track.source == "youtube" && track.id.len() == 11 {
        track.id.clone()
    } else {
        let clean_title = clean_track_title_for_search(&track.title);
        let clean_artist = clean_artist_name(&track.artist);
        let q = format!("{} - {} audio", clean_artist, clean_title);
        let candidates = search_youtube_fast(&client, &q, 6).await;

        pick_best_matching_video(&candidates, &clean_artist, &clean_title, track.duration_sec)
            .ok_or_else(|| "Не найден точный аудиопоток для этого трека".to_string())?
    };

    let yt_watch = format!("https://www.youtube.com/watch?v={}", video_id);
    let mut cmd = create_hidden_tokio_command_path(&state.yt_dlp_path);
    cmd.args([
        "-f",
        "bestaudio[ext=m4a]/bestaudio/best",
        "-g",
        "--no-playlist",
        "--no-warnings",
        &yt_watch,
    ]);
    if let Some(ref p) = proxy {
        cmd.args(["--proxy", p]);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("Не удалось запустить yt-dlp (проверьте PATH): {}", e))?;

    if !output.status.success() {
        let err_str = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "yt-dlp ошибка: {}",
            err_str.lines().next().unwrap_or("неизвестно")
        ));
    }

    let stream = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();

    if stream.is_empty() {
        return Err("yt-dlp вернул пустую ссылку потока".to_string());
    }
    Ok(stream)
}

fn pick_best_matching_video(
    candidates: &[Track],
    target_artist: &str,
    target_title: &str,
    target_dur: u32,
) -> Option<String> {
    if candidates.is_empty() {
        return None;
    }
    let low_artist = target_artist.to_lowercase();
    let low_title = target_title.to_lowercase();

    let mut best_id = candidates[0].id.clone();
    let mut best_score: i32 = i32::MIN;

    for (idx, c) in candidates.iter().enumerate() {
        let mut score: i32 = -(idx as i32 * 4);
        let c_title = c.title.to_lowercase();
        let c_artist = c.artist.to_lowercase();

        if c_title.contains(&low_title) {
            score += 45;
        }
        if c_artist.contains(&low_artist) || c_title.contains(&low_artist) {
            score += 35;
        }
        if target_dur > 0 && c.duration_sec > 0 {
            let diff = (target_dur as i32 - c.duration_sec as i32).abs();
            if diff <= 4 {
                score += 60;
            } else if diff <= 10 {
                score += 25;
            } else if diff > 25 {
                score -= 70;
            }
        }
        if score > best_score {
            best_score = score;
            best_id = c.id.clone();
        }
    }
    Some(best_id)
}

#[tauri::command]
fn record_track_listen(
    state: State<'_, AppState>,
    track: Track,
    listened_sec: u32,
) -> Result<(), String> {
    if is_garbage_artist(&track.artist) {
        return Ok(());
    }
    let db = state.db.lock().unwrap();
    let uid = format!("{}:{}", track.source, track.id);

    let qualified = if track.duration_sec > 0 {
        (listened_sec * 100 / track.duration_sec) >= 40 || listened_sec >= 45
    } else {
        listened_sec >= 45
    };

    let existing: Option<(i64, i32, i32)> = db
        .query_row(
            "SELECT id, qualified, play_count FROM play_history WHERE uid = ?1",
            params![uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();

    if let Some((row_id, prev_qual, prev_count)) = existing {
        let new_qual = if prev_qual == 1 || qualified { 1 } else { 0 };
        let new_count = if qualified { prev_count + 1 } else { prev_count };
        db.execute(
            "UPDATE play_history SET qualified = ?1, play_count = ?2, played_at = ?3 WHERE id = ?4",
            params![new_qual, new_count, current_timestamp(), row_id],
        )
        .map_err(|e| e.to_string())?;
    } else {
        db.execute(
            "INSERT INTO play_history (uid, track_id, source, title, artist, album, duration_sec, cover_url, qualified, play_count, played_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10)",
            params![
                uid,
                track.id,
                track.source,
                track.title,
                track.artist,
                track.album,
                track.duration_sec,
                track.cover_url,
                if qualified { 1 } else { 0 },
                current_timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn generate_zirconflow(
    state: State<'_, AppState>,
    mode: String,
    seed_track: Option<Track>,
    artist_name: Option<String>,
    exclude_ids: Option<Vec<String>>,
) -> Result<Vec<FlowRecommendation>, String> {
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());
    let excluded: HashSet<String> = exclude_ids.unwrap_or_default().into_iter().collect();

    let mut seeds: Vec<(String, String)> = Vec::new();
    {
        let db = state.db.lock().unwrap();
        if mode == "artist" {
            if let Some(ref a) = artist_name {
                if !is_garbage_artist(a) {
                    seeds.push((format!("{} official audio", a), format!("Поток по артисту {}", a)));
                    seeds.push((format!("{} best songs", a), format!("Лучшее от {}", a)));
                }
            }
        } else if mode == "track" {
            if let Some(ref st) = seed_track {
                let clean_t = clean_track_title_for_search(&st.title);
                seeds.push((
                    format!("{} {} similar songs", st.artist, clean_t),
                    format!("Похоже на «{}»", clean_t),
                ));
                if !is_garbage_artist(&st.artist) {
                    seeds.push((
                        format!("{} best tracks", st.artist),
                        format!("Ещё от {}", st.artist),
                    ));
                }
            }
        } else {
            if let Ok(mut stmt) =
                db.prepare("SELECT name FROM favorite_artists ORDER BY added_at DESC LIMIT 3")
            {
                let fav_arts: Vec<String> = stmt
                    .query_map([], |r| r.get(0))
                    .ok()
                    .map(|rows| rows.filter_map(|r| r.ok()).collect())
                    .unwrap_or_default();
                for art in fav_arts {
                    if !is_garbage_artist(&art) {
                        seeds.push((
                            format!("{} top songs", art),
                            format!("Избранный артист: {}", art),
                        ));
                    }
                }
            }

            if let Ok(mut stmt) =
                db.prepare("SELECT DISTINCT artist FROM liked_tracks ORDER BY added_at DESC LIMIT 4")
            {
                let liked_arts: Vec<String> = stmt
                    .query_map([], |r| r.get(0))
                    .ok()
                    .map(|rows| rows.filter_map(|r| r.ok()).collect())
                    .unwrap_or_default();
                for art in liked_arts {
                    if !is_garbage_artist(&art) && !seeds.iter().any(|(_, r)| r.contains(&art)) {
                        seeds.push((
                            format!("{} official audio", art),
                            format!("По вашим лайкам: {}", art),
                        ));
                    }
                }
            }

            if let Ok(mut stmt) = db.prepare(
                "SELECT DISTINCT artist FROM play_history WHERE qualified = 1 ORDER BY played_at DESC LIMIT 3",
            ) {
                let hist_arts: Vec<String> = stmt
                    .query_map([], |r| r.get(0))
                    .ok()
                    .map(|rows| rows.filter_map(|r| r.ok()).collect())
                    .unwrap_or_default();
                for art in hist_arts {
                    if !is_garbage_artist(&art) && !seeds.iter().any(|(_, r)| r.contains(&art)) {
                        seeds.push((
                            format!("{} songs", art),
                            format!("Часто слушаете: {}", art),
                        ));
                    }
                }
            }
        }
    }

    if seeds.is_empty() {
        seeds.push((
            "indie alternative rock hits official audio".to_string(),
            "Стартовый микс ZirconFlow".to_string(),
        ));
        seeds.push((
            "electronic synthwave chill official audio".to_string(),
            "Атмосфера ZirconFlow".to_string(),
        ));
    }

    let mut recommendations = Vec::new();
    let mut seen_keys = HashSet::new();

    for (query, reason) in seeds.into_iter().take(5) {
        let found = search_youtube_fast(&client, &query, 8).await;
        for tr in found {
            if excluded.contains(&tr.id) {
                continue;
            }
            if is_garbage_artist(&tr.artist) || tr.duration_sec < 45 || tr.duration_sec > 600 {
                continue;
            }
            let key = normalize_key(&tr.artist, &tr.title);
            if seen_keys.insert(key) {
                recommendations.push(FlowRecommendation {
                    track: tr,
                    reason: reason.clone(),
                });
            }
        }
    }

    Ok(recommendations)
}

#[tauri::command]
async fn fetch_lyrics(
    state: State<'_, AppState>,
    artist: String,
    title: String,
) -> Result<LyricsResult, String> {
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());

    let clean_title = clean_track_title_for_search(&title);
    let clean_art = clean_artist_name(&artist);

    let url = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}",
        urlencoding::encode(&clean_art),
        urlencoding::encode(&clean_title)
    );

    if let Ok(resp) = client.get(&url).send().await {
        if let Ok(json) = resp.json::<Value>().await {
            let synced = json
                .get("syncedLyrics")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let plain = json
                .get("plainLyrics")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if synced.is_some() || plain.is_some() {
                return Ok(LyricsResult {
                    plain_lyrics: plain,
                    synced_lyrics: synced,
                });
            }
        }
    }

    let search_url = format!(
        "https://lrclib.net/api/search?q={}",
        urlencoding::encode(&format!("{} {}", clean_art, clean_title))
    );
    if let Ok(resp) = client.get(&search_url).send().await {
        if let Ok(Value::Array(arr)) = resp.json::<Value>().await {
            if let Some(first) = arr.first() {
                let synced = first
                    .get("syncedLyrics")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let plain = first
                    .get("plainLyrics")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                return Ok(LyricsResult {
                    plain_lyrics: plain,
                    synced_lyrics: synced,
                });
            }
        }
    }

    Ok(LyricsResult {
        plain_lyrics: None,
        synced_lyrics: None,
    })
}

#[tauri::command]
fn toggle_like(state: State<'_, AppState>, track: Track) -> Result<bool, String> {
    let db = state.db.lock().unwrap();
    let uid = format!("{}:{}", track.source, track.id);
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM liked_tracks WHERE uid = ?1)",
            params![uid],
            |r| r.get(0),
        )
        .unwrap_or(false);

    if exists {
        db.execute("DELETE FROM liked_tracks WHERE uid = ?1", params![uid])
            .map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        db.execute(
            "INSERT INTO liked_tracks (uid, id, source, title, artist, album, duration_sec, cover_url, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                uid,
                track.id,
                track.source,
                track.title,
                track.artist,
                track.album,
                track.duration_sec,
                track.cover_url,
                current_timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
fn get_liked_tracks(state: State<'_, AppState>) -> Result<Vec<Track>, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT id, source, title, artist, album, duration_sec, cover_url FROM liked_tracks ORDER BY added_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Track {
                id: r.get(0)?,
                source: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                album: r.get(4)?,
                duration_sec: r.get(5)?,
                cover_url: r.get(6)?,
                stream_url: None,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[tauri::command]
fn get_history_tracks(state: State<'_, AppState>) -> Result<Vec<Track>, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT track_id, source, title, artist, album, duration_sec, cover_url FROM play_history ORDER BY played_at DESC LIMIT 60")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Track {
                id: r.get(0)?,
                source: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                album: r.get(4)?,
                duration_sec: r.get(5)?,
                cover_url: r.get(6)?,
                stream_url: None,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[tauri::command]
async fn download_track_offline(state: State<'_, AppState>, track: Track) -> Result<(), String> {
    let uid = format!("{}:{}", track.source, track.id);
    let safe_name = format!(
        "{}_{}.m4a",
        track.source,
        track.id.replace(|c: char| !c.is_alphanumeric(), "_")
    );
    let dest_path = state.offline_dir.join(&safe_name);
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());

    let video_id = if track.source == "youtube" && track.id.len() == 11 {
        track.id.clone()
    } else {
        let clean_title = clean_track_title_for_search(&track.title);
        let clean_artist = clean_artist_name(&track.artist);
        let q = format!("{} - {} audio", clean_artist, clean_title);
        let yt = search_youtube_fast(&client, &q, 6).await;
        pick_best_matching_video(&yt, &clean_artist, &clean_title, track.duration_sec)
            .ok_or_else(|| "Не найден источник для скачивания".to_string())?
    };

    let yt_watch = format!("https://www.youtube.com/watch?v={}", video_id);
    let mut cmd = create_hidden_tokio_command_path(&state.yt_dlp_path);
    cmd.args([
        "-f",
        "bestaudio[ext=m4a]/bestaudio",
        "--no-playlist",
        "-o",
        dest_path.to_str().unwrap_or("track.m4a"),
        &yt_watch,
    ]);
    if let Some(ref p) = proxy {
        cmd.args(["--proxy", p]);
    }
    let status = cmd
        .status()
        .await
        .map_err(|e| format!("Ошибка запуска yt-dlp: {}", e))?;

    if !status.success() || !dest_path.exists() {
        return Err("Не удалось сохранить аудиофайл на диск".to_string());
    }

    let file_size = fs::metadata(&dest_path).map(|m| m.len()).unwrap_or(0);
    {
        let db = state.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO offline_tracks (uid, id, source, title, artist, album, duration_sec, cover_url, file_path, file_size, downloaded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                uid,
                track.id,
                track.source,
                track.title,
                track.artist,
                track.album,
                track.duration_sec,
                track.cover_url,
                dest_path.to_string_lossy().to_string(),
                file_size as i64,
                current_timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        enforce_cache_limit(&db);
    }
    Ok(())
}

fn enforce_cache_limit(db: &Connection) {
    let limit_mb: u64 = db
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'cache_limit_mb'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2048);

    if limit_mb == 0 {
        return;
    }
    let max_bytes = limit_mb * 1024 * 1024;
    let mut stmt = match db.prepare(
        "SELECT uid, file_path, file_size FROM offline_tracks ORDER BY downloaded_at ASC",
    ) {
        Ok(s) => s,
        Err(_) => return,
    };
    let items: Vec<(String, String, u64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64)))
        .ok()
        .map(|rows| rows.filter_map(|r| r.ok()).collect())
        .unwrap_or_default();

    let mut total: u64 = items.iter().map(|i| i.2).sum();
    for (uid, path, sz) in items {
        if total <= max_bytes {
            break;
        }
        let _ = fs::remove_file(&path);
        let _ = db.execute("DELETE FROM offline_tracks WHERE uid = ?1", params![uid]);
        total = total.saturating_sub(sz);
    }
}

#[tauri::command]
fn get_offline_tracks(state: State<'_, AppState>) -> Result<Vec<Track>, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT id, source, title, artist, album, duration_sec, cover_url FROM offline_tracks ORDER BY downloaded_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Track {
                id: r.get(0)?,
                source: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                album: r.get(4)?,
                duration_sec: r.get(5)?,
                cover_url: r.get(6)?,
                stream_url: None,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[tauri::command]
fn delete_offline_track(state: State<'_, AppState>, track: Track) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    let uid = format!("{}:{}", track.source, track.id);
    if let Ok(path) = db.query_row::<String, _, _>(
        "SELECT file_path FROM offline_tracks WHERE uid = ?1",
        params![uid],
        |r| r.get(0),
    ) {
        let _ = fs::remove_file(path);
    }
    db.execute("DELETE FROM offline_tracks WHERE uid = ?1", params![uid])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn get_cache_info(state: State<'_, AppState>) -> Result<CacheInfo, String> {
    let db = state.db.lock().unwrap();
    let limit_mb: u64 = db
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'cache_limit_mb'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2048);

    let (total_bytes, track_count): (i64, i64) = db
        .query_row(
            "SELECT COALESCE(SUM(file_size), 0), COUNT(*) FROM offline_tracks",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, 0));

    Ok(CacheInfo {
        total_bytes: total_bytes as u64,
        track_count: track_count as usize,
        limit_mb,
    })
}

#[tauri::command]
fn set_cache_limit(state: State<'_, AppState>, limit_mb: u64) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    db.execute(
        "INSERT OR REPLACE INTO app_settings (key, value) VALUES ('cache_limit_mb', ?1)",
        params![limit_mb.to_string()],
    )
    .map_err(|e| e.to_string())?;
    enforce_cache_limit(&db);
    Ok(())
}

#[tauri::command]
fn clear_offline_cache(state: State<'_, AppState>) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    if let Ok(mut stmt) = db.prepare("SELECT file_path FROM offline_tracks") {
        let paths: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .ok()
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }
    db.execute("DELETE FROM offline_tracks", [])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn get_artist_page(
    state: State<'_, AppState>,
    artist_name: String,
    artist_id: Option<i64>,
    hint_track: Option<String>,
) -> Result<ArtistPageData, String> {
    if is_garbage_artist(&artist_name) {
        return Err("Неизвестный исполнитель".to_string());
    }
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());

    let resolved_artist = resolve_disambiguated_artist(
        &client,
        &artist_name,
        artist_id,
        hint_track.as_deref(),
    )
    .await;

    let (top_tracks, albums_raw) = if let Some((aid, ref _genre)) = resolved_artist {
        tokio::join!(
            fetch_itunes_artist_songs(&client, aid, &artist_name),
            fetch_itunes_artist_albums(&client, aid)
        )
    } else {
        let fallback_q = format!("{} official audio", artist_name);
        tokio::join!(
            search_youtube_fast(&client, &fallback_q, 12),
            fetch_artist_albums_fallback(&client, &artist_name)
        )
    };

    let genre = resolved_artist
        .as_ref()
        .map(|(_, g)| g.clone())
        .unwrap_or_else(|| "Исполнитель".to_string());

    let avatar_url = albums_raw
        .first()
        .map(|a| a.1.clone())
        .or_else(|| top_tracks.first().map(|t| t.cover_url.clone()))
        .unwrap_or_default();

    let (is_favorite, fav_album_keys): (bool, HashSet<String>) = {
        let db = state.db.lock().unwrap();
        let fav_art = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM favorite_artists WHERE LOWER(name) = LOWER(?1))",
                params![artist_name],
                |r| r.get(0),
            )
            .unwrap_or(false);
        let mut stmt = db.prepare("SELECT key FROM favorite_albums").unwrap();
        let keys: HashSet<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        (fav_art, keys)
    };

    let releases = albums_raw
        .into_iter()
        .map(|(title, cover_url)| {
            let key = format!("{}::{}", artist_name.to_lowercase(), title.to_lowercase());
            ReleaseItem {
                title,
                cover_url,
                is_favorite: fav_album_keys.contains(&key),
            }
        })
        .collect();

    Ok(ArtistPageData {
        name: artist_name,
        genre,
        avatar_url,
        is_favorite,
        top_tracks,
        releases,
    })
}

async fn resolve_disambiguated_artist(
    client: &Client,
    artist_name: &str,
    explicit_id: Option<i64>,
    hint_track: Option<&str>,
) -> Option<(i64, String)> {
    if let Some(id) = explicit_id {
        return Some((id, "Исполнитель".to_string()));
    }
    let url = format!(
        "https://itunes.apple.com/search?term={}&entity=musicArtist&limit=6",
        urlencoding::encode(artist_name)
    );
    let json: Value = client.get(&url).send().await.ok()?.json().await.ok()?;
    let results = json.get("results")?.as_array()?;

    let mut exact_matches: Vec<(i64, String)> = Vec::new();
    for item in results {
        let name = item.get("artistName").and_then(|v| v.as_str()).unwrap_or("");
        if name.eq_ignore_ascii_case(artist_name.trim()) {
            if let Some(id) = item.get("artistId").and_then(|v| v.as_i64()) {
                let genre = item
                    .get("primaryGenreName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Исполнитель")
                    .to_string();
                exact_matches.push((id, genre));
            }
        }
    }

    if exact_matches.len() <= 1 {
        return exact_matches.into_iter().next();
    }

    if let Some(hint) = hint_track {
        let clean_hint = clean_track_title_for_search(hint).to_lowercase();
        for (aid, genre) in &exact_matches {
            let songs = fetch_itunes_artist_songs(client, *aid, artist_name).await;
            if songs
                .iter()
                .any(|s| clean_track_title_for_search(&s.title).to_lowercase().contains(&clean_hint))
            {
                return Some((*aid, genre.clone()));
            }
        }
    }

    exact_matches.into_iter().next()
}

async fn fetch_itunes_artist_songs(
    client: &Client,
    artist_id: i64,
    artist_name: &str,
) -> Vec<Track> {
    let url = format!(
        "https://itunes.apple.com/lookup?id={}&entity=song&limit=15",
        artist_id
    );
    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let json: Value = match resp.json().await {
        Ok(j) => j,
        Err(_) => return Vec::new(),
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = json.get("results").and_then(|v| v.as_array()) {
        for item in arr {
            if item.get("wrapperType").and_then(|v| v.as_str()) != Some("track") {
                continue;
            }
            let title = item
                .get("trackName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if title.is_empty() || !seen.insert(title.to_lowercase()) {
                continue;
            }
            let tid = item
                .get("trackId")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .to_string();
            let album = item
                .get("collectionName")
                .and_then(|v| v.as_str())
                .unwrap_or("Релиз")
                .to_string();
            let ms = item
                .get("trackTimeMillis")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let cover = item
                .get("artworkUrl100")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .replace("100x100bb", "512x512bb");

            out.push(Track {
                id: format!("sp_{}", tid),
                source: "spotify".to_string(),
                title,
                artist: artist_name.to_string(),
                album,
                duration_sec: (ms / 1000) as u32,
                cover_url: cover,
                stream_url: None,
            });
        }
    }
    out
}

async fn fetch_itunes_artist_albums(client: &Client, artist_id: i64) -> Vec<(String, String)> {
    let url = format!(
        "https://itunes.apple.com/lookup?id={}&entity=album&limit=16",
        artist_id
    );
    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let json: Value = match resp.json().await {
        Ok(j) => j,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = json.get("results").and_then(|v| v.as_array()) {
        for item in arr {
            if item.get("wrapperType").and_then(|v| v.as_str()) != Some("collection") {
                continue;
            }
            let title = item
                .get("collectionName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let cover = item
                .get("artworkUrl100")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .replace("100x100bb", "512x512bb");
            if !title.is_empty() && seen.insert(title.to_lowercase()) {
                out.push((title, cover));
            }
        }
    }
    out
}

async fn fetch_artist_albums_fallback(client: &Client, artist: &str) -> Vec<(String, String)> {
    let url = format!(
        "https://itunes.apple.com/search?term={}&entity=album&limit=14",
        urlencoding::encode(artist)
    );
    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let json: Value = match resp.json().await {
        Ok(j) => j,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = json.get("results").and_then(|v| v.as_array()) {
        for item in arr {
            let a_name = item.get("artistName").and_then(|v| v.as_str()).unwrap_or("");
            if !a_name.eq_ignore_ascii_case(artist.trim()) {
                continue;
            }
            let title = item
                .get("collectionName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let cover = item
                .get("artworkUrl100")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .replace("100x100bb", "512x512bb");
            if !title.is_empty() && seen.insert(title.to_lowercase()) {
                out.push((title, cover));
            }
        }
    }
    out
}

#[tauri::command]
async fn get_album_tracks(
    state: State<'_, AppState>,
    artist: String,
    title: String,
) -> Result<Vec<Track>, String> {
    let proxy = state.active_proxy.lock().unwrap().clone();
    let client = build_http_client(proxy.as_deref());
    let mut tracks = search_itunes_catalog(&client, &format!("{} {}", artist, title), 22).await;
    tracks.retain(|t| {
        t.artist.eq_ignore_ascii_case(artist.trim())
            || t.album.to_lowercase().contains(&title.to_lowercase())
    });
    if tracks.is_empty() {
        tracks = search_youtube_fast(&client, &format!("{} {} audio", artist, title), 16).await;
    }
    Ok(tracks)
}

#[tauri::command]
fn toggle_favorite_artist(
    state: State<'_, AppState>,
    name: String,
    avatar_url: String,
) -> Result<bool, String> {
    if is_garbage_artist(&name) {
        return Err("Нельзя добавить неизвестного исполнителя".to_string());
    }
    let db = state.db.lock().unwrap();
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM favorite_artists WHERE LOWER(name) = LOWER(?1))",
            params![name],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if exists {
        db.execute(
            "DELETE FROM favorite_artists WHERE LOWER(name) = LOWER(?1)",
            params![name],
        )
        .map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        db.execute(
            "INSERT INTO favorite_artists (name, avatar_url, added_at) VALUES (?1, ?2, ?3)",
            params![name, avatar_url, current_timestamp()],
        )
        .map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
fn get_favorite_artists(state: State<'_, AppState>) -> Result<Vec<FavoriteArtist>, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT name, avatar_url FROM favorite_artists ORDER BY added_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(FavoriteArtist {
                name: r.get(0)?,
                avatar_url: r.get(1)?,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[tauri::command]
fn toggle_favorite_album(
    state: State<'_, AppState>,
    title: String,
    artist: String,
    cover_url: String,
) -> Result<bool, String> {
    let db = state.db.lock().unwrap();
    let key = format!("{}::{}", artist.to_lowercase(), title.to_lowercase());
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM favorite_albums WHERE key = ?1)",
            params![key],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if exists {
        db.execute("DELETE FROM favorite_albums WHERE key = ?1", params![key])
            .map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        db.execute(
            "INSERT INTO favorite_albums (key, title, artist, cover_url, added_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![key, title, artist, cover_url, current_timestamp()],
        )
        .map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
fn get_favorite_albums(state: State<'_, AppState>) -> Result<Vec<FavoriteAlbum>, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT title, artist, cover_url FROM favorite_albums ORDER BY added_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(FavoriteAlbum {
                title: r.get(0)?,
                artist: r.get(1)?,
                cover_url: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[tauri::command]
fn create_playlist(
    state: State<'_, AppState>,
    name: String,
    cover_url: String,
) -> Result<i64, String> {
    let db = state.db.lock().unwrap();
    db.execute(
        "INSERT INTO playlists (name, cover_url, created_at) VALUES (?1, ?2, ?3)",
        params![name, cover_url, current_timestamp()],
    )
    .map_err(|e| e.to_string())?;
    Ok(db.last_insert_rowid())
}

#[tauri::command]
fn update_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    name: String,
    cover_url: String,
) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    db.execute(
        "UPDATE playlists SET name = ?1, cover_url = ?2 WHERE id = ?3",
        params![name, cover_url, playlist_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn delete_playlist(state: State<'_, AppState>, playlist_id: i64) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    db.execute(
        "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
        params![playlist_id],
    )
    .map_err(|e| e.to_string())?;
    db.execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn add_track_to_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    track: Track,
) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    let uid = format!("{}:{}", track.source, track.id);
    let next_pos: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_tracks WHERE playlist_id = ?1",
            params![playlist_id],
            |r| r.get(0),
        )
        .unwrap_or(0);

    db.execute(
        "INSERT OR REPLACE INTO playlist_tracks (playlist_id, uid, track_id, source, title, artist, album, duration_sec, cover_url, position, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            playlist_id,
            uid,
            track.id,
            track.source,
            track.title,
            track.artist,
            track.album,
            track.duration_sec,
            track.cover_url,
            next_pos,
            current_timestamp()
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn remove_track_from_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    track: Track,
) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    let uid = format!("{}:{}", track.source, track.id);
    db.execute(
        "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND uid = ?2",
        params![playlist_id, uid],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn reorder_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
    ordered_uids: Vec<String>,
) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    for (idx, uid) in ordered_uids.iter().enumerate() {
        db.execute(
            "UPDATE playlist_tracks SET position = ?1 WHERE playlist_id = ?2 AND uid = ?3",
            params![idx as i64, playlist_id, uid],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn get_playlists(state: State<'_, AppState>) -> Result<Vec<UserPlaylist>, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT id, name, cover_url FROM playlists ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let pl_rows: Vec<(i64, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();

    let mut result = Vec::new();
    for (id, name, mut cover_url) in pl_rows {
        let mut t_stmt = db
            .prepare("SELECT track_id, source, title, artist, album, duration_sec, cover_url FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC, added_at ASC")
            .map_err(|e| e.to_string())?;
        let tracks: Vec<Track> = t_stmt
            .query_map(params![id], |r| {
                Ok(Track {
                    id: r.get(0)?,
                    source: r.get(1)?,
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    album: r.get(4)?,
                    duration_sec: r.get(5)?,
                    cover_url: r.get(6)?,
                    stream_url: None,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        if cover_url.is_empty() {
            if let Some(first) = tracks.first() {
                cover_url = first.cover_url.clone();
            }
        }

        result.push(UserPlaylist {
            id,
            name,
            cover_url,
            tracks,
        });
    }
    Ok(result)
}

#[tauri::command]
async fn import_external_playlist(
    state: State<'_, AppState>,
    url: String,
    custom_name: Option<String>,
) -> Result<UserPlaylist, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Укажите ссылку на плейлист".to_string());
    }
    let proxy = state.active_proxy.lock().unwrap().clone();

    let mut imported_tracks: Vec<Track> = Vec::new();
    let mut detected_name = custom_name.unwrap_or_default();

    if trimmed.contains("youtube.com") || trimmed.contains("youtu.be") {
        let mut cmd = create_hidden_tokio_command_path(&state.yt_dlp_path);
        cmd.args(["--flat-playlist", "-J", trimmed]);
        if let Some(ref p) = proxy {
            cmd.args(["--proxy", p]);
        }
        let out = cmd
            .output()
            .await
            .map_err(|e| format!("Ошибка yt-dlp при импорте: {}", e))?;
        let json: Value = serde_json::from_slice(&out.stdout)
            .map_err(|_| "Не удалось прочитать список треков плейлиста YouTube".to_string())?;

        if detected_name.is_empty() {
            detected_name = json
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Импорт YouTube")
                .to_string();
        }
        if let Some(entries) = json.get("entries").and_then(|v| v.as_array()) {
            for e in entries.iter().take(80) {
                let id = e.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let title = e
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Трек")
                    .to_string();
                let artist = clean_artist_name(
                    e.get("uploader")
                        .or_else(|| e.get("channel"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Исполнитель"),
                );
                let dur = e.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
                if !id.is_empty() && title != "[Deleted video]" && title != "[Private video]" {
                    imported_tracks.push(Track {
                        id: id.clone(),
                        source: "youtube".to_string(),
                        title,
                        artist,
                        album: detected_name.clone(),
                        duration_sec: dur,
                        cover_url: format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", id),
                        stream_url: None,
                    });
                }
            }
        }
    } else if trimmed.contains("spotify.com/playlist/") {
        let client = build_http_client(proxy.as_deref());
        let html = client
            .get(trimmed)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())?;

        if detected_name.is_empty() {
            let re = Regex::new(r#"<meta property="og:title" content="([^"]+)""#).unwrap();
            detected_name = re
                .captures(&html)
                .and_then(|c| c.get(1))
                .map(|m| decode_basic_entities(m.as_str()))
                .unwrap_or_else(|| "Импорт Spotify".to_string());
        }

        let re_item = Regex::new(r#"aria-label="([^"]+)"#).unwrap();
        let mut queries = Vec::new();
        for cap in re_item.captures_iter(&html) {
            let label = decode_basic_entities(&cap[1]);
            if label.contains(" - ") && label.len() < 120 {
                queries.push(label);
            }
        }
        queries.dedup();
        for q in queries.into_iter().take(35) {
            let found = search_itunes_catalog(&client, &q, 1).await;
            if let Some(t) = found.into_iter().next() {
                imported_tracks.push(t);
            }
        }
    } else {
        return Err("Поддерживаются только ссылки YouTube Music / YouTube и Spotify".to_string());
    }

    if imported_tracks.is_empty() {
        return Err("Плейлист пуст или недоступен (проверьте, что он публичный)".to_string());
    }
    if detected_name.is_empty() {
        detected_name = "Импортированный плейлист".to_string();
    }

    let cover_url = imported_tracks
        .first()
        .map(|t| t.cover_url.clone())
        .unwrap_or_default();

    let pl_id = {
        let db = state.db.lock().unwrap();
        db.execute(
            "INSERT INTO playlists (name, cover_url, created_at) VALUES (?1, ?2, ?3)",
            params![detected_name, cover_url, current_timestamp()],
        )
        .map_err(|e| e.to_string())?;
        let id = db.last_insert_rowid();
        for (idx, tr) in imported_tracks.iter().enumerate() {
            let uid = format!("{}:{}", tr.source, tr.id);
            let _ = db.execute(
                "INSERT OR IGNORE INTO playlist_tracks (playlist_id, uid, track_id, source, title, artist, album, duration_sec, cover_url, position, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    uid,
                    tr.id,
                    tr.source,
                    tr.title,
                    tr.artist,
                    tr.album,
                    tr.duration_sec,
                    tr.cover_url,
                    idx as i64,
                    current_timestamp()
                ],
            );
        }
        id
    };

    Ok(UserPlaylist {
        id: pl_id,
        name: detected_name,
        cover_url,
        tracks: imported_tracks,
    })
}

#[tauri::command]
fn get_user_profile(state: State<'_, AppState>) -> UserProfile {
    let db = state.db.lock().unwrap();
    db.query_row(
        "SELECT value FROM app_settings WHERE key = 'user_profile'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|raw| serde_json::from_str::<UserProfile>(&raw).ok())
    .unwrap_or_default()
}

#[tauri::command]
fn save_user_profile(state: State<'_, AppState>, profile: UserProfile) -> Result<(), String> {
    let db = state.db.lock().unwrap();
    let raw = serde_json::to_string(&profile).map_err(|e| e.to_string())?;
    db.execute(
        "INSERT OR REPLACE INTO app_settings (key, value) VALUES ('user_profile', ?1)",
        params![raw],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn get_wrapped_stats(state: State<'_, AppState>) -> Result<WrappedStats, String> {
    let db = state.db.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT COALESCE(title, ''), COALESCE(artist, ''), COALESCE(duration_sec, 0), COALESCE(cover_url, ''), COALESCE(play_count, 1) FROM play_history")
        .map_err(|e| e.to_string())?;

    let rows: Vec<(String, String, u32, String, u32)> = stmt
        .query_map([], |r| {
            let dur: i64 = r.get(2).unwrap_or(0);
            let cnt: i64 = r.get(4).unwrap_or(1);
            Ok((
                r.get(0).unwrap_or_default(),
                r.get(1).unwrap_or_default(),
                dur.max(0) as u32,
                r.get(3).unwrap_or_default(),
                cnt.max(1) as u32,
            ))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();

    let mut total_plays: u32 = 0;
    let mut total_sec: u64 = 0;
    let mut artist_map: HashMap<String, (u32, String)> = HashMap::new();
    let mut track_list: Vec<WrappedTrackStat> = Vec::new();

    for (title, artist, dur, cover, count) in rows {
        let plays = count.max(1);
        total_plays += plays;
        total_sec += (dur as u64) * (plays as u64);

        if !is_garbage_artist(&artist) {
            let entry = artist_map
                .entry(artist.clone())
                .or_insert((0, cover.clone()));
            entry.0 += plays;
            if entry.1.is_empty() && !cover.is_empty() {
                entry.1 = cover.clone();
            }
        }

        if !title.is_empty() {
            track_list.push(WrappedTrackStat {
                title,
                artist,
                plays,
                cover_url: cover,
            });
        }
    }

    let mut top_artists: Vec<WrappedArtistStat> = artist_map
        .into_iter()
        .map(|(name, (plays, cover_url))| WrappedArtistStat {
            name,
            plays,
            cover_url,
        })
        .collect();
    top_artists.sort_by(|a, b| b.plays.cmp(&a.plays));
    top_artists.truncate(5);

    track_list.sort_by(|a, b| b.plays.cmp(&a.plays));
    track_list.truncate(5);

    Ok(WrappedStats {
        total_plays,
        total_minutes: (total_sec / 60) as u32,
        top_artists,
        top_tracks: track_list,
    })
}

#[tauri::command]
fn export_library_backup(state: State<'_, AppState>) -> Result<String, String> {
    let profile = get_user_profile(state.clone());
    let liked = get_liked_tracks(state.clone())?;
    let artists = get_favorite_artists(state.clone())?;
    let albums = get_favorite_albums(state.clone())?;
    let playlists = get_playlists(state.clone())?;

    let backup = json!({
        "app": "ZirconMusic",
        "version": "0.4.0",
        "exported_at": current_timestamp(),
        "profile": profile,
        "liked_tracks": liked,
        "favorite_artists": artists,
        "favorite_albums": albums,
        "playlists": playlists
    });
    serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_library_backup(state: State<'_, AppState>, json_str: String) -> Result<String, String> {
    let val: Value =
        serde_json::from_str(&json_str).map_err(|e| format!("Некорректный JSON-файл: {}", e))?;

    if let Some(prof_val) = val.get("profile") {
        if let Ok(prof) = serde_json::from_value::<UserProfile>(prof_val.clone()) {
            save_user_profile(state.clone(), prof)?;
        }
    }

    let db = state.db.lock().unwrap();
    let mut imported_count = 0usize;

    if let Some(arr) = val.get("liked_tracks").and_then(|v| v.as_array()) {
        for item in arr {
            if let Ok(tr) = serde_json::from_value::<Track>(item.clone()) {
                let uid = format!("{}:{}", tr.source, tr.id);
                let _ = db.execute(
                    "INSERT OR IGNORE INTO liked_tracks (uid, id, source, title, artist, album, duration_sec, cover_url, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![uid, tr.id, tr.source, tr.title, tr.artist, tr.album, tr.duration_sec, tr.cover_url, current_timestamp()],
                );
                imported_count += 1;
            }
        }
    }

    if let Some(arr) = val.get("favorite_artists").and_then(|v| v.as_array()) {
        for item in arr {
            if let Ok(fa) = serde_json::from_value::<FavoriteArtist>(item.clone()) {
                let _ = db.execute(
                    "INSERT OR IGNORE INTO favorite_artists (name, avatar_url, added_at) VALUES (?1, ?2, ?3)",
                    params![fa.name, fa.avatar_url, current_timestamp()],
                );
            }
        }
    }

    if let Some(arr) = val.get("playlists").and_then(|v| v.as_array()) {
        for item in arr {
            if let Ok(pl) = serde_json::from_value::<UserPlaylist>(item.clone()) {
                let _ = db.execute(
                    "INSERT INTO playlists (name, cover_url, created_at) VALUES (?1, ?2, ?3)",
                    params![pl.name, pl.cover_url, current_timestamp()],
                );
                let new_id = db.last_insert_rowid();
                for (idx, tr) in pl.tracks.iter().enumerate() {
                    let uid = format!("{}:{}", tr.source, tr.id);
                    let _ = db.execute(
                        "INSERT OR IGNORE INTO playlist_tracks (playlist_id, uid, track_id, source, title, artist, album, duration_sec, cover_url, position, added_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        params![new_id, uid, tr.id, tr.source, tr.title, tr.artist, tr.album, tr.duration_sec, tr.cover_url, idx as i64, current_timestamp()],
                    );
                }
            }
        }
    }

    Ok(format!("Импортировано записей: {}", imported_count))
}

#[tauri::command]
fn load_tokens(state: State<'_, AppState>) -> ApiTokens {
    state.tokens.lock().unwrap().clone()
}

#[tauri::command]
fn save_tokens(state: State<'_, AppState>, tokens: ApiTokens) -> Result<(), String> {
    let raw = serde_json::to_string_pretty(&tokens).map_err(|e| e.to_string())?;
    fs::write(&state.config_path, raw).map_err(|e| e.to_string())?;
    let new_proxy = detect_working_proxy(&tokens.custom_proxy);
    *state.active_proxy.lock().unwrap() = new_proxy;
    *state.tokens.lock().unwrap() = tokens;
    Ok(())
}

#[tauri::command]
fn get_network_status(state: State<'_, AppState>) -> String {
    match state.active_proxy.lock().unwrap().as_ref() {
        Some(p) => format!("Прокси активен ({})", p),
        None => "Прямое соединение".to_string(),
    }
}

#[tauri::command]
fn update_discord_rpc(
    discord: State<'_, DiscordState>,
    title: String,
    artist: String,
    cover_url: String,
    is_playing: bool,
    remaining_sec: u64,
) {
    discord.update_presence(&title, &artist, &cover_url, is_playing, remaining_sec);
}

#[tauri::command]
fn scan_local_library(folder_path: String) -> Result<Vec<Track>, String> {
    let metas: Vec<LocalTrackMeta> = integrations::scan_music_folder(&folder_path)?;
    let tracks = metas
        .into_iter()
        .map(|m| Track {
            id: m.id,
            source: "local".to_string(),
            title: m.title,
            artist: m.artist,
            album: m.album,
            duration_sec: m.duration_sec as u32,
            cover_url: m.cover_url,
            stream_url: Some(m.stream_url),
        })
        .collect();
    Ok(tracks)
}

#[tauri::command]
async fn translate_lyrics(state: State<'_, AppState>, text: String) -> Result<String, String> {
    let proxy = state.active_proxy.lock().unwrap().clone();
    integrations::translate_lyrics_to_ru(&text, proxy.as_deref()).await
}

#[tauri::command]
fn toggle_mini_player(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        if enabled {
            let _ = win.set_min_size(Some(tauri::LogicalSize::new(380.0, 130.0)));
            let _ = win.set_always_on_top(true);
            let _ = win.set_size(tauri::LogicalSize::new(440.0, 148.0));
        } else {
            let _ = win.set_always_on_top(false);
            let _ = win.set_size(tauri::LogicalSize::new(1340.0, 840.0));
            let _ = win.set_min_size(Some(tauri::LogicalSize::new(680.0, 540.0)));
        }
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let _ = fs::create_dir_all(&data_dir);

            migrate_from_omnimusic(&data_dir);

            let offline_dir = data_dir.join("offline_cache");
            let _ = fs::create_dir_all(&offline_dir);

            let db_path = data_dir.join("zirconmusic.db");
            let config_path = data_dir.join("tokens.json");
            let resource_yt_dlp = app.path().resource_dir().ok().map(|p| p.join("yt-dlp.exe"));
            let adjacent_yt_dlp = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|dir| dir.join("yt-dlp.exe")));
            let yt_dlp_path = resource_yt_dlp
                .filter(|p| p.exists())
                .or_else(|| adjacent_yt_dlp.filter(|p| p.exists()))
                .unwrap_or_else(|| PathBuf::from("yt-dlp"));

            let conn = init_database(&db_path).expect("Ошибка инициализации SQLite");
            let tokens = load_tokens_from_disk(&config_path);
            let active_proxy = detect_working_proxy(&tokens.custom_proxy);

            app.manage(AppState {
                db: Mutex::new(conn),
                tokens: Mutex::new(tokens),
                config_path,
                offline_dir,
                yt_dlp_path,
                active_proxy: Mutex::new(active_proxy),
            });

            app.manage(DiscordState::new());

            let show_i = MenuItem::with_id(app, "show", "Открыть ZirconMusic", true, None::<&str>)?;
            let pp_i = MenuItem::with_id(app, "play_pause", "Пуск / Пауза", true, None::<&str>)?;
            let next_i = MenuItem::with_id(app, "next", "Следующий трек", true, None::<&str>)?;
            let prev_i = MenuItem::with_id(app, "prev", "Предыдущий трек", true, None::<&str>)?;
            let like_i = MenuItem::with_id(app, "like", "Нравится", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&show_i, &pp_i, &next_i, &prev_i, &like_i, &quit_i],
            )?;

            if let Some(icon) = app.default_window_icon().cloned() {
                let _ = TrayIconBuilder::new()
                    .icon(icon)
                    .menu(&menu)
                    .tooltip("ZirconMusic")
                    .on_menu_event(|app_handle, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(w) = app_handle.get_webview_window("main") {
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        }
                        "quit" => std::process::exit(0),
                        other => {
                            let _ = app_handle.emit("tray-action", other);
                        }
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            if let Some(w) = tray.app_handle().get_webview_window("main") {
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        }
                    })
                    .build(app);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            unified_search,
            search_artists,
            resolve_stream_url,
            record_track_listen,
            generate_zirconflow,
            fetch_lyrics,
            toggle_like,
            get_liked_tracks,
            get_history_tracks,
            download_track_offline,
            get_offline_tracks,
            delete_offline_track,
            get_cache_info,
            set_cache_limit,
            clear_offline_cache,
            get_artist_page,
            get_album_tracks,
            toggle_favorite_artist,
            get_favorite_artists,
            toggle_favorite_album,
            get_favorite_albums,
            create_playlist,
            update_playlist,
            delete_playlist,
            add_track_to_playlist,
            remove_track_from_playlist,
            reorder_playlist_tracks,
            get_playlists,
            import_external_playlist,
            force_migrate_omnimusic,
            import_sqlite_bytes,
            import_sqlite_path,
            get_user_profile,
            save_user_profile,
            get_wrapped_stats,
            export_library_backup,
            import_library_backup,
            load_tokens,
            save_tokens,
            get_network_status,
            update_discord_rpc,
            scan_local_library,
            translate_lyrics,
            toggle_mini_player
        ])
        .run(tauri::generate_context!())
        .expect("Ошибка запуска ZirconMusic");
}