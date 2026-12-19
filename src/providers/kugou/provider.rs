//! Real Kugou online catalogue provider: signed search, play-URL resolution
//! (V5 signature), LRC/KRC lyrics and cover download. Uses the session from QR
//! login / `kugou_session.json` for authenticated requests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde_json::Value;

use super::client::{KgRequest, KugouClient, SigType};
use super::session::KugouSession;
use crate::domain::*;
use crate::lyrics::decode_krc_base64;
use crate::providers::{MusicProvider, ProviderError, ProviderResult};

const LYRIC_HOST: &str = "https://lyrics.kugou.com";
/// Kugou Concept (Lite) direct daily recommendation service (HTTP only; its
/// TLS certificate does not cover the service subdomain).
const LITE_RECOMMEND_BASE: &str = "http://everydayrec.service.kugou.com";
const LITE_CLIENT_VER: &str = "11520";

pub struct KugouProvider {
    client: KugouClient,
    session: Arc<Mutex<KugouSession>>,
    songs: Mutex<HashMap<String, Song>>,
    covers: ureq::Agent,
    recommend_base: String,
}

fn val_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        match v.get(*k) {
            Some(Value::String(s)) if !s.is_empty() => return s.clone(),
            Some(Value::Number(n)) => return n.to_string(),
            _ => {}
        }
    }
    String::new()
}

fn resolve_cover(url: &str) -> Option<String> {
    let u = url.trim();
    if u.is_empty() {
        return None;
    }
    let u = u.replace("\\/", "/").replace("{size}", "400");
    Some(u)
}

impl KugouProvider {
    pub fn new(session: KugouSession) -> Self {
        Self {
            client: KugouClient::new(),
            session: Arc::new(Mutex::new(session)),
            songs: Mutex::new(HashMap::new()),
            covers: ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build(),
            recommend_base: LITE_RECOMMEND_BASE.to_string(),
        }
    }

    fn session(&self) -> KugouSession {
        self.session.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn map_song(&self, v: &Value) -> Option<Song> {
        let hash = {
            let h = val_str(v, &["FileHash", "filehash", "hash"]);
            if h.is_empty() {
                val_str(v, &["hash_320", "hash_flac", "hash_128"])
            } else {
                h
            }
        }
        .to_lowercase();
        if hash.is_empty() {
            return None;
        }
        let filename = val_str(v, &["filename"]);
        let (filename_artist, filename_title) = match filename.split_once(" - ") {
            Some((a, t)) => (Some(a.trim().to_string()), Some(t.trim().to_string())),
            None => (None, if filename.is_empty() { None } else { Some(filename.clone()) }),
        };
        let direct_title = val_str(v, &["OriSongName", "SongName", "FileName", "songname", "name"]);
        let title = if !direct_title.is_empty() {
            direct_title
        } else if let Some(t) = filename_title.filter(|t| !t.is_empty()) {
            t
        } else {
            hash.clone()
        };
        let mut display_artists: Vec<String> = Vec::new();
        let mut artist_ids: Vec<String> = Vec::new();
        for key in ["Singers", "singerinfo"] {
            if let Some(singers) = v.get(key).and_then(Value::as_array) {
                for s in singers {
                    let name = val_str(s, &["name"]);
                    let id = val_str(s, &["id"]);
                    if !name.is_empty() && !display_artists.contains(&name) {
                        display_artists.push(name);
                    }
                    if !id.is_empty() && id != "0" && !artist_ids.contains(&id) {
                        artist_ids.push(id);
                    }
                }
            }
        }
        if display_artists.is_empty() {
            let sn = val_str(v, &["SingerName", "singer", "author_name"]);
            if !sn.is_empty() {
                for part in sn.split(['、', '&', '/']) {
                    let p = part.trim();
                    if !p.is_empty() {
                        display_artists.push(p.to_string());
                    }
                }
            }
        }
        if display_artists.is_empty() {
            if let Some(a) = filename_artist.filter(|a| !a.is_empty()) {
                display_artists.push(a);
            }
        }
        let duration_raw = v.get("Duration").and_then(Value::as_u64).unwrap_or(0);
        let duration_ms = if duration_raw > 0 {
            if duration_raw < 10_000 { duration_raw * 1000 } else { duration_raw }
        } else {
            v.get("time_length").and_then(Value::as_u64).unwrap_or(0) * 1000
        };
        let image = {
            let direct = val_str(v, &["Image", "AlbumImage", "sizable_cover", "img", "cover"]);
            if !direct.is_empty() {
                direct
            } else {
                v.get("trans_param")
                    .and_then(|t| t.get("union_cover"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            }
        };
        let album_id = val_str(v, &["AlbumID", "album_id"]);
        let album_name = val_str(v, &["AlbumName", "album_name"]);
        let album_audio_id = val_str(v, &["MixSongID", "AlbumAudioID", "EMixSongID", "Audioid", "mixsongid", "album_audio_id"]);
        let tags: Vec<String> = {
            let lang = {
                let l = v.get("trans_param").and_then(|t| t.get("language")).and_then(Value::as_str).unwrap_or("");
                if l.is_empty() {
                    v.get("language").and_then(Value::as_str).unwrap_or("")
                } else {
                    l
                }
            };
            if lang.is_empty() { vec![] } else { vec![lang.to_string()] }
        };
        let cover = resolve_cover(&image);
        Some(Song {
            id: hash,
            title,
            artist_ids,
            album_id: if album_id.is_empty() || album_id == "0" { None } else { Some(album_id) },
            duration_ms,
            cover,
            source: "kugou".into(),
            qualities: vec![Quality::Standard, Quality::High, Quality::Lossless],
            playable: true,
            restricted_reason: None,
            tags,
            track_no: None,
            audio: None,
            lyric: None,
            translation: None,
            instrumental: false,
            display_artists,
            display_album: if album_name.is_empty() { None } else { Some(album_name) },
            album_audio_id: if album_audio_id.is_empty() || album_audio_id == "0" { None } else { Some(album_audio_id) },
        })
    }

    fn remember(&self, song: &Song) {
        if let Ok(mut g) = self.songs.lock() {
            g.insert(song.id.clone(), song.clone());
        }
    }

    fn cached_song(&self, id: &str) -> Option<Song> {
        self.songs.lock().ok().and_then(|g| g.get(id).cloned())
    }

    fn search_songs(&self, keyword: &str, pagesize: &str) -> ProviderResult<Vec<Song>> {
        let req = KgRequest::get("/v3/search/song")
            .param("keyword", keyword)
            .param("page", "1")
            .param("pagesize", pagesize)
            .param("platform", "AndroidFilter")
            .param("iscorrection", "1")
            .router("complexsearch.kugou.com");
        let v = self.client.send(&self.session(), &req).map_err(ProviderError::Network)?;
        let status = v.get("status").and_then(Value::as_i64).unwrap_or(0);
        let lists = v
            .get("lists")
            .and_then(Value::as_array)
            .cloned()
            .or_else(|| v.get("data").and_then(|d| d.get("lists")).and_then(Value::as_array).cloned())
            .unwrap_or_default();
        if lists.is_empty() && status != 1 && status != 200 {
            let msg = val_str(&v, &["error_msg", "errmsg", "message"]);
            let code = v.get("error_code").and_then(Value::as_i64).unwrap_or(status);
            return Err(ProviderError::Other(format!("酷狗搜索失败（error_code={code} {msg}）")));
        }
        let mut out = Vec::new();
        for item in &lists {
            if let Some(song) = self.map_song(item) {
                self.remember(&song);
                out.push(song);
            }
        }
        Ok(out)
    }

    /// Kugou Concept (Lite) daily recommendation endpoint:
    /// `POST http://everydayrec.service.kugou.com/everyday_song_recommend`
    /// with `platform=android` and Lite signing profile (`appid=3116`,
    /// `clientver=11520`). Anonymous calls return a generic daily list;
    /// logged-in sessions get personalized recommendations.
    pub fn fetch_everyday_recommend(&self) -> ProviderResult<Vec<Song>> {
        let session = self.session();
        let mut req = KgRequest::get("/everyday_song_recommend")
            .param("platform", "android")
            .param("clientver", LITE_CLIENT_VER);
        req.method = "POST";
        req.base_url = Some(self.recommend_base.clone());
        let v = self.client.send(&session, &req).map_err(ProviderError::Network)?;
        let song_list = v
            .get("song_list")
            .or_else(|| v.get("info"))
            .or_else(|| v.get("list"))
            .or_else(|| v.get("lists"))
            .or_else(|| v.get("songs"))
            .and_then(Value::as_array)
            .cloned();
        let Some(list) = song_list else {
            let status = v.get("status").and_then(Value::as_i64).unwrap_or(0);
            let msg = val_str(&v, &["error_msg", "errmsg", "message"]);
            let code = v.get("error_code").and_then(Value::as_i64).unwrap_or(status);
            return Err(ProviderError::Other(format!("酷狗每日推荐失败（status={status} error_code={code} {msg}）")));
        };
        let mut out = Vec::new();
        for item in &list {
            if let Some(song) = self.map_song(item) {
                self.remember(&song);
                out.push(song);
            }
        }
        Ok(out)
    }

    fn fetch_cover(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut candidates = vec![url.to_string()];
        if let Some(rest) = url.strip_prefix("http://") {
            candidates.push(format!("https://{rest}"));
        }
        let mut last_err = String::new();
        for u in candidates {
            let result = self
                .covers
                .get(&u)
                .set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) kgm/0.1")
                .call();
            match result {
                Ok(resp) => {
                    let mut bytes = Vec::new();
                    use std::io::Read;
                    let mut reader = resp.into_reader();
                    if reader.read_to_end(&mut bytes).is_ok() && !bytes.is_empty() {
                        return Ok(bytes);
                    }
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(format!("封面下载失败: {last_err}"))
    }

    fn find_lyric_candidate(v: &Value) -> Option<(String, String)> {
        if let Some(obj) = v.as_object() {
            let id = val_str(v, &["id", "lyrics_id", "lyric_id", "lyricid"]);
            let accesskey = val_str(v, &["accesskey", "access_key", "accessKey"]);
            if !id.is_empty() && !accesskey.is_empty() {
                return Some((id, accesskey));
            }
            for key in ["candidates", "candidate", "list", "lyrics", "items", "info", "data"] {
                if let Some(child) = obj.get(key) {
                    if let Some(found) = Self::find_lyric_candidate(child) {
                        return Some(found);
                    }
                }
            }
            for child in obj.values() {
                if child.is_array() || child.is_object() {
                    if let Some(found) = Self::find_lyric_candidate(child) {
                        return Some(found);
                    }
                }
            }
        } else if let Some(arr) = v.as_array() {
            for child in arr {
                if let Some(found) = Self::find_lyric_candidate(child) {
                    return Some(found);
                }
            }
        }
        None
    }
}

impl MusicProvider for KugouProvider {
    fn id(&self) -> &'static str {
        "kugou"
    }

    fn home(&self) -> ProviderResult<HomeFeed> {
        Ok(HomeFeed { playlists: vec![], new_songs: vec![], charts: vec![] })
    }

    fn search(&self, req: &SearchRequest) -> ProviderResult<SearchResults> {
        let q = req.query.trim();
        if q.is_empty() {
            return Ok(SearchResults::default());
        }
        let mut res = SearchResults::default();
        match req.kind {
            SearchKind::All | SearchKind::Song | SearchKind::Lyric => {
                let songs = self.search_songs(q, "30")?;
                if req.kind == SearchKind::Lyric {
                    // No dedicated online lyric-text endpoint wired yet; expose
                    // matching songs as lyric hits so the tab stays usable and
                    // selecting a hit starts playback (lyrics load automatically).
                    res.lyrics = songs
                        .iter()
                        .map(|song| LyricHit {
                            song: song.clone(),
                            line: "播放后自动加载在线 KRC / LRC 歌词（点击从开头播放）".into(),
                            start_ms: 0,
                            matched_translation: false,
                        })
                        .collect();
                } else {
                    res.songs = songs;
                }
            }
            _ => {
                // Online artist/album/playlist search types have different
                // response shapes and detail endpoints are not mapped yet.
                // Return empty rather than wrong data.
            }
        }
        Ok(res)
    }

    fn hot_searches(&self) -> ProviderResult<Vec<String>> {
        Ok(vec!["夜航船".into(), "林深".into(), "潮汐".into()])
    }

    fn song(&self, id: &SongId) -> ProviderResult<Song> {
        if let Some(s) = self.cached_song(id) {
            return Ok(s);
        }
        // Minimal fallback after a restart: online song ids are the file hash.
        Ok(Song {
            id: id.clone(),
            title: id.clone(),
            source: "kugou".into(),
            qualities: vec![Quality::Standard, Quality::High, Quality::Lossless],
            playable: true,
            ..Default::default()
        })
    }

    fn resolve_stream(&self, id: &SongId, quality: Quality) -> ProviderResult<StreamInfo> {
        let session = self.session();
        let song = self.cached_song(id).unwrap_or_else(|| Song { id: id.clone(), ..Default::default() });
        let hash = song.id.to_lowercase();
        let q = match quality {
            Quality::Standard => "128",
            Quality::High => "320",
            Quality::Lossless => "flac",
        };
        let album_id = song.album_id.clone().unwrap_or_else(|| "0".into());
        let album_audio_id = song.album_audio_id.clone().unwrap_or_else(|| "0".into());
        // Keep the session/device dfid ("-" for anonymous): freshly randomized
        // dfids are treated as unknown devices and yield empty play URLs.
        let req = KgRequest::get("/v5/url")
            .param("album_id", album_id)
            .param("area_code", "1")
            .param("hash", hash)
            .param("ssa_flag", "is_fromtrack")
            .param("version", "11430")
            .param("page_id", "967177915")
            .param("quality", q)
            .param("album_audio_id", album_audio_id)
            .param("behavior", "play")
            .param("pid", "411")
            .param("cmd", "26")
            .param("pidversion", "3001")
            .param("IsFreePart", "0")
            .param("ppage_id", "356753938,823673182,967485191")
            .param("cdnBackup", "1")
            .param("module", "")
            .param("clientver", "11430")
            .router("trackercdn.kugou.com")
            .sig(SigType::V5);
        let v = self.client.send(&session, &req).map_err(ProviderError::Network)?;
        let mut urls: Vec<String> = Vec::new();
        for key in ["url", "backupUrl", "backup_url"] {
            if let Some(arr) = v.get(key).and_then(Value::as_array) {
                for u in arr {
                    if let Some(s) = u.as_str() {
                        if !s.is_empty() {
                            urls.push(s.to_string());
                        }
                    }
                }
            }
        }
        if urls.is_empty() {
            if let Some(d) = v.get("data") {
                if let Some(arr) = d.get("url").and_then(Value::as_array) {
                    for u in arr {
                        if let Some(s) = u.as_str() {
                            if !s.is_empty() {
                                urls.push(s.to_string());
                            }
                        }
                    }
                }
            }
        }
        if urls.is_empty() {
            let priv_status = v.get("priv_status").and_then(Value::as_i64).unwrap_or(0);
            if priv_status == 1 || priv_status == 10 {
                return Err(ProviderError::Restricted("该歌曲需要 VIP / 购买专辑后才能播放".into()));
            }
            let status = v.get("status").and_then(Value::as_i64).unwrap_or(0);
            if !session.is_logged_in() {
                return Err(ProviderError::Unauthorized("未登录酷狗或该歌曲需要 VIP，扫码登录后重试".into()));
            }
            let msg = val_str(&v, &["error_msg", "errmsg", "message"]);
            return Err(ProviderError::Restricted(format!("暂无可用播放地址（status={status} {msg}）")));
        }
        Ok(StreamInfo { source: urls.remove(0), quality })
    }

    fn lyrics(&self, id: &SongId) -> ProviderResult<RawLyrics> {
        let session = self.session();
        let song = self.cached_song(id).unwrap_or_else(|| Song { id: id.clone(), ..Default::default() });
        let hash = song.id.clone();
        let album_audio_id = song.album_audio_id.clone().unwrap_or_else(|| "0".into());
        let search = KgRequest::get("/v1/search")
            .base_url(LYRIC_HOST)
            .param("album_audio_id", album_audio_id)
            .param("duration", "0")
            .param("hash", hash)
            .param("keyword", "")
            .param("lrctxt", "1")
            .param("man", "no");
        let v = self.client.send(&session, &search).map_err(ProviderError::Network)?;
        let Some((lid, accesskey)) = Self::find_lyric_candidate(&v) else {
            return Ok(RawLyrics::default());
        };
        let download = |fmt: &str| -> Result<Value, String> {
            let req = KgRequest::get("/download")
                .base_url(LYRIC_HOST)
                .param("ver", "1")
                .param("client", "android")
                .param("id", lid.clone())
                .param("accesskey", accesskey.clone())
                .param("fmt", fmt)
                .param("charset", "utf8");
            self.client.send(&session, &req)
        };
        let b64_lrc = |s: &str| -> Option<String> {
            base64::engine::general_purpose::STANDARD
                .decode(s.trim())
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .map(|s| s.trim_start_matches('\u{feff}').to_string())
        };
        // Prefer KRC (word-level + language variants), then fall back to LRC.
        if let Ok(raw) = download("krc") {
            let content = val_str(&raw, &["content", "raw_content", "rawContent"]);
            if let Ok(krc_text) = decode_krc_base64(&content) {
                if crate::lyrics::parse_krc(&krc_text).is_ok() {
                    return Ok(RawLyrics { text: Some(krc_text), translation: None, instrumental: false });
                }
            }
        }
        if let Ok(raw) = download("lrc") {
            let content = val_str(&raw, &["content", "raw_content", "rawContent"]);
            if let Some(text) = b64_lrc(&content) {
                if !text.trim().is_empty() {
                    let trans = val_str(&raw, &["trans"]).trim().to_string();
                    let translation = if trans.is_empty() { None } else { b64_lrc(&trans) };
                    return Ok(RawLyrics { text: Some(text), translation, instrumental: false });
                }
            }
        }
        Ok(RawLyrics::default())
    }

    fn everyday_recommend(&self) -> ProviderResult<Vec<Song>> {
        self.fetch_everyday_recommend()
    }

    fn cover(&self, reference: &str) -> ProviderResult<CoverImage> {
        let bytes = self.fetch_cover(reference).map_err(ProviderError::Network)?;
        let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            "image/png"
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "image/jpeg"
        } else if bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
            "image/webp"
        } else {
            "application/octet-stream"
        };
        Ok(CoverImage { bytes, mime })
    }

    fn playlist(&self, _id: &PlaylistId) -> ProviderResult<PlaylistDetail> {
        Err(ProviderError::Unsupported("在线歌单详情暂未接入".into()))
    }
    fn album(&self, _id: &AlbumId) -> ProviderResult<AlbumDetail> {
        Err(ProviderError::Unsupported("在线专辑详情暂未接入".into()))
    }
    fn artist(&self, _id: &ArtistId) -> ProviderResult<ArtistDetail> {
        Err(ProviderError::Unsupported("在线歌手详情暂未接入".into()))
    }
    fn charts(&self) -> ProviderResult<Vec<Chart>> {
        Ok(vec![])
    }

    fn set_kugou_session(&self, session: &KugouSession) {
        if let Ok(mut g) = self.session.lock() {
            *g = session.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_kugou_search_json_to_song() {
        let p = KugouProvider::new(KugouSession::default());
        let v = serde_json::json!({
            "FileName": "萨吉 - 夜航船",
            "OriSongName": "夜航船",
            "SingerName": "萨吉",
            "Singers": [{"name": "萨吉", "id": 176063}],
            "AlbumID": "133510652",
            "AlbumName": "误杀3 电影原声音乐专辑",
            "Duration": 226,
            "FileHash": "FC9B2FC09C8CC4BF959A1EEFCC20F044",
            "MixSongID": 710125471,
            "Image": "http://imge.kugou.com/stdmusic/{size}/cover.jpg",
            "trans_param": {"language": "国语"}
        });
        let s = p.map_song(&v).unwrap();
        assert_eq!(s.id, "fc9b2fc09c8cc4bf959a1eefcc20f044");
        assert_eq!(s.title, "夜航船");
        assert_eq!(s.display_artists, vec!["萨吉".to_string()]);
        assert_eq!(s.artist_ids, vec!["176063".to_string()]);
        assert_eq!(s.album_id.as_deref(), Some("133510652"));
        assert_eq!(s.display_album.as_deref(), Some("误杀3 电影原声音乐专辑"));
        assert_eq!(s.duration_ms, 226_000);
        assert_eq!(s.album_audio_id.as_deref(), Some("710125471"));
        assert_eq!(s.cover.as_deref(), Some("http://imge.kugou.com/stdmusic/400/cover.jpg"));
        assert_eq!(s.tags, vec!["国语".to_string()]);
        // no hash -> skipped
        assert!(p.map_song(&serde_json::json!({"FileName": "x"})).is_none());
    }

    #[test]
    fn maps_kugou_concept_daily_recommend_json() {
        let p = KugouProvider::new(KugouSession::default());
        let v = serde_json::json!({
            "filename": "赵洋 - 那年我刚满十八",
            "songname": "那年我刚满十八 (DJ阿尼版)",
            "author_name": "赵洋",
            "hash": "02F462A4CFD2BC8C35FFC35C8403D346",
            "hash_320": "704CA8C7B7FBFC233DFE565B9FFF5788",
            "album_id": "197706161",
            "album_name": "那年我刚满十八（DJ阿尼版）",
            "mixsongid": "920911408",
            "time_length": 168,
            "language": "国语",
            "sizable_cover": "http://imge.kugou.com/stdmusic/{size}/20260701/cover.jpg",
            "singerinfo": [{"name": "赵洋", "id": "1100598"}]
        });
        let s = p.map_song(&v).unwrap();
        assert_eq!(s.id, "02f462a4cfd2bc8c35ffc35c8403d346");
        assert_eq!(s.title, "那年我刚满十八 (DJ阿尼版)");
        assert_eq!(s.display_artists, vec!["赵洋".to_string()]);
        assert_eq!(s.artist_ids, vec!["1100598".to_string()]);
        assert_eq!(s.display_album.as_deref(), Some("那年我刚满十八（DJ阿尼版）"));
        assert_eq!(s.duration_ms, 168_000);
        assert_eq!(s.album_audio_id.as_deref(), Some("920911408"));
        assert_eq!(s.cover.as_deref(), Some("http://imge.kugou.com/stdmusic/400/20260701/cover.jpg"));
        assert_eq!(s.tags, vec!["国语".to_string()]);
    }

    #[test]
    fn concept_daily_recommend_uses_lite_endpoint_and_parses_song_list() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let cap2 = captured.clone();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            // Drain headers
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                if h == "\r\n" || h.is_empty() {
                    break;
                }
            }
            *cap2.lock().unwrap() = line;
            let body = r#"{"status":1,"error_code":0,"data":{"song_list_size":1,"song_list":[{"filename":"歌手 - 歌名","songname":"歌名","author_name":"歌手","hash":"ABCDEF","time_length":180}]}}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let mut p = KugouProvider::new(KugouSession { userid: "42".into(), token: "tok".into(), ..Default::default() });
        p.recommend_base = format!("http://{addr}");
        let songs = p.fetch_everyday_recommend().expect("daily recommend");
        handle.join().unwrap();
        let req = captured.lock().unwrap().clone();
        assert!(req.starts_with("POST /everyday_song_recommend?"), "request line: {req}");
        assert!(req.contains("platform=android"));
        assert!(req.contains("clientver=11520"));
        assert!(req.contains("appid=3116"));
        assert!(req.contains("signature="));
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].id, "abcdef");
        assert_eq!(songs[0].title, "歌名");
        assert_eq!(songs[0].display_artists, vec!["歌手".to_string()]);
        assert_eq!(songs[0].duration_ms, 180_000);
    }

    #[test]
    fn lyric_candidate_is_found_in_nested_shapes() {
        let v = serde_json::json!({"status": 1, "data": {"candidates": [{"id": "123", "accesskey": "KEY"}]}});
        assert_eq!(KugouProvider::find_lyric_candidate(&v), Some(("123".into(), "KEY".into())));
        let v2 = serde_json::json!({"candidates": [{"lyricid": 55, "access_key": "A"}]});
        assert_eq!(KugouProvider::find_lyric_candidate(&v2), Some(("55".into(), "A".into())));
        assert!(KugouProvider::find_lyric_candidate(&serde_json::json!({"status": 0})).is_none());
    }
}
