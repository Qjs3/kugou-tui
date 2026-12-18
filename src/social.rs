//! Local social state (P2): comments, likes and followed artists. Persisted as
//! JSON in the SQLite `meta` table; seeded demo comments make every mock song
//! feel populated. The same structures are the interface for a remote provider.

use serde::{Deserialize, Serialize};

use crate::domain::Song;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub song_id: String,
    pub author: String,
    pub text: String,
    pub created_at: i64,
    #[serde(default)]
    pub base_likes: u32,
    #[serde(default)]
    pub is_mine: bool,
    #[serde(default)]
    pub is_seed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SocialState {
    #[serde(default)]
    pub following: Vec<String>,
    #[serde(default)]
    pub user_comments: Vec<Comment>,
    #[serde(default)]
    pub liked_comments: Vec<String>,
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

impl SocialState {
    pub fn is_following(&self, artist_id: &str) -> bool {
        self.following.iter().any(|a| a == artist_id)
    }

    pub fn toggle_follow(&mut self, artist_id: &str) -> bool {
        if self.is_following(artist_id) {
            self.following.retain(|a| a != artist_id);
            false
        } else {
            self.following.push(artist_id.to_string());
            true
        }
    }

    pub fn is_liked(&self, comment_id: &str) -> bool {
        self.liked_comments.iter().any(|c| c == comment_id)
    }

    /// Toggle a like; returns the new liked state.
    pub fn toggle_like(&mut self, comment_id: &str) -> bool {
        if self.is_liked(comment_id) {
            self.liked_comments.retain(|c| c != comment_id);
            false
        } else {
            self.liked_comments.push(comment_id.to_string());
            true
        }
    }

    pub fn add_comment(&mut self, song_id: &str, author: &str, text: &str, now: i64) -> Comment {
        let seq = self.user_comments.len() as u64 + 1;
        let id = format!("mine_{}_{}", now, seq);
        let c = Comment {
            id,
            song_id: song_id.to_string(),
            author: author.to_string(),
            text: text.trim().to_string(),
            created_at: now,
            base_likes: 0,
            is_mine: true,
            is_seed: false,
        };
        self.user_comments.push(c.clone());
        c
    }

    pub fn delete_comment(&mut self, id: &str) -> bool {
        let before = self.user_comments.len();
        self.user_comments.retain(|c| c.id != id || !c.is_mine);
        self.liked_comments.retain(|c| c != id);
        self.user_comments.len() != before
    }
}

/// Deterministic demo comments for a song (two per song, varying by id/tags).
pub fn seed_comments(song: &Song) -> Vec<Comment> {
    let h = fnv(&song.id);
    let authors = ["云村听众", "夜行的人", "耳机里的猫", "路过的风", "慢热患者", "北纬三十度"];
    let templates: [&str; 8] = [
        "前奏一响就沦陷了，单曲循环中。",
        "深夜戴耳机听这首，太有画面感了。",
        "歌词写得很克制，但每一句都戳心。",
        "编曲层次好舒服，推荐给每一个晚睡的人。",
        "通勤路上随机到这首，一整天心情都变好了。",
        "副歌进来的那一刻，鸡皮疙瘩起来了。",
        "适合下雨天靠窗听，世界都安静了。",
        "收藏了，希望更多人听到这首歌。",
    ];
    let n = 2 + (h % 2) as usize; // 2 or 3 seeded comments
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let hi = fnv(&format!("{}:{}", song.id, i));
        let author_idx = (hi as usize) % authors.len();
        let author = authors[author_idx];
        let hi_shifted = (hi >> 8) as usize;
        let idx = (hi_shifted + i) % templates.len();
        let tpl = templates[idx];
        let text = if i == 0 {
            format!("《{}》{}", song.title, tpl)
        } else {
            tpl.to_string()
        };
        out.push(Comment {
            id: format!("seed_{}_{}", song.id, i),
            song_id: song.id.clone(),
            author: author.to_string(),
            text,
            created_at: 1_700_000_000 + (hi % 9_000_000) as i64,
            base_likes: 3 + (hi % 97) as u32,
            is_mine: false,
            is_seed: true,
        });
    }
    out
}

/// All comments for a song: the user's own (newest first) followed by seeded ones.
pub fn comments_for(state: &SocialState, song: &Song) -> Vec<Comment> {
    let mut mine: Vec<Comment> = state.user_comments.iter().filter(|c| c.song_id == song.id).cloned().collect();
    mine.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let mut all = mine;
    all.extend(seed_comments(song));
    all
}

/// Displayed like count = base likes + (liked by me ? 1 : 0).
pub fn likes_for(state: &SocialState, c: &Comment) -> u32 {
    c.base_likes + if state.is_liked(&c.id) { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Song {
        Song { id: id.into(), title: "测试歌曲".into(), ..Default::default() }
    }

    #[test]
    fn seeded_comments_are_deterministic_and_nonempty() {
        let a = seed_comments(&song("s01"));
        let b = seed_comments(&song("s01"));
        assert_eq!(a, b);
        assert!((2..=3).contains(&a.len()));
        assert!(a[0].text.contains("测试歌曲"));
        assert!(a.iter().all(|c| c.is_seed && !c.is_mine && c.base_likes >= 3));
    }

    #[test]
    fn add_like_delete_comment_flow() {
        let mut st = SocialState::default();
        let s = song("s01");
        let seeds = seed_comments(&s);
        let c = st.add_comment("s01", "我", "  好听！ ", 100);
        assert!(c.is_mine && !c.is_seed && c.text == "好听！");
        let all = comments_for(&st, &s);
        assert_eq!(all.len(), seeds.len() + 1);
        assert_eq!(all[0].id, c.id, "own comment first");
        assert_eq!(likes_for(&st, &seeds[0]), seeds[0].base_likes);
        assert!(st.toggle_like(&seeds[0].id));
        assert_eq!(likes_for(&st, &seeds[0]), seeds[0].base_likes + 1);
        assert!(!st.toggle_like(&seeds[0].id));
        assert!(!st.delete_comment(&seeds[0].id), "seeded comments cannot be deleted");
        assert!(st.delete_comment(&c.id));
        assert!(comments_for(&st, &s).len() == seeds.len());
    }

    #[test]
    fn follow_toggles() {
        let mut st = SocialState::default();
        assert!(!st.is_following("ar1"));
        assert!(st.toggle_follow("ar1"));
        assert!(st.is_following("ar1"));
        assert!(!st.toggle_follow("ar1"));
        assert!(!st.is_following("ar1"));
    }
}
