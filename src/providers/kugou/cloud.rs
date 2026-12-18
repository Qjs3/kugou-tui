//! Real Kugou cloud sync for user playlists and liked songs ("我喜欢").
//!
//! Endpoints (mirrors e-cells' `services/user.rs` + `services/playlist.rs`):
//! - POST `/v7/get_all_list` (router `cloudlist.service.kugou.com`) — user's
//!   cloud playlists (liked playlist has `is_def = 2` / name "我喜欢").
//! - GET  `/pubsongs/v2/get_other_list_file_nofilt` — tracks in a playlist
//!   keyed by `global_collection_id`.
//! - POST `/cloudlist.service/v5/add_list` — create playlist.
//! - POST `/cloudlist.service/v6/add_song` — add tracks (liked playlist uses
//!   the same endpoint with the "我喜欢" listid).
//! - POST `/v4/delete_songs` — remove tracks (needs per-entry `fileid`).
//! - POST `/v2/delete_list` — delete playlist (AES-128 + RSA encrypted body).

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::client::{KgRequest, KugouClient};
use super::crypto::{playlist_aes_decrypt, playlist_aes_encrypt, rsa_encrypt_pkcs1};
use super::session::KugouSession;
use super::signer::calc_login_key;
use crate::domain::*;
use crate::library::Library;

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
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

fn val_i64(v: &Value, keys: &[&str]) -> i64 {
    for k in keys {
        match v.get(*k) {
            Some(Value::Number(n)) => {
                if let Some(i) = n.as_i64() {
                    return i;
                }
                if let Some(i) = n.as_u64() {
                    return i as i64;
                }
            }
            Some(Value::String(s)) => {
                if let Ok(i) = s.trim().parse() {
                    return i;
                }
            }
            _ => {}
        }
    }
    0
}

fn ensure_success(v: &Value, action: &str) -> Result<(), String> {
    let status = v.get("status").and_then(Value::as_i64);
    let err = v
        .get("error_code")
        .and_then(Value::as_i64)
        .or_else(|| v.get("errcode").and_then(Value::as_i64));
    let ok = matches!(status, Some(1) | Some(200)) && matches!(err, None | Some(0));
    if ok {
        return Ok(());
    }
    let msg = val_str(v, &["error_msg", "errmsg", "message", "info"]);
    Err(format!(
        "{action}失败（status={} error_code={} {}）",
        status.unwrap_or(0),
        err.unwrap_or(-1),
        msg
    ))
}

/// A Kugou song hash is a 32-character hex string (lower/upper case).
pub fn is_kugou_hash(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn resolve_cover(url: &str) -> Option<String> {
    let u = url.trim().replace("\\/", "/").replace("{size}", "400");
    if u.is_empty() {
        None
    } else {
        Some(u)
    }
}

/// Reference to a cloud playlist stored in [`CloudSyncState`].
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CloudListRef {
    pub listid: String,
    pub global_id: String,
}

/// Persistent mapping between local playlist ids and Kugou cloud playlists.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloudSyncState {
    /// Kugou userid this mapping belongs to (reset when switching accounts).
    #[serde(default)]
    pub userid: String,
    #[serde(default)]
    pub playlists: HashMap<String, CloudListRef>,
    #[serde(default)]
    pub liked: Option<CloudListRef>,
    /// hash(lowercase) -> per-playlist `fileid` in "我喜欢" (needed for removal).
    #[serde(default)]
    pub liked_fileids: HashMap<String, String>,
    /// local playlist id -> (hash lowercase -> fileid) in that cloud playlist.
    #[serde(default)]
    pub playlist_fileids: HashMap<String, HashMap<String, String>>,
}

/// Extract `(hash_lowercase, fileid)` pairs from an `add_song` response.
fn parse_added_fileids(v: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(arr) = v.get("info").and_then(Value::as_array) else {
        return out;
    };
    for it in arr {
        let hash = val_str(it, &["hash", "Hash"]).to_lowercase();
        let fileid = val_str(it, &["fileid", "file_id"]);
        if !hash.is_empty() && !fileid.is_empty() {
            out.push((hash, fileid));
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct CloudPlaylist {
    pub listid: String,
    pub name: String,
    pub is_def: i64,
    pub global_id: String,
    pub intro: String,
    pub pic: Option<String>,
    pub count: usize,
    pub is_created: bool,
}

impl CloudPlaylist {
    pub fn is_liked(&self) -> bool {
        self.is_def == 2 || self.name.trim() == "我喜欢"
    }
    pub fn is_system_default(&self) -> bool {
        self.is_def == 1 || self.name.trim() == "默认收藏"
    }
    pub fn is_created(&self) -> bool {
        self.is_created
    }
}

#[derive(Debug, Clone, Default)]
pub struct CloudTrack {
    pub hash: String,
    pub fileid: String,
    pub title: String,
    pub artists: Vec<String>,
    pub artist_ids: Vec<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub mixsongid: Option<String>,
    pub duration_ms: u64,
    pub cover: Option<String>,
    pub tags: Vec<String>,
}

/// Payload accepted by `/cloudlist.service/v6/add_song`.
#[derive(Debug, Clone)]
pub struct CloudAddSong {
    pub name: String,
    pub hash: String,
    pub album_id: String,
    pub mixsongid: String,
}

impl CloudAddSong {
    pub fn from_song(song: &Song) -> Option<Self> {
        let id = song.id.trim();
        if !is_kugou_hash(id) {
            return None;
        }
        let album_id = song
            .album_id
            .clone()
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| "0".into());
        let mixsongid = song
            .album_audio_id
            .clone()
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| "0".into());
        Some(Self {
            name: song.title.clone(),
            hash: id.to_uppercase(),
            album_id,
            mixsongid,
        })
    }
}

fn clean_track_title(raw: &str, artists: &mut Vec<String>) -> String {
    let mut s = raw.trim().to_string();
    // Strip common audio extension if present.
    if let Some((base, ext)) = s.rsplit_once('.') {
        if ext.len() <= 4 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            s = base.to_string();
        }
    }
    if let Some((prefix, rest)) = s.split_once(" - ") {
        let prefix = prefix.trim();
        let rest = rest.trim();
        if artists.iter().any(|a| a.eq_ignore_ascii_case(prefix)) {
            s = rest.to_string();
        } else if artists.is_empty() && !prefix.is_empty() && !rest.is_empty() {
            artists.push(prefix.to_string());
            s = rest.to_string();
        }
    }
    s
}

fn parse_cloud_track(v: &Value) -> Option<CloudTrack> {
    let hash = val_str(v, &["hash", "Hash", "FileHash"]).to_uppercase();
    if !is_kugou_hash(&hash) {
        return None;
    }
    let fileid = val_str(v, &["fileid", "file_id", "FileId"]);
    let mut artists = Vec::new();
    let mut artist_ids = Vec::new();
    if let Some(arr) = v.get("singerinfo").or_else(|| v.get("singers")).and_then(Value::as_array) {
        for s in arr {
            let name = val_str(s, &["name", "singer_name"]);
            let id = val_str(s, &["id"]);
            if !name.is_empty() {
                artists.push(name);
            }
            if !id.is_empty() && id != "0" {
                artist_ids.push(id);
            }
        }
    }
    if artists.is_empty() {
        let sn = val_str(v, &["singername", "singer"]);
        for p in sn.split(['、', '&', '/']) {
            let p = p.trim();
            if !p.is_empty() {
                artists.push(p.to_string());
            }
        }
    }
    let raw_name = val_str(v, &["name", "filename", "FileName", "audio_name"]);
    let title = clean_track_title(&raw_name, &mut artists);
    let album_name = v
        .get("albuminfo")
        .and_then(|a| a.get("name").or_else(|| a.get("album_name")))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| val_str(v, &["album_name", "AlbumName"]));
    let album_id = {
        let direct = val_str(v, &["album_id", "AlbumID"]);
        if !direct.is_empty() {
            direct
        } else {
            val_str(v.get("albuminfo").unwrap_or(&Value::Null), &["id", "album_id"])
        }
    };
    let mixsongid = val_str(v, &["mixsongid", "album_audio_id", "MixSongID", "add_mixsongid"]);
    let duration_raw = val_i64(v, &["timelen", "duration", "Duration"]).max(0) as u64;
    let duration_ms = if duration_raw > 0 && duration_raw < 10_000 { duration_raw * 1000 } else { duration_raw };
    let cover = {
        let direct = val_str(v, &["cover", "Image", "AlbumImage", "sizable_cover"]);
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
    let tags = v
        .get("trans_param")
        .and_then(|t| t.get("language"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| vec![s.to_string()])
        .unwrap_or_default();
    let fallback_title = hash.to_lowercase();
    Some(CloudTrack {
        hash,
        fileid,
        title: if title.is_empty() { fallback_title } else { title },
        artists,
        artist_ids,
        album: if album_name.is_empty() { None } else { Some(album_name) },
        album_id: if album_id.is_empty() || album_id == "0" { None } else { Some(album_id) },
        mixsongid: if mixsongid.is_empty() || mixsongid == "0" { None } else { Some(mixsongid) },
        duration_ms,
        cover: resolve_cover(&cover),
        tags,
    })
}

impl CloudTrack {
    pub fn to_song(&self) -> Song {
        Song {
            id: self.hash.to_lowercase(),
            title: self.title.clone(),
            artist_ids: self.artist_ids.clone(),
            album_id: self.album_id.clone(),
            duration_ms: self.duration_ms,
            cover: self.cover.clone(),
            source: "kugou".into(),
            qualities: vec![Quality::Standard, Quality::High, Quality::Lossless],
            playable: true,
            restricted_reason: None,
            tags: self.tags.clone(),
            track_no: None,
            audio: None,
            lyric: None,
            translation: None,
            instrumental: false,
            display_artists: self.artists.clone(),
            display_album: self.album.clone(),
            album_audio_id: self.mixsongid.clone(),
        }
    }
}

fn parse_cloud_playlist(v: &Value, userid: &str) -> Option<CloudPlaylist> {
    let listid = val_str(v, &["listid", "list_id", "list_create_listid"]);
    if listid.is_empty() {
        return None;
    }
    let name = val_str(v, &["name", "listname", "list_name"]);
    let is_def = val_i64(v, &["is_def", "is_default"]);
    let global_id = {
        let g = val_str(v, &["global_collection_id", "list_create_gid"]);
        if !g.is_empty() {
            g
        } else {
            format!("collection_3_{}_{}_0", userid, listid)
        }
    };
    let type_ = val_i64(v, &["type"]);
    let source = val_i64(v, &["source"]);
    let creator = val_str(v, &["list_create_userid", "creator_userid", "user_id"]);
    let intro = val_str(v, &["intro", "description"]);
    let pic = resolve_cover(&val_str(v, &["pic", "cover", "image"]));
    let count = val_i64(v, &["count", "m_count", "song_count"]).max(0) as usize;
    let is_liked = is_def == 2 || name.trim() == "我喜欢";
    let is_default = is_def == 1 || name.trim() == "默认收藏";
    let is_created = !is_liked
        && !is_default
        && type_ == 0
        && source == 1
        && (creator.is_empty() || creator == userid);
    Some(CloudPlaylist { listid, name, is_def, global_id, intro, pic, count, is_created })
}

/// Client for the authenticated Kugou cloud-list APIs.
pub struct KugouCloudApi {
    client: KugouClient,
    session: KugouSession,
}

impl KugouCloudApi {
    pub fn new(session: KugouSession) -> Self {
        Self { client: KugouClient::new(), session }
    }

    fn require_login(&self) -> Result<(), String> {
        if self.session.is_logged_in() {
            Ok(())
        } else {
            Err("未登录酷狗账号，请先按 0 扫码登录后再同步云端".into())
        }
    }

    /// Fetch all user cloud playlists (includes "我喜欢" and "默认收藏").
    pub fn user_playlists(&self) -> Result<Vec<CloudPlaylist>, String> {
        self.require_login()?;
        let mut out: Vec<CloudPlaylist> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for page in 1..=20 {
            let body = json!({
                "userid": self.session.userid,
                "token": self.session.token,
                "total_ver": 979,
                "type": 2,
                "page": page,
                "pagesize": 100
            });
            let req = KgRequest::post_json("/v7/get_all_list", body)
                .router("cloudlist.service.kugou.com")
                .param("plat", "1");
            let v = self.client.send(&self.session, &req)?;
            ensure_success(&v, "读取酷狗云端歌单")?;
            let items = v
                .get("info")
                .or_else(|| v.pointer("/data/info"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let n = items.len();
            for it in &items {
                if let Some(p) = parse_cloud_playlist(it, &self.session.userid) {
                    if seen.insert(p.listid.clone()) {
                        out.push(p);
                    }
                }
            }
            if n < 100 {
                break;
            }
        }
        Ok(out)
    }

    /// Fetch all tracks of a cloud playlist / liked list by its global id.
    pub fn tracks(&self, global_id: &str) -> Result<Vec<CloudTrack>, String> {
        self.require_login()?;
        let mut out: Vec<CloudTrack> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        const PAGE: usize = 100;
        for page in 0..50 {
            let begin = page * PAGE;
            let req = KgRequest::get("/pubsongs/v2/get_other_list_file_nofilt")
                .param("area_code", "1")
                .param("begin_idx", begin.to_string())
                .param("plat", "1")
                .param("type", "1")
                .param("mode", "1")
                .param("personal_switch", "1")
                .param("extend_fields", "abtags,hot_cmt,popularization")
                .param("pagesize", PAGE.to_string())
                .param("global_collection_id", global_id);
            let v = self.client.send(&self.session, &req)?;
            ensure_success(&v, "读取酷狗云端歌单歌曲")?;
            let songs = v
                .get("songs")
                .or_else(|| v.pointer("/data/songs"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let n = songs.len();
            for it in &songs {
                if let Some(t) = parse_cloud_track(it) {
                    if seen.insert(t.hash.to_lowercase()) {
                        out.push(t);
                    }
                }
            }
            if n < PAGE {
                break;
            }
        }
        Ok(out)
    }

    pub fn add_songs(&self, listid: &str, songs: &[CloudAddSong]) -> Result<Value, String> {
        self.require_login()?;
        if songs.is_empty() {
            return Ok(json!({"status": 1}));
        }
        let ct = now_secs();
        let data: Vec<Value> = songs
            .iter()
            .map(|s| {
                json!({
                    "number": 1,
                    "name": s.name,
                    "hash": s.hash,
                    "size": 0,
                    "sort": 0,
                    "timelen": 0,
                    "bitrate": 0,
                    "album_id": s.album_id.parse::<i64>().unwrap_or(0),
                    "mixsongid": s.mixsongid.parse::<i64>().unwrap_or(0)
                })
            })
            .collect();
        let body = json!({
            "userid": self.session.userid,
            "token": self.session.token,
            "listid": listid,
            "list_ver": 0,
            "type": 0,
            "slow_upload": 1,
            "scene": "false;null",
            "data": data
        });
        let req = KgRequest::post_json("/cloudlist.service/v6/add_song", body)
            .param("last_time", ct.to_string())
            .param("last_area", "gztx")
            .param("userid", self.session.userid.clone())
            .param("token", self.session.token.clone());
        let v = self.client.send(&self.session, &req)?;
        ensure_success(&v, "添加歌曲到酷狗云端歌单")?;
        Ok(v)
    }

    pub fn remove_tracks(&self, listid: &str, fileids: &[String]) -> Result<(), String> {
        self.require_login()?;
        let ids: Vec<i64> = fileids.iter().filter_map(|s| s.trim().parse::<i64>().ok()).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let data: Vec<Value> = ids.iter().map(|id| json!({"fileid": id})).collect();
        let body = json!({
            "listid": listid,
            "userid": self.session.userid,
            "data": data,
            "type": 0,
            "token": self.session.token,
            "list_ver": 0
        });
        let req = KgRequest::post_json("/v4/delete_songs", body).router("cloudlist.service.kugou.com");
        let v = self.client.send(&self.session, &req)?;
        ensure_success(&v, "从酷狗云端歌单移除歌曲")?;
        Ok(())
    }

    /// Create a new cloud playlist and return its cloud descriptor.
    /// `existing` contains listids already known so a freshly-created one can
    /// be identified after refetching the user's playlist list.
    pub fn create_playlist(&self, name: &str, existing: &HashSet<String>) -> Result<CloudPlaylist, String> {
        self.require_login()?;
        let ct = now_secs();
        let body = json!({
            "userid": self.session.userid,
            "token": self.session.token,
            "total_ver": 0,
            "name": name,
            "type": 0,
            "source": 1,
            "is_pri": 0,
            "list_create_userid": self.session.userid,
            "list_create_listid": "1",
            "list_create_gid": "",
            "from_shupinmv": 0
        });
        let req = KgRequest::post_json("/cloudlist.service/v5/add_list", body)
            .param("last_time", ct.to_string())
            .param("last_area", "gztx")
            .param("userid", self.session.userid.clone())
            .param("token", self.session.token.clone());
        let v = self.client.send(&self.session, &req)?;
        ensure_success(&v, "创建酷狗云端歌单")?;

        // The add_list response embeds the new playlist under `info` as an
        // object (occasionally an array or under `data`).
        let embedded = v
            .get("info")
            .and_then(|i| i.as_array().and_then(|a| a.first()).or(Some(i)))
            .or_else(|| {
                v.get("data").and_then(|d| {
                    d.get("info")
                        .and_then(|i| i.as_array().and_then(|a| a.first()).or(Some(i)))
                        .or_else(|| d.get("listid").map(|_| d))
                })
            });
        if let Some(p) = embedded.and_then(|x| parse_cloud_playlist(x, &self.session.userid)) {
            if !p.listid.is_empty() {
                return Ok(p);
            }
        }
        let lists = self.user_playlists()?;
        let mut candidates: Vec<CloudPlaylist> = lists
            .into_iter()
            .filter(|p| p.is_created && p.name == name && !existing.contains(&p.listid))
            .collect();
        candidates.sort_by_key(|p| p.listid.parse::<i64>().unwrap_or(0));
        if let Some(p) = candidates.pop() {
            return Ok(p);
        }
        Err("创建酷狗云端歌单成功，但未找到新歌单 ID，请稍后重试云同步".into())
    }

    /// Delete a cloud playlist (AES-128-CBC + RSA encrypted request).
    pub fn delete_playlist(&self, listid: &str) -> Result<(), String> {
        self.require_login()?;
        let ct = now_secs();
        let data_map = json!({
            "listid": listid.parse::<i64>().unwrap_or(0),
            "total_ver": 0,
            "type": 1
        });
        let (cipher, temp_key) = playlist_aes_encrypt(&data_map.to_string());
        let key_data = json!({
            "aes": temp_key,
            "uid": self.session.userid,
            "token": self.session.token
        });
        let p = rsa_encrypt_pkcs1(&key_data.to_string())?.to_uppercase();
        let req = KgRequest::get("/v2/delete_list")
            .raw_body(cipher)
            .param("clienttime", ct.to_string())
            .param("key", calc_login_key(ct))
            .param("last_area", "gztx")
            .param("last_time", ct.to_string())
            .param("p", p)
            .router("cloudlist.service.kugou.com");
        let bytes = self.client.send_raw_bytes(&self.session, &req)?;
        let check_json = |v: &Value| -> Result<(), String> {
            let status = v.get("status").and_then(Value::as_i64);
            let err = v
                .get("error_code")
                .and_then(Value::as_i64)
                .or_else(|| v.get("errcode").and_then(Value::as_i64));
            if matches!(err, Some(c) if c != 0) || matches!(status, Some(s) if s != 1 && s != 200 && s != 0) {
                let msg = val_str(v, &["error_msg", "errmsg", "message"]);
                return Err(format!(
                    "删除酷狗云端歌单失败（status={} error_code={} {msg}）",
                    status.unwrap_or(0),
                    err.unwrap_or(-1)
                ));
            }
            Ok(())
        };
        if let Ok(text) = std::str::from_utf8(&bytes) {
            if let Ok(v) = serde_json::from_str::<Value>(text) {
                check_json(&v)?;
                let encrypted = v
                    .get("data")
                    .and_then(Value::as_str)
                    .or_else(|| v.get("__raw_base64__").and_then(Value::as_str))
                    .unwrap_or("");
                if let Some(dec) = playlist_aes_decrypt(encrypted, &temp_key) {
                    if let Ok(dv) = serde_json::from_str::<Value>(&dec) {
                        check_json(&dv)?;
                    }
                }
                return Ok(());
            }
        }
        // Non-JSON response: encrypted binary payload; base64 -> AES decrypt.
        {
            use base64::Engine;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            if let Some(dec) = playlist_aes_decrypt(&b64, &temp_key) {
                if let Ok(dv) = serde_json::from_str::<Value>(&dec) {
                    check_json(&dv)?;
                }
                return Ok(());
            }
        }
        // Some servers return plain text; treat explicit failure words as error.
        let text = String::from_utf8_lossy(&bytes);
        if text.contains("fail") || text.contains("error") {
            return Err(format!("删除酷狗云端歌单失败：{}", text.chars().take(120).collect::<String>()));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Full two-way sync (pull + push)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct CloudSyncOutcome {
    pub favorites: Vec<String>,
    pub playlists: Vec<Playlist>,
    pub songs: Vec<Song>,
    pub state: CloudSyncState,
    pub summary: String,
    pub now: i64,
}

#[derive(Default)]
struct SyncCounts {
    favorites_added: usize,
    favorites_pushed: usize,
    playlists_added: usize,
    playlists_updated: usize,
    playlists_pushed: usize,
    tracks_pulled: usize,
    tracks_pushed: usize,
    skipped_missing_meta: usize,
}

fn cloud_adds_for(
    song_ids: &[String],
    songs: &HashMap<String, Song>,
    cloud_songs: &HashMap<String, Song>,
    already: &HashSet<String>,
) -> (Vec<CloudAddSong>, usize) {
    let mut adds = Vec::new();
    let mut missing = 0;
    let mut queued: HashSet<String> = HashSet::new();
    for sid in song_ids {
        let key = sid.to_lowercase();
        if !is_kugou_hash(&key) || already.contains(&key) || !queued.insert(key.clone()) {
            continue;
        }
        let song = songs
            .get(sid)
            .or_else(|| songs.get(&key))
            .or_else(|| cloud_songs.get(&key));
        match song.and_then(CloudAddSong::from_song) {
            Some(add) => adds.push(add),
            None => missing += 1,
        }
    }
    (adds, missing)
}

/// Pull cloud liked songs + created playlists, push local liked songs and
/// local playlists/songs that are not on cloud yet. Union-based: never deletes
/// remote data during a full sync (interactive removals are mirrored directly).
pub fn sync_cloud(
    session: &KugouSession,
    library: &Library,
    songs: &HashMap<String, Song>,
    state: &CloudSyncState,
    now: i64,
) -> Result<CloudSyncOutcome, String> {
    let api = KugouCloudApi::new(session.clone());
    api.require_login()?;
    let mut state = if state.userid.is_empty() || state.userid == session.userid {
        state.clone()
    } else {
        CloudSyncState::default()
    };
    state.userid = session.userid.clone();
    let mut favorites = library.favorites.clone();
    let mut playlists = library.playlists.clone();
    let mut cloud_songs: HashMap<String, Song> = HashMap::new();
    let mut counts = SyncCounts::default();

    let cloud_lists = api.user_playlists()?;
    let liked = cloud_lists.iter().find(|p| p.is_liked()).cloned();
    let cloud_created: Vec<CloudPlaylist> = cloud_lists.iter().filter(|p| p.is_created).cloned().collect();

    // ---- liked songs ("我喜欢") ----
    let mut cloud_liked_hashes: HashSet<String> = HashSet::new();
    let mut liked_count = 0usize;
    if let Some(liked) = &liked {
        state.liked = Some(CloudListRef { listid: liked.listid.clone(), global_id: liked.global_id.clone() });
        let tracks = api.tracks(&liked.global_id)?;
        liked_count = tracks.len();
        counts.tracks_pulled += tracks.len();
        state.liked_fileids.clear();
        for t in &tracks {
            let sid = t.hash.to_lowercase();
            cloud_liked_hashes.insert(sid.clone());
            if !t.fileid.is_empty() {
                state.liked_fileids.insert(sid.clone(), t.fileid.clone());
            }
            cloud_songs.entry(sid.clone()).or_insert_with(|| t.to_song());
            if !favorites.iter().any(|f| f.eq_ignore_ascii_case(&sid)) {
                favorites.push(sid);
                counts.favorites_added += 1;
            }
        }
        // Push local Kugou favorites that are not in cloud liked yet.
        let mut adds = Vec::new();
        let mut queued: HashSet<String> = HashSet::new();
        for fav in &library.favorites {
            let sid = fav.to_lowercase();
            if !is_kugou_hash(&sid) || cloud_liked_hashes.contains(&sid) || !queued.insert(sid.clone()) {
                continue;
            }
            let song = songs
                .get(fav)
                .or_else(|| songs.get(&sid))
                .or_else(|| cloud_songs.get(&sid));
            match song.and_then(CloudAddSong::from_song) {
                Some(add) => adds.push(add),
                None => counts.skipped_missing_meta += 1,
            }
        }
        if !adds.is_empty() {
            let resp = api.add_songs(&liked.listid, &adds)?;
            for (hash, fileid) in parse_added_fileids(&resp) {
                state.liked_fileids.insert(hash, fileid);
            }
            counts.favorites_pushed += adds.len();
        }
    }

    // ---- created cloud playlists -> local (with local union) ----
    let mut known_listids: HashSet<String> = cloud_lists.iter().map(|p| p.listid.clone()).collect();
    for cp in &cloud_created {
        let tracks = api.tracks(&cp.global_id).map_err(|e| format!("读取云端歌单「{}」失败：{e}", cp.name))?;
        counts.tracks_pulled += tracks.len();
        let mut cloud_ids: Vec<String> = Vec::new();
        let mut cloud_set: HashSet<String> = HashSet::new();
        let mut fileids: HashMap<String, String> = HashMap::new();
        for t in &tracks {
            let sid = t.hash.to_lowercase();
            cloud_songs.entry(sid.clone()).or_insert_with(|| t.to_song());
            if !t.fileid.is_empty() {
                fileids.insert(sid.clone(), t.fileid.clone());
            }
            if cloud_set.insert(sid.clone()) {
                cloud_ids.push(sid);
            }
        }
        // Prefer existing mapping; then local playlist with same id `kugou_<listid>`;
        // then an unmapped local playlist with the same name (merge instead of duplicate).
        let mapped_id = state
            .playlists
            .iter()
            .find(|(_, r)| r.listid == cp.listid)
            .map(|(lid, _)| lid.clone())
            .filter(|id| playlists.iter().any(|p| &p.id == id));
        let fallback_id = format!("kugou_{}", cp.listid);
        let local_id = if let Some(id) = mapped_id {
            id
        } else if playlists.iter().any(|p| p.id == fallback_id) {
            fallback_id
        } else if let Some(p) = playlists
            .iter()
            .find(|p| p.origin == "local" && !state.playlists.contains_key(&p.id) && p.name == cp.name)
        {
            p.id.clone()
        } else {
            let id = format!("kugou_{}", cp.listid);
            playlists.push(Playlist {
                id: id.clone(),
                name: if cp.name.is_empty() { "云端歌单".into() } else { cp.name.clone() },
                description: cp.intro.clone(),
                tags: Vec::new(),
                cover_color: "#2563eb".into(),
                emoji: "☁".into(),
                song_ids: Vec::new(),
                pinned: false,
                created_at: now,
                updated_at: now,
                origin: "kugou".into(),
            });
            counts.playlists_added += 1;
            id
        };
        let lp = playlists.iter_mut().find(|p| p.id == local_id).unwrap();
        for sid in &cloud_ids {
            if !lp.song_ids.iter().any(|s| s.eq_ignore_ascii_case(sid)) {
                lp.song_ids.push(sid.clone());
            }
        }
        // Preserve user's local display metadata on mapped local playlists, but
        // fill in a cloud cover emoji for cloud-origin ones.
        if lp.origin == "kugou" && cp.pic.is_some() && lp.description.is_empty() {
            // no-op for cover URL (Playlist uses color tile); keep simple
        }
        let local_song_ids = lp.song_ids.clone();
        state.playlists.insert(local_id.clone(), CloudListRef { listid: cp.listid.clone(), global_id: cp.global_id.clone() });
        state.playlist_fileids.insert(local_id.clone(), fileids);
        counts.playlists_updated += 1;

        // Push local songs missing on cloud.
        let (adds, missing) = cloud_adds_for(&local_song_ids, songs, &cloud_songs, &cloud_set);
        counts.skipped_missing_meta += missing;
        if !adds.is_empty() {
            let resp = api.add_songs(&cp.listid, &adds)?;
            let map = state.playlist_fileids.entry(local_id.clone()).or_default();
            for (hash, fileid) in parse_added_fileids(&resp) {
                map.insert(hash, fileid);
            }
            counts.tracks_pushed += adds.len();
        }
    }

    // Drop stale mappings for local playlists that no longer exist.
    let existing_local_ids: HashSet<String> = playlists.iter().map(|p| p.id.clone()).collect();
    state.playlists.retain(|lid, _| existing_local_ids.contains(lid));

    // ---- local playlists not mapped to cloud -> create cloud playlist ----
    let unmapped: Vec<Playlist> = playlists
        .iter()
        .filter(|p| p.origin != "mock" && !state.playlists.contains_key(&p.id) && p.origin != "kugou")
        .cloned()
        .collect();
    for p in unmapped {
        let cp = api.create_playlist(&p.name, &known_listids)?;
        known_listids.insert(cp.listid.clone());
        let (adds, missing) = cloud_adds_for(&p.song_ids, songs, &cloud_songs, &HashSet::new());
        counts.skipped_missing_meta += missing;
        let mut add_resp = Value::Null;
        if !adds.is_empty() {
            add_resp = api.add_songs(&cp.listid, &adds)?;
            counts.tracks_pushed += adds.len();
        }
        state.playlists.insert(
            p.id.clone(),
            CloudListRef { listid: cp.listid.clone(), global_id: cp.global_id.clone() },
        );
        let mut fids = HashMap::new();
        for (hash, fileid) in parse_added_fileids(&add_resp) {
            fids.insert(hash, fileid);
        }
        if !fids.is_empty() {
            state.playlist_fileids.insert(p.id.clone(), fids);
        }
        counts.playlists_pushed += 1;
    }

    let mut summary = format!(
        "酷狗云端：我喜欢 {liked_count} 首（新增收藏 +{}）· 云端歌单 {} 个（本地新增 {} / 上传 {}）· 上传收藏 {} · 上传曲目 {}",
        counts.favorites_added,
        cloud_created.len(),
        counts.playlists_added,
        counts.playlists_pushed,
        counts.favorites_pushed,
        counts.tracks_pushed
    );
    if counts.skipped_missing_meta > 0 {
        summary.push_str(&format!(" · {} 首缺少歌曲信息已跳过", counts.skipped_missing_meta));
    }
    let mut songs_out: Vec<Song> = cloud_songs.into_values().collect();
    songs_out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(CloudSyncOutcome { favorites, playlists, songs: songs_out, state, summary, now })
}

// ---------------------------------------------------------------------------
// Interactive cloud operations (mirror favorite / playlist mutations)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct CloudOpOutcome {
    pub message: String,
    pub is_error: bool,
    /// `(local_playlist_id, cloud_ref)` to record after e.g. playlist creation.
    pub map_playlist: Option<(String, CloudListRef)>,
    /// Local playlist id whose cloud mapping should be dropped.
    pub unmap_playlist: Option<String>,
    /// New `(hash, fileid)` entries for the liked playlist (remove fileid is in `removed_liked`).
    pub liked_fileids: Vec<(String, String)>,
    /// New `(hash, fileid)` entries for a local playlist.
    pub playlist_fileids: Option<(String, Vec<(String, String)>)>,
    /// Hash removed from liked playlist (clean up cached fileid).
    pub removed_liked: Option<String>,
    /// `(local_playlist_id, hash)` removed from a mapped playlist.
    pub removed_from_playlist: Option<(String, String)>,
}

impl CloudOpOutcome {
    fn ok(message: impl Into<String>) -> Self {
        Self { message: message.into(), is_error: false, ..Default::default() }
    }
    fn err(message: impl Into<String>) -> Self {
        Self { message: message.into(), is_error: true, ..Default::default() }
    }
}

pub fn op_add_liked(session: &KugouSession, add: CloudAddSong) -> CloudOpOutcome {
    let api = KugouCloudApi::new(session.clone());
    let lists = match api.user_playlists() {
        Ok(l) => l,
        Err(e) => return CloudOpOutcome::err(format!("同步到酷狗云端「我喜欢」失败：{e}")),
    };
    let Some(liked) = lists.into_iter().find(|p| p.is_liked()) else {
        return CloudOpOutcome::err("未找到酷狗云端「我喜欢」歌单，无法同步收藏");
    };
    match api.add_songs(&liked.listid, &[add]) {
        Ok(resp) => {
            let mut out = CloudOpOutcome::ok("已同步收藏到酷狗云端「我喜欢」");
            out.liked_fileids = parse_added_fileids(&resp);
            out
        }
        Err(e) => CloudOpOutcome::err(format!("同步到酷狗云端「我喜欢」失败：{e}")),
    }
}

pub fn op_remove_liked(session: &KugouSession, state: &CloudSyncState, hash: &str) -> CloudOpOutcome {
    let api = KugouCloudApi::new(session.clone());
    let target = hash.to_lowercase();
    let lists = match api.user_playlists() {
        Ok(l) => l,
        Err(e) => return CloudOpOutcome::err(format!("取消酷狗云端收藏失败：{e}")),
    };
    let Some(liked) = lists.into_iter().find(|p| p.is_liked()) else {
        return CloudOpOutcome::err("未找到酷狗云端「我喜欢」歌单，无法取消收藏");
    };
    let mut fileid = state.liked_fileids.get(&target).cloned().unwrap_or_default();
    let mut found_on_cloud = !fileid.is_empty();
    if fileid.is_empty() {
        match api.tracks(&liked.global_id) {
            Ok(tracks) => {
                if let Some(t) = tracks.iter().find(|t| t.hash.eq_ignore_ascii_case(&target)) {
                    fileid = t.fileid.clone();
                    found_on_cloud = true;
                }
            }
            Err(e) => return CloudOpOutcome::err(format!("取消酷狗云端收藏失败：{e}")),
        }
    }
    if !found_on_cloud {
        return CloudOpOutcome::ok("已取消收藏（酷狗云端「我喜欢」中已无此歌曲）");
    }
    if fileid.is_empty() {
        return CloudOpOutcome::err("取消酷狗云端收藏失败：缺少歌曲 fileid");
    }
    match api.remove_tracks(&liked.listid, &[fileid]) {
        Ok(()) => {
            let mut out = CloudOpOutcome::ok("已从酷狗云端「我喜欢」取消收藏");
            out.removed_liked = Some(target);
            out
        }
        Err(e) => CloudOpOutcome::err(format!("取消酷狗云端收藏失败：{e}")),
    }
}

/// Push a playlist to cloud: create the cloud playlist if it is not mapped yet
/// and upload its Kugou tracks. When `only_add` is supplied and the playlist
/// is already mapped, only that song is uploaded (interactive add path).
pub fn op_push_playlist(
    session: &KugouSession,
    state: &CloudSyncState,
    local_id: &str,
    playlist: &Playlist,
    songs: &HashMap<String, Song>,
    only_add: Option<CloudAddSong>,
) -> CloudOpOutcome {
    let api = KugouCloudApi::new(session.clone());
    if let Some(mapping) = state.playlists.get(local_id) {
        let mut adds: Vec<CloudAddSong> = Vec::new();
        if let Some(add) = only_add {
            adds.push(add);
        } else {
            let (a, _) = cloud_adds_for(&playlist.song_ids, songs, &HashMap::new(), &HashSet::new());
            adds = a;
        }
        if adds.is_empty() {
            return CloudOpOutcome::ok(format!("歌单「{}」已是最新", playlist.name));
        }
        return match api.add_songs(&mapping.listid, &adds) {
            Ok(resp) => {
                let fileids = parse_added_fileids(&resp);
                let mut out = CloudOpOutcome::ok(format!(
                    "已同步 {} 首到酷狗云端歌单「{}」",
                    adds.len(),
                    playlist.name
                ));
                out.playlist_fileids = Some((local_id.to_string(), fileids));
                out
            }
            Err(e) => CloudOpOutcome::err(format!("上传到酷狗云端歌单失败：{e}")),
        };
    }
    // Not mapped yet. If a previous create-op for this same local playlist is
    // still in flight (or the cloud list already exists with the same name and
    // is not mapped to another local playlist), adopt it instead of creating a
    // duplicate.
    let lists = match api.user_playlists() {
        Ok(l) => l,
        Err(e) => return CloudOpOutcome::err(format!("创建酷狗云端歌单失败：{e}")),
    };
    let mapped_cloud_ids: HashSet<String> = state.playlists.values().map(|r| r.listid.clone()).collect();
    let adopted = lists
        .iter()
        .find(|p| p.is_created() && p.name == playlist.name && !mapped_cloud_ids.contains(&p.listid))
        .cloned();
    let existing: HashSet<String> = lists.iter().map(|p| p.listid.clone()).collect();
    let mut was_adopted = false;
    let (cp, existing_hashes) = if let Some(found) = adopted {
        was_adopted = true;
        let existing_hashes: HashSet<String> = api
            .tracks(&found.global_id)
            .map(|ts| ts.into_iter().map(|t| t.hash.to_lowercase()).collect())
            .unwrap_or_default();
        (found, existing_hashes)
    } else {
        match api.create_playlist(&playlist.name, &existing) {
            Ok(c) => (c, HashSet::new()),
            Err(e) => return CloudOpOutcome::err(format!("创建酷狗云端歌单失败：{e}")),
        }
    };
    let mapping = CloudListRef { listid: cp.listid.clone(), global_id: cp.global_id.clone() };
    let (adds, _) = cloud_adds_for(&playlist.song_ids, songs, &HashMap::new(), &existing_hashes);
    let mut uploaded = 0usize;
    let mut fileids: Vec<(String, String)> = Vec::new();
    if !adds.is_empty() {
        match api.add_songs(&cp.listid, &adds) {
            Ok(resp) => {
                uploaded = adds.len();
                fileids = parse_added_fileids(&resp);
            }
            Err(e) => {
                let mut out = CloudOpOutcome::err(format!("歌单已创建但上传歌曲失败：{e}"));
                out.map_playlist = Some((local_id.to_string(), mapping));
                return out;
            }
        }
    }
    let mut out = CloudOpOutcome::ok(if was_adopted {
        format!("已同步歌单「{}」到酷狗云端（{} 首）", playlist.name, uploaded)
    } else {
        format!("已创建酷狗云端歌单「{}」并同步 {} 首歌曲", playlist.name, uploaded)
    });
    out.map_playlist = Some((local_id.to_string(), mapping));
    if !fileids.is_empty() {
        out.playlist_fileids = Some((local_id.to_string(), fileids));
    }
    out
}

pub fn op_remove_from_playlist(
    session: &KugouSession,
    state: &CloudSyncState,
    local_id: &str,
    hash: &str,
    title: &str,
) -> CloudOpOutcome {
    let Some(mapping) = state.playlists.get(local_id) else {
        return CloudOpOutcome::ok(format!("已移出「{title}」（歌单尚未关联酷狗云端）"));
    };
    let target = hash.to_lowercase();
    let api = KugouCloudApi::new(session.clone());
    let mut fileid = state
        .playlist_fileids
        .get(local_id)
        .and_then(|m| m.get(&target))
        .cloned()
        .unwrap_or_default();
    if fileid.is_empty() {
        let tracks = match api.tracks(&mapping.global_id) {
            Ok(t) => t,
            Err(e) => return CloudOpOutcome::err(format!("从酷狗云端歌单移除失败：{e}")),
        };
        let Some(track) = tracks.iter().find(|t| t.hash.eq_ignore_ascii_case(&target)) else {
            return CloudOpOutcome::ok(format!("已移出「{title}」（酷狗云端歌单中已无此歌曲）"));
        };
        fileid = track.fileid.clone();
    }
    if fileid.is_empty() {
        return CloudOpOutcome::err("从酷狗云端歌单移除失败：缺少歌曲 fileid");
    }
    match api.remove_tracks(&mapping.listid, &[fileid]) {
        Ok(()) => {
            let mut out = CloudOpOutcome::ok(format!("已从酷狗云端歌单移出「{title}」"));
            out.removed_from_playlist = Some((local_id.to_string(), target.clone()));
            // Prefer removing by cached hash; if we only had a fileid the hash
            // is still recorded in removed_from_playlist for cleanup.
            out
        }
        Err(e) => CloudOpOutcome::err(format!("从酷狗云端歌单移除失败：{e}")),
    }
}

pub fn op_delete_playlist(session: &KugouSession, local_id: &str, ref_: &CloudListRef, name: &str) -> CloudOpOutcome {
    let api = KugouCloudApi::new(session.clone());
    match api.delete_playlist(&ref_.listid) {
        Ok(()) => {
            let mut out = CloudOpOutcome::ok(format!("已删除酷狗云端歌单「{name}」"));
            out.unmap_playlist = Some(local_id.to_string());
            out
        }
        Err(e) => CloudOpOutcome::err(format!("删除酷狗云端歌单失败：{e}（本地已删除）")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_detection_and_add_payload() {
        assert!(is_kugou_hash("37A44E655AF023BB08E01384025E62B4"));
        assert!(!is_kugou_hash("s01"));
        let song = Song {
            id: "37a44e655af023bb08e01384025e62b4".into(),
            title: "小苹果".into(),
            album_id: Some("123".into()),
            album_audio_id: Some("456".into()),
            ..Default::default()
        };
        let add = CloudAddSong::from_song(&song).unwrap();
        assert_eq!(add.hash, "37A44E655AF023BB08E01384025E62B4");
        assert_eq!(add.album_id, "123");
        assert_eq!(add.mixsongid, "456");
    }

    #[test]
    fn parses_cloud_playlists_and_liked_marker() {
        let userid = "42";
        let normal = parse_cloud_playlist(
            &json!({"listid": 3, "name": "walkman", "type": 0, "source": 1, "is_def": 0, "list_create_userid": 42,
                    "global_collection_id": "collection_3_42_3_0", "count": 37, "intro": "hi"}),
            userid,
        )
        .unwrap();
        assert!(normal.is_created && !normal.is_liked());
        assert_eq!(normal.listid, "3");
        assert_eq!(normal.count, 37);
        let liked = parse_cloud_playlist(
            &json!({"listid": 2, "name": "我喜欢", "type": 0, "source": 1, "is_def": 2, "list_create_userid": 42}),
            userid,
        )
        .unwrap();
        assert!(liked.is_liked() && !liked.is_created());
        assert_eq!(liked.global_id, "collection_3_42_2_0");
        let default = parse_cloud_playlist(&json!({"listid": 1, "name": "默认收藏", "is_def": 1}), userid).unwrap();
        assert!(default.is_system_default() && !default.is_created());
        assert!(parse_cloud_playlist(&json!({"name": "no id"}), userid).is_none());
    }

    #[test]
    fn parses_cloud_track_into_song() {
        let t = parse_cloud_track(&json!({
            "hash": "8D9E10F4D9821DB5C29E25C255E4DCE1",
            "fileid": 12,
            "name": "Never Get Used To People - Life Letters.mp3",
            "singerinfo": [{"name": "Never Get Used To People", "id": 2258724}],
            "albuminfo": {"name": "Don't Leave", "id": 22168981},
            "album_id": "22168981",
            "mixsongid": 160044222,
            "timelen": 148088,
            "cover": "http://imge.kugou.com/stdmusic/{size}/x.jpg",
            "trans_param": {"language": "俄语"}
        }))
        .unwrap();
        assert_eq!(t.fileid, "12");
        assert_eq!(t.title, "Life Letters");
        assert_eq!(t.artists, vec!["Never Get Used To People".to_string()]);
        let s = t.to_song();
        assert_eq!(s.id, "8d9e10f4d9821db5c29e25c255e4dce1");
        assert_eq!(s.title, "Life Letters");
        assert_eq!(s.album_audio_id.as_deref(), Some("160044222"));
        assert_eq!(s.duration_ms, 148088);
        assert_eq!(s.cover.as_deref(), Some("http://imge.kugou.com/stdmusic/400/x.jpg"));
        assert_eq!(s.display_album.as_deref(), Some("Don't Leave"));
        // invalid hash skipped
        assert!(parse_cloud_track(&json!({"name": "no hash"})).is_none());
    }

    #[test]
    fn state_roundtrips_and_cloud_adds_dedupes() {
        let mut state = CloudSyncState::default();
        state.playlists.insert(
            "local_1".into(),
            CloudListRef { listid: "3".into(), global_id: "collection_3_42_3_0".into() },
        );
        let json = serde_json::to_string(&state).unwrap();
        let back: CloudSyncState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.playlists["local_1"].listid, "3");

        let mut songs = HashMap::new();
        let s = Song {
            id: "37a44e655af023bb08e01384025e62b4".into(),
            title: "小苹果".into(),
            ..Default::default()
        };
        songs.insert(s.id.clone(), s.clone());
        let mut already = HashSet::new();
        already.insert(s.id.clone());
        let (adds, missing) = cloud_adds_for(&[s.id.clone(), "s01".into()], &songs, &HashMap::new(), &already);
        assert!(adds.is_empty() && missing == 0);
        let (adds, missing) = cloud_adds_for(&[s.id.clone()], &songs, &HashMap::new(), &HashSet::new());
        assert_eq!(adds.len(), 1);
        assert_eq!(missing, 0);
    }
}
