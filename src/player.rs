//! Player state machine: queue, play modes, retry-once policy, resume and
//! persistence snapshots. It is independent of TUI/audio I/O: every operation
//! returns `PlayerEffect`s that the runtime executes.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::audio::{AudioCmd, AudioEvent};
use crate::domain::*;

#[derive(Debug, Clone)]
pub enum PlayerEffect {
    /// Resolve a stream for `song_id` (token guards against stale results).
    Load { token: u64, song_id: SongId, start_ms: u64 },
    Audio(AudioCmd),
    TrackChanged { song_id: SongId },
    Persist,
    Toast(String),
}

#[derive(Debug)]
pub struct Player {
    pub queue: Vec<QueueItem>,
    pub current: Option<usize>,
    pub state: PlayerState,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: u8,
    pub muted: bool,
    pub mode: PlayMode,
    pub speed: f32,
    pub quality: Quality,
    shuffle_order: Vec<String>,
    failed: HashSet<String>,
    next_uid: u64,
    pub load_token: u64,
    loading_since: Option<Instant>,
    pause_on_start: bool,
    retry_attempt: u8,
    durations: HashMap<SongId, u64>,
}

impl Default for Player {
    fn default() -> Self {
        Self::new(70, false, PlayMode::RepeatAll, 1.0, Quality::High)
    }
}

impl Player {
    pub fn new(volume: u8, muted: bool, mode: PlayMode, speed: f32, quality: Quality) -> Self {
        Self {
            queue: Vec::new(),
            current: None,
            state: PlayerState::Idle,
            position_ms: 0,
            duration_ms: 0,
            volume: volume.min(100),
            muted,
            mode,
            speed,
            quality,
            shuffle_order: Vec::new(),
            failed: HashSet::new(),
            next_uid: 0,
            load_token: 0,
            loading_since: None,
            pause_on_start: false,
            retry_attempt: 0,
            durations: HashMap::new(),
        }
    }

    pub fn register_song(&mut self, song_id: &str, duration_ms: u64) {
        self.durations.insert(song_id.to_string(), duration_ms);
    }

    pub fn current_item(&self) -> Option<&QueueItem> {
        self.current.and_then(|i| self.queue.get(i))
    }

    pub fn current_song_id(&self) -> Option<&str> {
        self.current_item().map(|q| q.song_id.as_str())
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        PlaybackSnapshot {
            current_uid: self.current_item().map(|q| q.uid.clone()),
            position_ms: self.position_ms,
            volume: self.volume,
            muted: self.muted,
            mode: self.mode,
            speed: self.speed,
            quality: self.quality,
        }
    }

    fn new_uid(&mut self) -> String {
        self.next_uid += 1;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        format!("q{}-{}", nanos % 1_000_000, self.next_uid)
    }

    fn make_items(&mut self, song_ids: &[String]) -> Vec<QueueItem> {
        song_ids
            .iter()
            .map(|sid| QueueItem { uid: self.new_uid(), song_id: sid.clone() })
            .collect()
    }

    fn xorshift(seed: &mut u64) -> u64 {
        let mut x = *seed;
        if x == 0 {
            x = 0x9E3779B97F4A7C15;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *seed = x;
        x
    }

    fn shuffle_uids(&self, keep_front: Option<&str>) -> Vec<String> {
        let mut uids: Vec<String> = self
            .queue
            .iter()
            .map(|q| q.uid.clone())
            .filter(|u| Some(u.as_str()) != keep_front)
            .collect();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        let mut seed = now ^ ((self.queue.len() as u64) << 32) ^ 0xA5A5_5A5A;
        for i in (1..uids.len()).rev() {
            let j = (Self::xorshift(&mut seed) % (i as u64 + 1)) as usize;
            uids.swap(i, j);
        }
        let mut out = Vec::with_capacity(self.queue.len());
        if let Some(k) = keep_front {
            out.push(k.to_string());
        }
        out.extend(uids);
        out
    }

    fn rebuild_shuffle(&mut self, keep_current: bool) {
        let keep = if keep_current {
            self.current_item().map(|q| q.uid.clone())
        } else {
            None
        };
        self.shuffle_order = self.shuffle_uids(keep.as_deref());
    }

    fn play_index(&mut self, index: usize, start_ms: u64, autoplay: bool) -> Vec<PlayerEffect> {
        if index >= self.queue.len() {
            return vec![];
        }
        let uid = self.queue[index].uid.clone();
        let song_id = self.queue[index].song_id.clone();
        self.failed.remove(&uid);
        self.current = Some(index);
        self.state = PlayerState::Loading { song_id: song_id.clone() };
        self.position_ms = start_ms;
        self.duration_ms = self.durations.get(&song_id).copied().unwrap_or(0);
        self.load_token += 1;
        self.loading_since = Some(Instant::now());
        self.pause_on_start = !autoplay;
        self.retry_attempt = 0;
        let mut effects = vec![
            PlayerEffect::Load { token: self.load_token, song_id: song_id.clone(), start_ms },
            PlayerEffect::TrackChanged { song_id },
        ];
        if !autoplay {
            // The load effect asks the runtime to resolve and load; the player will
            // pause on Started so restored sessions do not startle the user.
        }
        effects.push(PlayerEffect::Persist);
        effects
    }

    fn stop_effects(&mut self, clear_current: bool) -> Vec<PlayerEffect> {
        self.load_token += 1;
        self.state = PlayerState::Idle;
        self.loading_since = None;
        self.pause_on_start = false;
        self.position_ms = 0;
        self.duration_ms = 0;
        if clear_current {
            self.current = None;
        }
        vec![PlayerEffect::Audio(AudioCmd::Stop), PlayerEffect::Persist]
    }

    /// Replace the queue and start playing at `start_index`.
    pub fn play_songs(&mut self, song_ids: &[String], start_index: usize) -> Vec<PlayerEffect> {
        self.play_songs_at(song_ids, start_index, 0)
    }

    /// Replace the queue and start playing at `start_index` from `start_ms`
    /// (used when jumping to a lyric line from search results).
    pub fn play_songs_at(&mut self, song_ids: &[String], start_index: usize, start_ms: u64) -> Vec<PlayerEffect> {
        if song_ids.is_empty() {
            return vec![];
        }
        self.queue = self.make_items(song_ids);
        self.failed.clear();
        let start = start_index.min(self.queue.len().saturating_sub(1));
        if self.mode == PlayMode::Shuffle {
            let keep = Some(self.queue[start].uid.clone());
            self.shuffle_order = self.shuffle_uids(keep.as_deref());
        }
        self.play_index(start, start_ms, true)
    }

    /// Start playing a specific queue item (e.g. Enter in the queue view).
    pub fn jump_to(&mut self, index: usize) -> Vec<PlayerEffect> {
        self.play_index(index, 0, true)
    }

    pub fn append(&mut self, song_ids: &[String]) -> Vec<PlayerEffect> {
        if song_ids.is_empty() {
            return vec![];
        }
        let items = self.make_items(song_ids);
        let was_empty = self.queue.is_empty();
        self.queue.extend(items);
        if self.mode == PlayMode::Shuffle {
            self.rebuild_shuffle(true);
        }
        if was_empty && self.current.is_none() {
            return self.play_index(0, 0, true);
        }
        vec![PlayerEffect::Persist]
    }

    /// Insert songs right after the current item (or at the front when idle).
    pub fn play_next(&mut self, song_ids: &[String]) -> Vec<PlayerEffect> {
        if song_ids.is_empty() {
            return vec![];
        }
        let items = self.make_items(song_ids);
        let insert_at = self.current.map(|i| i + 1).unwrap_or(0);
        self.queue.splice(insert_at..insert_at, items);
        if let Some(cur) = self.current {
            if insert_at <= cur {
                self.current = Some(cur + 1);
            }
        }
        if self.mode == PlayMode::Shuffle {
            self.rebuild_shuffle(true);
        }
        if self.current.is_none() && self.state == PlayerState::Idle && !self.queue.is_empty() {
            // Idle with a stale queue: keep queue only, do not auto-start.
        }
        vec![PlayerEffect::Persist]
    }

    pub fn remove_item(&mut self, uid: &str) -> Vec<PlayerEffect> {
        let Some(pos) = self.queue.iter().position(|q| q.uid == uid) else {
            return vec![];
        };
        let was_current = self.current == Some(pos);
        let current_before = self.current;
        self.queue.remove(pos);
        self.shuffle_order.retain(|u| u != uid);
        self.failed.remove(uid);
        if self.queue.is_empty() {
            return self.stop_effects(true);
        }
        if was_current {
            let next_idx = pos.min(self.queue.len() - 1);
            return self.play_index(next_idx, 0, true);
        }
        if let Some(cur) = current_before {
            if pos < cur {
                self.current = Some(cur - 1);
            }
        }
        vec![PlayerEffect::Persist]
    }

    pub fn move_item(&mut self, uid: &str, delta: i32) -> Vec<PlayerEffect> {
        let Some(pos) = self.queue.iter().position(|q| q.uid == uid) else {
            return vec![];
        };
        let target = pos as i64 + delta as i64;
        if target < 0 || target >= self.queue.len() as i64 || delta == 0 {
            return vec![];
        }
        let target = target as usize;
        self.queue.swap(pos, target);
        if self.current == Some(pos) {
            self.current = Some(target);
        } else if self.current == Some(target) {
            self.current = Some(pos);
        }
        vec![PlayerEffect::Persist]
    }

    pub fn clear_queue(&mut self) -> Vec<PlayerEffect> {
        self.queue.clear();
        self.shuffle_order.clear();
        self.failed.clear();
        self.stop_effects(true)
    }

    /// Explicit pause (MPRIS/tray). Returns no effects when already paused/idle.
    pub fn pause(&mut self) -> Vec<PlayerEffect> {
        if matches!(self.state, PlayerState::Playing) {
            self.state = PlayerState::Paused;
            vec![PlayerEffect::Audio(AudioCmd::Pause), PlayerEffect::Persist]
        } else {
            vec![]
        }
    }

    /// Explicit play (MPRIS/tray): resumes when paused, restarts current/queue
    /// from the beginning when stopped, no-op while already playing.
    pub fn play(&mut self) -> Vec<PlayerEffect> {
        match &self.state {
            PlayerState::Playing | PlayerState::Loading { .. } | PlayerState::Buffering => vec![],
            PlayerState::Paused => {
                self.state = PlayerState::Playing;
                vec![PlayerEffect::Audio(AudioCmd::Play), PlayerEffect::Persist]
            }
            PlayerState::Error { .. } => self.retry_current(),
            PlayerState::Idle => {
                if let Some(i) = self.current {
                    if i < self.queue.len() {
                        return self.play_index(i, 0, true);
                    }
                }
                if !self.queue.is_empty() {
                    return self.play_index(0, 0, true);
                }
                vec![]
            }
        }
    }

    /// Stop playback while keeping the queue/current item for a later Play.
    pub fn stop(&mut self) -> Vec<PlayerEffect> {
        if self.state == PlayerState::Idle && self.current.is_none() {
            return vec![];
        }
        self.stop_effects(false)
    }

    pub fn toggle(&mut self) -> Vec<PlayerEffect> {
        match &self.state {
            PlayerState::Playing => {
                self.state = PlayerState::Paused;
                vec![PlayerEffect::Audio(AudioCmd::Pause), PlayerEffect::Persist]
            }
            PlayerState::Paused => {
                self.state = PlayerState::Playing;
                vec![PlayerEffect::Audio(AudioCmd::Play), PlayerEffect::Persist]
            }
            PlayerState::Error { .. } => self.retry_current(),
            PlayerState::Idle => {
                if self.current.is_some() || !self.queue.is_empty() {
                    return self.play();
                }
                vec![]
            }
            _ => vec![],
        }
    }

    /// True when playback is intended to be running (Playing, or loading/
    /// buffering a track that was started with autoplay).
    pub fn is_playing_intent(&self) -> bool {
        match &self.state {
            PlayerState::Playing => true,
            PlayerState::Loading { .. } | PlayerState::Buffering => !self.pause_on_start,
            _ => false,
        }
    }

    pub fn retry_current(&mut self) -> Vec<PlayerEffect> {
        if let Some(i) = self.current {
            let pos = self.position_ms;
            let uid = self.queue.get(i).map(|q| q.uid.clone());
            if let Some(uid) = uid {
                self.failed.remove(&uid);
            }
            return self.play_index(i, pos, true);
        }
        vec![]
    }

    fn first_playable_from(&self, order: &[usize], skip_failed: bool) -> Option<usize> {
        order.iter().copied().find(|&i| {
            let Some(item) = self.queue.get(i) else { return false };
            if skip_failed && self.failed.contains(&item.uid) {
                return false;
            }
            true
        })
    }

    /// Compute the next queue index for auto-advance or manual skip.
    fn next_index(&self, manual: bool, skip_failed: bool) -> Option<usize> {
        let len = self.queue.len();
        if len == 0 {
            return None;
        }
        let cur = self.current?;
        match self.mode {
            PlayMode::RepeatOne if !manual => {
                let uid = &self.queue[cur].uid;
                if skip_failed && self.failed.contains(uid) {
                    // fall through to linear next skipping failed
                    let order: Vec<usize> = ((cur + 1)..len).chain(0..cur).collect();
                    self.first_playable_from(&order, skip_failed)
                } else {
                    Some(cur)
                }
            }
            PlayMode::Sequential if !manual => {
                let order: Vec<usize> = ((cur + 1)..len).collect();
                self.first_playable_from(&order, skip_failed)
            }
            PlayMode::Sequential if manual => {
                if cur + 1 < len {
                    let order = vec![cur + 1];
                    self.first_playable_from(&order, false)
                } else {
                    None
                }
            }
            PlayMode::RepeatOne | PlayMode::RepeatAll => {
                // others first, then wrap around to the current track itself (needed
                // for one-item queues and when every other track has failed)
                let order: Vec<usize> = ((cur + 1)..len).chain(0..=cur).collect();
                self.first_playable_from(&order, skip_failed)
            }
            PlayMode::Shuffle => {
                if self.shuffle_order.is_empty() {
                    return None;
                }
                let cur_uid = self.queue[cur].uid.clone();
                let pos = self.shuffle_order.iter().position(|u| *u == cur_uid).unwrap_or(0);
                let order_uids: Vec<String> = self.shuffle_order[pos + 1..]
                    .iter()
                    .chain(self.shuffle_order[..pos + 1].iter())
                    .cloned()
                    .collect();
                if order_uids.is_empty() {
                    return Some(cur);
                }
                // If nothing else is playable, allow repeat of non-failed items.
                let mapped: Vec<usize> = order_uids
                    .iter()
                    .filter_map(|u| self.queue.iter().position(|q| &q.uid == u))
                    .collect();
                if let Some(i) = self.first_playable_from(&mapped, skip_failed) {
                    return Some(i);
                }
                if skip_failed {
                    // all others failed: repeat current if not failed
                    if !self.failed.contains(&self.queue[cur].uid) {
                        return Some(cur);
                    }
                    None
                } else {
                    mapped.first().copied().or(Some(cur))
                }
            }
            _ => None,
        }
    }

    pub fn next(&mut self, manual: bool) -> Vec<PlayerEffect> {
        if self.queue.is_empty() {
            return vec![];
        }
        match self.next_index(manual, !manual) {
            Some(i) => self.play_index(i, 0, true),
            None => {
                if manual {
                    vec![PlayerEffect::Toast("已经是最后一首了".into())]
                } else {
                    self.stop_effects(true)
                }
            }
        }
    }

    pub fn prev(&mut self) -> Vec<PlayerEffect> {
        let len = self.queue.len();
        if len == 0 {
            return vec![];
        }
        // Restart the current track if we are more than 3 seconds in.
        if self.position_ms > 3000 {
            return self.seek(0);
        }
        let Some(cur) = self.current else {
            return vec![];
        };
        let target = match self.mode {
            PlayMode::Shuffle => {
                let cur_uid = self.queue[cur].uid.clone();
                let pos = self.shuffle_order.iter().position(|u| *u == cur_uid).unwrap_or(0);
                let prev_uid = if pos == 0 {
                    self.shuffle_order.last()
                } else {
                    self.shuffle_order.get(pos - 1)
                };
                prev_uid.and_then(|u| self.queue.iter().position(|q| &q.uid == u)).unwrap_or(cur)
            }
            PlayMode::Sequential => cur.saturating_sub(1),
            _ => (cur + len - 1) % len,
        };
        self.play_index(target, 0, true)
    }

    pub fn seek(&mut self, pos_ms: u64) -> Vec<PlayerEffect> {
        if self.current.is_none() || matches!(self.state, PlayerState::Idle | PlayerState::Error { .. }) {
            return vec![];
        }
        let max = if self.duration_ms > 0 { self.duration_ms } else { pos_ms };
        let pos = pos_ms.min(max);
        self.position_ms = pos;
        vec![PlayerEffect::Audio(AudioCmd::Seek(pos)), PlayerEffect::Persist]
    }

    pub fn seek_relative(&mut self, delta_ms: i64) -> Vec<PlayerEffect> {
        let target = (self.position_ms as i64 + delta_ms).max(0) as u64;
        self.seek(target)
    }

    pub fn set_volume(&mut self, volume: i32) -> Vec<PlayerEffect> {
        self.volume = volume.clamp(0, 100) as u8;
        self.volume_effects()
    }

    pub fn adjust_volume(&mut self, delta: i32) -> Vec<PlayerEffect> {
        self.set_volume(self.volume as i32 + delta)
    }

    pub fn toggle_mute(&mut self) -> Vec<PlayerEffect> {
        self.muted = !self.muted;
        self.volume_effects()
    }

    fn volume_effects(&self) -> Vec<PlayerEffect> {
        vec![
            PlayerEffect::Audio(AudioCmd::SetVolume { volume: self.volume, muted: self.muted }),
            PlayerEffect::Persist,
        ]
    }

    pub fn set_mode(&mut self, mode: PlayMode) -> Vec<PlayerEffect> {
        self.mode = mode;
        if self.mode == PlayMode::Shuffle {
            self.rebuild_shuffle(true);
        }
        vec![
            PlayerEffect::Toast(format!("播放模式：{}", self.mode.label())),
            PlayerEffect::Persist,
        ]
    }

    pub fn cycle_mode(&mut self) -> Vec<PlayerEffect> {
        self.set_mode(self.mode.next())
    }

    pub fn set_speed(&mut self, speed: f32) -> Vec<PlayerEffect> {
        self.speed = speed.clamp(0.5, 2.0);
        vec![PlayerEffect::Audio(AudioCmd::SetSpeed(self.speed)), PlayerEffect::Persist]
    }

    pub fn set_quality(&mut self, quality: Quality) -> Vec<PlayerEffect> {
        self.quality = quality;
        vec![PlayerEffect::Toast(format!("音质：{}（重新解析当前音源）", self.quality.label())), PlayerEffect::Persist]
    }

    pub fn cycle_quality(&mut self) -> Vec<PlayerEffect> {
        self.set_quality(self.quality.next())
    }

    /// Re-resolve and reload the current track at `start_ms` (used when the
    /// quality changes). Does not emit `TrackChanged` (no duplicate recent play).
    pub fn reload_current(&mut self, start_ms: u64, autoplay: bool) -> Vec<PlayerEffect> {
        let Some(i) = self.current else { return vec![] };
        let uid = self.queue[i].uid.clone();
        let song_id = self.queue[i].song_id.clone();
        self.failed.remove(&uid);
        self.state = PlayerState::Loading { song_id: song_id.clone() };
        self.position_ms = start_ms.min(if self.duration_ms > 0 { self.duration_ms } else { start_ms });
        self.load_token += 1;
        self.loading_since = Some(Instant::now());
        self.pause_on_start = !autoplay;
        self.retry_attempt = 0;
        let _ = uid;
        vec![
            PlayerEffect::Load { token: self.load_token, song_id, start_ms: self.position_ms },
            PlayerEffect::Persist,
        ]
    }

    /// Restore queue + progress from disk. Current track is loaded but paused.
    pub fn restore(&mut self, queue: Vec<QueueItem>, snapshot: &PlaybackSnapshot) -> Vec<PlayerEffect> {
        self.volume = snapshot.volume.min(100);
        self.muted = snapshot.muted;
        self.mode = snapshot.mode;
        self.speed = snapshot.speed.clamp(0.5, 2.0);
        self.quality = snapshot.quality;
        self.queue = queue;
        // make sure generated uids don't collide with restored ones
        self.next_uid = self.queue.len() as u64 + 1;
        self.failed.clear();
        self.current = None;
        self.state = PlayerState::Idle;
        self.position_ms = 0;
        self.duration_ms = 0;
        if self.mode == PlayMode::Shuffle {
            self.rebuild_shuffle(false);
        }
        if let Some(uid) = snapshot.current_uid.as_deref() {
            if let Some(idx) = self.queue.iter().position(|q| q.uid == uid) {
                let song_id = self.queue[idx].song_id.clone();
                let dur = self.durations.get(&song_id).copied().unwrap_or(0);
                let start = if dur > 0 { snapshot.position_ms.min(dur) } else { snapshot.position_ms };
                return self.play_index(idx, start, false);
            }
        }
        vec![]
    }

    fn handle_error(&mut self, message: String) -> Vec<PlayerEffect> {
        let Some(i) = self.current else {
            return vec![];
        };
        let song_id = self.queue[i].song_id.clone();
        let uid = self.queue[i].uid.clone();
        let attempt = self.retry_attempt;
        if attempt == 0 {
            // automatic retry once from the same position
            self.retry_attempt = 1;
            self.load_token += 1;
            self.state = PlayerState::Loading { song_id: song_id.clone() };
            self.loading_since = Some(Instant::now());
            self.pause_on_start = false;
            return vec![
                PlayerEffect::Toast(format!("播放失败，正在自动重试：{message}")),
                PlayerEffect::Load { token: self.load_token, song_id, start_ms: self.position_ms },
            ];
        }
        // second failure: mark failed and skip to the next playable item
        self.failed.insert(uid);
        let mut effects = vec![PlayerEffect::Toast(format!(
            "播放失败（已重试）：{message}，自动跳到下一首"
        ))];
        // For retry bookkeeping, treat this as attempt 0 for the next track.
        self.state = PlayerState::Loading { song_id: song_id.clone() };
        let next = self
            .next_index(true, true)
            .or_else(|| {
                if self.mode == PlayMode::Shuffle {
                    None
                } else {
                    let len = self.queue.len();
                    let cur = self.current.unwrap_or(0);
                    let order: Vec<usize> = ((cur + 1)..len).chain(0..cur).collect();
                    self.first_playable_from(&order, true)
                }
            });
        match next {
            Some(idx) if !self.failed.contains(&self.queue[idx].uid) => {
                effects.extend(self.play_index(idx, 0, true));
                effects
            }
            _ => {
                self.load_token += 1;
                self.state = PlayerState::Error { song_id, message, attempt: 2 };
                self.loading_since = None;
                effects.push(PlayerEffect::Audio(AudioCmd::Stop));
                effects.push(PlayerEffect::Persist);
                effects
            }
        }
    }

    pub fn on_audio_event(&mut self, event: AudioEvent) -> Vec<PlayerEffect> {
        match event {
            AudioEvent::Started { duration_ms } => {
                if matches!(self.state, PlayerState::Loading { .. } | PlayerState::Buffering) {
                    if let Some(d) = duration_ms {
                        if d > 0 {
                            self.duration_ms = d;
                            self.position_ms = self.position_ms.min(d);
                        }
                    }
                    self.loading_since = None;
                    if self.pause_on_start {
                        self.pause_on_start = false;
                        self.state = PlayerState::Paused;
                        vec![PlayerEffect::Audio(AudioCmd::Pause), PlayerEffect::Persist]
                    } else {
                        self.state = PlayerState::Playing;
                        vec![]
                    }
                } else {
                    vec![]
                }
            }
            AudioEvent::Position(ms) => {
                if matches!(self.state, PlayerState::Playing | PlayerState::Paused | PlayerState::Buffering) {
                    if self.duration_ms == 0 || ms <= self.duration_ms + 500 {
                        self.position_ms = if self.duration_ms > 0 { ms.min(self.duration_ms) } else { ms };
                    }
                }
                vec![]
            }
            AudioEvent::Buffering(true) => {
                if self.state == PlayerState::Playing {
                    self.state = PlayerState::Buffering;
                }
                vec![]
            }
            AudioEvent::Buffering(false) => {
                if self.state == PlayerState::Buffering {
                    self.state = PlayerState::Playing;
                }
                vec![]
            }
            AudioEvent::Ended => {
                if self.current.is_none() {
                    return vec![];
                }
                if self.mode == PlayMode::RepeatOne {
                    let uid = self.current_item().map(|q| q.uid.clone()).unwrap_or_default();
                    if !self.failed.contains(&uid) {
                        if let Some(i) = self.current {
                            return self.play_index(i, 0, true);
                        }
                    }
                }
                match self.next_index(false, true) {
                    Some(i) => self.play_index(i, 0, true),
                    None => self.stop_effects(true),
                }
            }
            AudioEvent::Error(message) => self.handle_error(message),
            AudioEvent::Spectrum(_) => vec![],
        }
    }

    pub fn on_stream_failed(&mut self, token: u64, message: String) -> Vec<PlayerEffect> {
        if token != self.load_token {
            return vec![];
        }
        self.handle_error(message)
    }

    /// A restricted / unplayable track is skipped immediately: no retry is
    /// useful when the provider says there is no licence.
    pub fn on_stream_restricted(&mut self, token: u64, message: String) -> Vec<PlayerEffect> {
        if token != self.load_token {
            return vec![];
        }
        let Some(i) = self.current else {
            return vec![];
        };
        let song_id = self.queue[i].song_id.clone();
        let uid = self.queue[i].uid.clone();
        self.failed.insert(uid);
        let title = self.durations.get(&song_id).copied().unwrap_or(0);
        let _ = title;
        let mut effects = vec![PlayerEffect::Toast(format!("不可播放：{message}，已跳过"))];
        self.state = PlayerState::Loading { song_id: song_id.clone() };
        self.retry_attempt = 0;
        let next = self.next_index(true, true).or_else(|| {
            let len = self.queue.len();
            let cur = self.current.unwrap_or(0);
            let order: Vec<usize> = ((cur + 1)..len).chain(0..cur).collect();
            self.first_playable_from(&order, true)
        });
        match next {
            Some(idx) if !self.failed.contains(&self.queue[idx].uid) => {
                effects.extend(self.play_index(idx, 0, true));
                effects
            }
            _ => {
                self.load_token += 1;
                self.state = PlayerState::Error { song_id, message, attempt: 2 };
                self.loading_since = None;
                effects.push(PlayerEffect::Audio(AudioCmd::Stop));
                effects.push(PlayerEffect::Persist);
                effects
            }
        }
    }

    pub fn on_tick(&mut self) -> Vec<PlayerEffect> {
        if let PlayerState::Loading { .. } = &self.state {
            if let Some(since) = self.loading_since {
                if since.elapsed() > Duration::from_secs(15) {
                    return self.handle_error("加载超时".into());
                }
            }
        }
        vec![]
    }
}
