use base64::{engine::general_purpose, Engine as _};
use discord_rich_presence::{activity, DiscordIpc, DiscordIpcClient};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::Accessor;
use regex::Regex;
use reqwest::{Client, Proxy};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalTrackMeta {
    pub id: String,
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: u64,
    pub cover_url: String,
    pub stream_url: String,
}

pub struct DiscordState {
    pub client: Mutex<Option<DiscordIpcClient>>,
    pub app_id: String,
}

impl DiscordState {
    pub fn new() -> Self {
        Self {
            client: Mutex::new(None),
            app_id: "1317492837192847360".to_string(),
        }
    }

    pub fn update_presence(
        &self,
        title: &str,
        artist: &str,
        cover_url: &str,
        is_playing: bool,
        remaining_sec: u64,
    ) {
        let mut guard = match self.client.lock() {
            Ok(g) => g,
            Err(_) => return,
        };

        if guard.is_none() {
            if let Ok(mut c) = DiscordIpcClient::new(&self.app_id) {
                if c.connect().is_ok() {
                    *guard = Some(c);
                }
            }
        }

        let Some(client) = guard.as_mut() else {
            return;
        };

        let details = format!("{} — {}", artist, title);
        let state_text = if is_playing {
            "Слушает в ZirconMusic"
        } else {
            "На паузе · ZirconMusic"
        };

        let mut act = activity::Activity::new()
            .details(&details)
            .state(state_text);

        let large_img = if cover_url.starts_with("http") {
            cover_url
        } else {
            "zirconmusic_logo"
        };

        act = act.assets(
            activity::Assets::new()
                .large_image(large_img)
                .large_text("ZirconMusic Desktop"),
        );

        if is_playing && remaining_sec > 0 {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            let end_ts = now + remaining_sec as i64;
            act = act.timestamps(activity::Timestamps::new().end(end_ts));
        }

        if client.set_activity(act).is_err() {
            let _ = client.close();
            *guard = None;
        }
    }
}

pub fn scan_music_folder(folder_path: &str) -> Result<Vec<LocalTrackMeta>, String> {
    let root = Path::new(folder_path);
    if !root.exists() || !root.is_dir() {
        return Err("Указанная папка не существует".to_string());
    }

    let allowed_exts = ["mp3", "flac", "ogg", "wav", "m4a", "opus", "aac"];
    let mut results = Vec::new();

    for entry in WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();

        if !allowed_exts.contains(&ext.as_str()) {
            continue;
        }

        let file_stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Без названия")
            .to_string();

        let mut title = file_stem.clone();
        let mut artist = "Локальный исполнитель".to_string();
        let mut album = "Локальная медиатека".to_string();
        let mut duration_sec = 0u64;
        let mut cover_url = String::new();

        if let Ok(tagged_file) = Probe::open(path).and_then(|p| p.read()) {
            let props = tagged_file.properties();
            duration_sec = props.duration().as_secs();

            if let Some(tag) = tagged_file
                .primary_tag()
                .or_else(|| tagged_file.first_tag())
            {
                if let Some(t) = tag.title() {
                    if !t.trim().is_empty() {
                        title = t.to_string();
                    }
                }
                if let Some(a) = tag.artist() {
                    if !a.trim().is_empty() {
                        artist = a.to_string();
                    }
                }
                if let Some(al) = tag.album() {
                    if !al.trim().is_empty() {
                        album = al.to_string();
                    }
                }

                let pic = tag
                    .pictures()
                    .iter()
                    .find(|p| p.pic_type() == PictureType::CoverFront)
                    .or_else(|| tag.pictures().first());

                if let Some(picture) = pic {
                    let mime = picture
                        .mime_type()
                        .map(|m| m.as_str())
                        .unwrap_or("image/jpeg");
                    let b64 = general_purpose::STANDARD.encode(picture.data());
                    cover_url = format!("data:{};base64,{}", mime, b64);
                }
            }
        }

        if artist == "Локальный исполнитель" && file_stem.contains(" - ") {
            let parts: Vec<&str> = file_stem.splitn(2, " - ").collect();
            if parts.len() == 2 {
                artist = parts[0].trim().to_string();
                title = parts[1].trim().to_string();
            }
        }

        let abs_path = path.to_string_lossy().to_string();
        results.push(LocalTrackMeta {
            id: abs_path.clone(),
            source: "local".to_string(),
            title,
            artist,
            album,
            duration_sec,
            cover_url,
            stream_url: abs_path,
        });
    }

    results.sort_by(|a, b| a.artist.to_lowercase().cmp(&b.artist.to_lowercase()));
    Ok(results)
}

pub async fn translate_lyrics_to_ru(text: &str, proxy_url: Option<&str>) -> Result<String, String> {
    let re_ts = Regex::new(r"\[\d{1,2}:\d{2}(?:\.\d{1,3})?\]").unwrap();
    let cleaned = re_ts.replace_all(text, "").trim().to_string();
    if cleaned.is_empty() {
        return Ok(String::new());
    }

    let mut builder = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .timeout(Duration::from_secs(14));
    if let Some(p) = proxy_url {
        if !p.trim().is_empty() {
            if let Ok(pr) = Proxy::all(p.trim()) {
                builder = builder.proxy(pr);
            }
        }
    }
    let client = builder.build().map_err(|e| e.to_string())?;

    let encoded = urlencoding::encode(&cleaned);
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=ru&dt=t&q={}",
        encoded
    );

    if let Ok(resp) = client.get(&url).send().await {
        if let Ok(json) = resp.json::<serde_json::Value>().await {
            let mut out = String::new();
            if let Some(sentences) = json.get(0).and_then(|v| v.as_array()) {
                for s in sentences {
                    if let Some(part) = s.get(0).and_then(|v| v.as_str()) {
                        out.push_str(part);
                    }
                }
            }
            if !out.trim().is_empty() {
                return Ok(out);
            }
        }
    }

    // Резервный построчный перевод через MyMemory
    let mut fallback = Vec::new();
    for line in cleaned.lines().take(45) {
        let l = line.trim();
        if l.is_empty() {
            fallback.push(String::new());
            continue;
        }
        let mm_url = format!(
            "https://api.mymemory.translated.net/get?q={}&langpair=en|ru",
            urlencoding::encode(l)
        );
        let tr = match client.get(&mm_url).send().await {
            Ok(r) => r
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|j| {
                    j.pointer("/responseData/translatedText")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| l.to_string()),
            Err(_) => l.to_string(),
        };
        fallback.push(tr);
    }

    let joined = fallback.join("\n");
    if joined.trim().is_empty() {
        Err("Не удалось получить перевод".to_string())
    } else {
        Ok(joined)
    }
}
