//! Cloud sync interface + a real offline "folder sync" implementation (P2).
//!
//! `SyncSnapshot` captures favourites, local playlists, recent plays, search
//! history and social state. `merge_snapshot` performs deterministic,
//! conflict-tolerant merging (union for sets, newest-wins for playlists,
//! latest-played for recent, newest timestamp for search history). Point the
//! sync directory at any shared/synced folder (Syncthing, Dropbox, ...) to sync
//! between devices. A remote SyncProvider can reuse the same snapshot format.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::domain::*;
use crate::library::Library;
use crate::social::SocialState;

pub const SYNC_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSnapshot {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub exported_at: i64,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
    #[serde(default)]
    pub recent: Vec<RecentEntry>,
    #[serde(default)]
    pub search_history: Vec<SearchHistory>,
    #[serde(default)]
    pub social: SocialState,
}

fn default_version() -> u32 {
    SYNC_VERSION
}

impl Default for SyncSnapshot {
    fn default() -> Self {
        Self {
            version: SYNC_VERSION,
            exported_at: 0,
            favorites: Vec::new(),
            playlists: Vec::new(),
            recent: Vec::new(),
            search_history: Vec::new(),
            social: SocialState::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeStats {
    pub favorites_added: usize,
    pub playlists_added: usize,
    pub playlists_updated: usize,
    pub recent_added: usize,
    pub history_added: usize,
    pub following_added: usize,
    pub comments_added: usize,
}

impl MergeStats {
    pub fn summary(&self) -> String {
        format!(
            "收藏 +{} · 歌单 +{}/更新{} · 最近 +{} · 历史 +{} · 关注 +{} · 评论 +{}",
            self.favorites_added,
            self.playlists_added,
            self.playlists_updated,
            self.recent_added,
            self.history_added,
            self.following_added,
            self.comments_added
        )
    }
}

pub fn snapshot_from(library: &Library, social: &SocialState, now: i64) -> SyncSnapshot {
    SyncSnapshot {
        version: SYNC_VERSION,
        exported_at: now,
        favorites: library.favorites.clone(),
        // Only user-created local playlists are synced; editorial/mock playlists stay bundled.
        playlists: library.playlists.clone(),
        recent: library.recent.clone(),
        search_history: library.search_history.clone(),
        social: social.clone(),
    }
}

/// Merge `remote` into `local` (and `social`). Operation is symmetric enough
/// that merging A into B then B into A converges for sets and newest-wins data.
pub fn merge_snapshot(local: &mut Library, social: &mut SocialState, remote: &SyncSnapshot) -> MergeStats {
    let mut stats = MergeStats::default();

    // favourites: union, keeping local order first
    for f in &remote.favorites {
        if !local.favorites.contains(f) {
            local.favorites.push(f.clone());
            stats.favorites_added += 1;
        }
    }

    // playlists: match by id, newest updated_at wins; missing remote playlists are added
    for rp in &remote.playlists {
        if rp.id.is_empty() || rp.origin != "local" {
            continue;
        }
        match local.playlists.iter_mut().find(|p| p.id == rp.id) {
            Some(lp) => {
                if rp.updated_at > lp.updated_at {
                    *lp = rp.clone();
                    stats.playlists_updated += 1;
                }
            }
            None => {
                local.playlists.push(rp.clone());
                stats.playlists_added += 1;
            }
        }
    }
    // keep pinned first for stable presentation, then by created_at
    local.playlists.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(a.created_at.cmp(&b.created_at)));

    // recent: per song keep latest played_at and max play_count, then newest-first top 100
    {
        let mut map: HashMap<String, RecentEntry> = HashMap::new();
        for e in local.recent.iter().chain(remote.recent.iter()) {
            map.entry(e.song_id.clone())
                .and_modify(|cur| {
                    let play_count = cur.play_count.max(e.play_count);
                    if e.played_at > cur.played_at {
                        *cur = RecentEntry { song_id: e.song_id.clone(), played_at: e.played_at, play_count: cur.play_count.max(play_count) };
                    } else {
                        cur.play_count = play_count;
                    }
                })
                .or_insert_with(|| e.clone());
        }
        let mut merged: Vec<RecentEntry> = map.into_values().collect();
        merged.sort_by(|a, b| b.played_at.cmp(&a.played_at).then(a.song_id.cmp(&b.song_id)));
        merged.truncate(100);
        let before = local.recent.len();
        stats.recent_added = merged.len().saturating_sub(before);
        local.recent = merged;
    }

    // search history: union by (query, kind), keep newest timestamp, newest-first top 30
    {
        let mut merged: Vec<SearchHistory> = Vec::new();
        for h in local.search_history.iter().chain(remote.search_history.iter()) {
            match merged.iter_mut().find(|x| x.query == h.query && x.kind == h.kind) {
                Some(existing) => {
                    if h.at > existing.at {
                        existing.at = h.at;
                    }
                }
                None => merged.push(h.clone()),
            }
        }
        merged.sort_by(|a, b| b.at.cmp(&a.at));
        merged.truncate(30);
        let before = local.search_history.len();
        stats.history_added = merged.len().saturating_sub(before);
        local.search_history = merged;
    }

    // social: follow union, liked ids union, comments union by id
    for f in &remote.social.following {
        if !social.following.contains(f) {
            social.following.push(f.clone());
            stats.following_added += 1;
        }
    }
    for l in &remote.social.liked_comments {
        if !social.liked_comments.contains(l) {
            social.liked_comments.push(l.clone());
        }
    }
    for c in &remote.social.user_comments {
        if !social.user_comments.iter().any(|x| x.id == c.id) {
            social.user_comments.push(c.clone());
            stats.comments_added += 1;
        }
    }
    stats
}

/// HTTP remote sync endpoint helpers (P2/P3): a minimal REST contract that any
/// small server / serverless function / WebDAV bridge can implement:
///   GET  <url>  -> 200 JSON SyncSnapshot, or 404 when no snapshot exists yet
///   PUT  <url>  -> store the JSON body (200/201/204)
/// Optional `Authorization: Bearer <token>` is sent when `token` is non-empty.
pub fn http_get_snapshot(url: &str, token: &str) -> Result<Option<SyncSnapshot>, String> {
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(10)).build();
    let mut req = agent.get(url).set("Accept", "application/json");
    if !token.is_empty() {
        req = req.set("Authorization", &format!("Bearer {token}"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(ureq::Error::Status(code, _)) => return Err(format!("HTTP {code}")),
        Err(e) => return Err(format!("网络错误: {e}")),
    };
    let text = resp.into_string().map_err(|e| format!("读取响应失败: {e}"))?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str::<SyncSnapshot>(&text)
        .map(Some)
        .map_err(|e| format!("远端同步快照解析失败: {e}"))
}

pub fn http_put_snapshot(url: &str, token: &str, snap: &SyncSnapshot) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(10)).build();
    let body = serde_json::to_string(snap).map_err(|e| e.to_string())?;
    let mut req = agent.put(url).set("Content-Type", "application/json");
    if !token.is_empty() {
        req = req.set("Authorization", &format!("Bearer {token}"));
    }
    match req.send_string(&body) {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {code}")),
        Err(e) => Err(format!("网络错误: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist(id: &str, name: &str, updated_at: i64, songs: &[&str]) -> Playlist {
        Playlist {
            id: id.into(),
            name: name.into(),
            updated_at,
            created_at: 1,
            origin: "local".into(),
            song_ids: songs.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn merge_unions_and_resolves_conflicts() {
        let mut local = Library {
            favorites: vec!["s01".into()],
            playlists: vec![playlist("p1", "本地版本", 100, &["s01"]), playlist("p2", "仅本地", 100, &["s02"])],
            recent: vec![RecentEntry { song_id: "s01".into(), played_at: 100, play_count: 1 }],
            search_history: vec![SearchHistory { query: "夜航".into(), kind: SearchKind::All, at: 100 }],
        };
        let mut social = SocialState::default();
        social.following.push("ar1".into());
        let mut remote = SyncSnapshot {
            version: 1,
            exported_at: 500,
            favorites: vec!["s01".into(), "s03".into()],
            playlists: vec![
                playlist("p1", "云端版本", 200, &["s03", "s01"]), // newer -> replaces local p1
                playlist("p2", "云端旧版本", 50, &["s04"]),        // older -> ignored
                playlist("p3", "仅云端", 150, &["s05"]),            // new -> added
            ],
            recent: vec![
                RecentEntry { song_id: "s01".into(), played_at: 300, play_count: 2 },
                RecentEntry { song_id: "s02".into(), played_at: 200, play_count: 5 },
            ],
            search_history: vec![
                SearchHistory { query: "夜航".into(), kind: SearchKind::All, at: 400 },
                SearchHistory { query: "潮汐".into(), kind: SearchKind::Song, at: 50 },
            ],
            social: SocialState {
                following: vec!["ar1".into(), "ar2".into()],
                user_comments: vec![crate::social::Comment {
                    id: "c1".into(),
                    song_id: "s01".into(),
                    author: "云端".into(),
                    text: "来自另一台设备".into(),
                    created_at: 10,
                    base_likes: 0,
                    is_mine: true,
                    is_seed: false,
                }],
                liked_comments: vec!["seed_s01_0".into()],
            },
        };
        remote.social.following.push("ar2".into());
        remote.social.following.dedup();

        let stats = merge_snapshot(&mut local, &mut social, &remote);
        assert_eq!(local.favorites, vec!["s01".to_string(), "s03".to_string()]);
        assert_eq!(stats.favorites_added, 1);
        let p1 = local.playlists.iter().find(|p| p.id == "p1").unwrap();
        assert_eq!(p1.name, "云端版本");
        assert_eq!(p1.song_ids, vec!["s03".to_string(), "s01".to_string()]);
        let p2 = local.playlists.iter().find(|p| p.id == "p2").unwrap();
        assert_eq!(p2.name, "仅本地", "older remote version must not overwrite local");
        assert!(local.playlists.iter().any(|p| p.id == "p3" && p.name == "仅云端"));
        assert_eq!(stats.playlists_updated, 1);
        assert_eq!(stats.playlists_added, 1);
        // recent merged: s01 keeps latest timestamp and max play_count
        let s01 = local.recent.iter().find(|r| r.song_id == "s01").unwrap();
        assert_eq!(s01.played_at, 300);
        assert_eq!(s01.play_count, 2);
        assert_eq!(local.recent[0].song_id, "s01");
        assert_eq!(local.recent[1].song_id, "s02");
        // history newest timestamp wins, sorted newest-first
        assert_eq!(local.search_history[0].query, "夜航");
        assert_eq!(local.search_history[0].at, 400);
        assert_eq!(local.search_history.len(), 2);
        // social union
        assert_eq!(social.following, vec!["ar1".to_string(), "ar2".to_string()]);
        assert_eq!(social.user_comments.len(), 1);
        assert!(social.liked_comments.contains(&"seed_s01_0".to_string()));

        // merging the same snapshot again is idempotent for sets
        let stats2 = merge_snapshot(&mut local, &mut social, &remote);
        assert_eq!(stats2.favorites_added, 0);
        assert_eq!(stats2.playlists_added, 0);
        assert_eq!(local.favorites.len(), 2);
        assert_eq!(social.user_comments.len(), 1);
        assert_eq!(local.playlists.len(), 3);
    }

    #[test]
    fn snapshot_is_serde_roundtrip_and_ignores_nonlocal_playlists() {
        let lib = Library {
            favorites: vec!["s01".into()],
            playlists: vec![playlist("p1", "x", 1, &["s01"])],
            ..Default::default()
        };
        let snap = snapshot_from(&lib, &SocialState::default(), 42);
        let json = serde_json::to_string(&snap).unwrap();
        let back: SyncSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.favorites, vec!["s01".to_string()]);
        assert_eq!(back.exported_at, 42);

        let mut local = Library::default();
        let mut social = SocialState::default();
        let mut remote = back.clone();
        remote.playlists.push(Playlist { id: "mockpl".into(), origin: "mock".into(), ..Default::default() });
        merge_snapshot(&mut local, &mut social, &remote);
        assert_eq!(local.playlists.len(), 1, "non-local playlists are never imported");
    }

    #[test]
    fn http_sync_roundtrip_against_local_fixture_server() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};

        let remote = SyncSnapshot {
            version: 1,
            exported_at: 77,
            favorites: vec!["s07".into()],
            social: SocialState { following: vec!["ar3".into()], ..Default::default() },
            ..Default::default()
        };
        let remote_json = serde_json::to_string(&remote).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let uploaded: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let uploaded2 = uploaded.clone();
        let handle = std::thread::spawn(move || {
            let remote_json = remote_json;
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                if content_length > 0 {
                    reader.read_exact(&mut body).unwrap();
                }
                let mut stream = stream;
                if request_line.starts_with("GET") {
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", remote_json.len(), remote_json);
                    stream.write_all(resp.as_bytes()).unwrap();
                } else if request_line.starts_with("PUT") {
                    *uploaded2.lock().unwrap() = Some(String::from_utf8(body).unwrap());
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
                } else {
                    stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                }
            }
        });
        let url = format!("http://{addr}/sync");
        let got = http_get_snapshot(&url, "secret-token").unwrap().expect("remote snapshot");
        assert_eq!(got.favorites, vec!["s07".to_string()]);
        assert_eq!(got.social.following, vec!["ar3".to_string()]);
        let mut local = Library::default();
        let mut social = SocialState::default();
        local.favorites.push("s01".into());
        social.following.push("ar1".into());
        let stats = merge_snapshot(&mut local, &mut social, &got);
        assert_eq!(stats.favorites_added, 1);
        let snap = snapshot_from(&local, &social, 123);
        http_put_snapshot(&url, "secret-token", &snap).unwrap();
        handle.join().unwrap();
        let body = uploaded.lock().unwrap().clone().expect("PUT body captured");
        let put_snap: SyncSnapshot = serde_json::from_str(&body).unwrap();
        assert!(put_snap.favorites.contains(&"s01".to_string()) && put_snap.favorites.contains(&"s07".to_string()));
        assert!(put_snap.social.following.contains(&"ar1".to_string()) && put_snap.social.following.contains(&"ar3".to_string()));
    }
}
