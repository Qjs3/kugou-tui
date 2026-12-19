//! MPRIS 2 D-Bus media controls (`org.mpris.MediaPlayer2.kgm`).
//!
//! The TUI remains the single owner of playback state.  External MPRIS calls
//! are translated into [`Msg::Mpris`] messages and delivered to the app's main
//! event loop, while an [`MprisSnapshot`] is published back to D-Bus so desktop
//! shells, media keys and `playerctl` can read and control playback.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use zbus::blocking::connection::Builder as ConnectionBuilder;
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::app::{MprisCommand, Msg};

pub const MPRIS_BUS_NAME: &str = "org.mpris.MediaPlayer2.kgm";
pub const MPRIS_OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
pub const MPRIS_ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
pub const MPRIS_PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
pub const MPRIS_NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// Everything the MPRIS/Tray integrations need to know about playback.
/// Published by the app every loop iteration; never mutated by the D-Bus side.
#[derive(Debug, Clone, PartialEq)]
pub struct MprisSnapshot {
    pub track_id: String,
    pub has_track: bool,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub art_url: Option<String>,
    pub duration_ms: u64,
    pub position_ms: u64,
    /// 0.0 ..= 1.0
    pub volume: f64,
    /// "Playing" | "Paused" | "Stopped"
    pub playback_status: String,
    /// "None" | "Track" | "Playlist"
    pub loop_status: String,
    pub shuffle: bool,
    pub rate: f64,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_seek: bool,
    /// True while audio is intended to be playing (used by the tray menu label).
    pub playing: bool,
}

impl Default for MprisSnapshot {
    fn default() -> Self {
        Self {
            track_id: MPRIS_NO_TRACK.to_string(),
            has_track: false,
            title: String::new(),
            artists: Vec::new(),
            album: String::new(),
            art_url: None,
            duration_ms: 0,
            position_ms: 0,
            volume: 0.7,
            playback_status: "Stopped".into(),
            loop_status: "Playlist".into(),
            shuffle: false,
            rate: 1.0,
            can_go_next: false,
            can_go_previous: false,
            can_seek: false,
            playing: false,
        }
    }
}

impl MprisSnapshot {
    pub fn metadata_map(&self) -> HashMap<String, OwnedValue> {
        let mut metadata: HashMap<String, OwnedValue> = HashMap::new();
        let track_id = if self.track_id.starts_with('/') {
            self.track_id.as_str()
        } else {
            MPRIS_NO_TRACK
        };
        metadata.insert("mpris:trackid".into(), owned_object_path(track_id));
        if let Some(url) = &self.art_url {
            metadata.insert("mpris:artUrl".into(), ov_str(url.clone()));
        }
        if !self.has_track {
            return metadata;
        }
        metadata.insert("mpris:length".into(), OwnedValue::from((self.duration_ms * 1000) as i64));
        metadata.insert("xesam:title".into(), ov_str(self.title.clone()));
        // xs:type="a{sv}" with an array of strings (`as` inside the variant).
        metadata.insert("xesam:artist".into(), owned_string_array(&self.artists));
        metadata.insert("xesam:album".into(), ov_str(self.album.clone()));
        metadata
    }
}

fn ov_str(value: impl Into<String>) -> OwnedValue {
    OwnedValue::try_from(Value::from(value.into())).expect("owned string value")
}

fn owned_object_path(path: &str) -> OwnedValue {
    let op = ObjectPath::try_from(path)
        .or_else(|_| ObjectPath::try_from(MPRIS_NO_TRACK))
        .expect("valid MPRIS object path");
    OwnedValue::try_from(Value::from(op)).expect("owned object path value")
}

fn owned_string_array(values: &[String]) -> OwnedValue {
    let list: Vec<String> = values.to_vec();
    OwnedValue::try_from(Value::from(list)).expect("owned string array value")
}

#[derive(Clone)]
struct Shared {
    state: Arc<RwLock<MprisSnapshot>>,
    tx: Sender<Msg>,
}

impl Shared {
    fn snapshot(&self) -> MprisSnapshot {
        self.state.read().map(|s| s.clone()).unwrap_or_default()
    }

    fn send(&self, cmd: MprisCommand) {
        let _ = self.tx.send(Msg::Mpris(cmd));
    }
}

#[derive(Clone)]
struct MprisRoot {
    shared: Shared,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MprisRoot {
    fn raise(&self) {
        self.shared.send(MprisCommand::Raise);
    }

    fn quit(&self) {
        self.shared.send(MprisCommand::Quit);
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> String {
        "kgm".into()
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "kgm".into()
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn can_set_fullscreen(&self) -> bool {
        false
    }
}

#[derive(Clone)]
struct MprisPlayer {
    shared: Shared,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MprisPlayer {
    fn next(&self) {
        self.shared.send(MprisCommand::Next);
    }

    fn previous(&self) {
        self.shared.send(MprisCommand::Previous);
    }

    fn pause(&self) {
        self.shared.send(MprisCommand::Pause);
    }

    fn play_pause(&self) {
        self.shared.send(MprisCommand::PlayPause);
    }

    fn stop(&self) {
        self.shared.send(MprisCommand::Stop);
    }

    fn play(&self) {
        self.shared.send(MprisCommand::Play);
    }

    fn seek(&self, offset: i64) {
        self.shared.send(MprisCommand::Seek(offset));
    }

    fn set_position(&self, track_id: zbus::zvariant::OwnedObjectPath, position: i64) {
        // Track id comparison is done in the app against its current track.
        let path = track_id.to_string();
        self.shared.send(MprisCommand::SetPosition(path, position));
    }

    fn open_uri(&self, _uri: &str) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported("OpenUri is not supported".into()))
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.shared.snapshot().playback_status
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        self.shared.snapshot().loop_status
    }

    #[zbus(property)]
    fn set_loop_status(&self, value: String) -> zbus::fdo::Result<()> {
        match value.as_str() {
            "None" | "Track" | "Playlist" => {
                self.shared.send(MprisCommand::SetLoopStatus(value));
                Ok(())
            }
            _ => Err(zbus::fdo::Error::InvalidArgs(format!("invalid LoopStatus: {value}"))),
        }
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.shared.snapshot().rate
    }

    #[zbus(property)]
    fn set_rate(&self, value: f64) -> zbus::fdo::Result<()> {
        if !value.is_finite() || value <= 0.0 {
            return Err(zbus::fdo::Error::InvalidArgs("Rate must be positive".into()));
        }
        self.shared.send(MprisCommand::SetRate(value));
        Ok(())
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.shared.snapshot().shuffle
    }

    #[zbus(property)]
    fn set_shuffle(&self, value: bool) {
        self.shared.send(MprisCommand::SetShuffle(value));
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.shared.snapshot().metadata_map()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.shared.snapshot().volume
    }

    #[zbus(property)]
    fn set_volume(&self, value: f64) {
        if value.is_finite() {
            self.shared.send(MprisCommand::SetVolume(value.clamp(0.0, 1.0)));
        }
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        (self.shared.snapshot().position_ms * 1000) as i64
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.5
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        2.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.shared.snapshot().can_go_next
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.shared.snapshot().can_go_previous
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.shared.snapshot().can_seek
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

/// Handle to a running MPRIS D-Bus service thread.
pub struct MprisService {
    state: Arc<RwLock<MprisSnapshot>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl MprisService {
    pub fn start(tx: Sender<Msg>, initial: MprisSnapshot) -> Self {
        Self::start_with_bus_name(tx, initial, MPRIS_BUS_NAME)
    }

    fn start_with_bus_name(tx: Sender<Msg>, initial: MprisSnapshot, bus_name: &str) -> Self {
        let state = Arc::new(RwLock::new(initial));
        let stop = Arc::new(AtomicBool::new(false));
        let state_thread = state.clone();
        let stop_thread = stop.clone();
        let bus_name = bus_name.to_string();
        let join = thread::Builder::new()
            .name("kgm-mpris".into())
            .spawn(move || {
                let shared = Shared { state: state_thread.clone(), tx };
                let root = MprisRoot { shared: shared.clone() };
                let player = MprisPlayer { shared };
                let result = (|| -> zbus::Result<()> {
                    let conn = ConnectionBuilder::session()?
                        .serve_at(MPRIS_OBJECT_PATH, root)?
                        .serve_at(MPRIS_OBJECT_PATH, player)?
                        .name(bus_name.as_str())?
                        .build()?;
                    tracing::info!(bus = %bus_name, "MPRIS service started");
                    let mut last = state_thread.read().map(|s| s.clone()).unwrap_or_default();
                    loop {
                        if stop_thread.load(Ordering::Relaxed) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(60));
                        let current = state_thread.read().map(|s| s.clone()).unwrap_or_default();
                        let changed = changed_properties(&last, &current);
                        if !changed.is_empty() {
                            emit_properties_changed(&conn, changed);
                        }
                        last = current;
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    tracing::warn!("MPRIS service unavailable: {e}");
                }
            })
            .ok();
        Self { state, stop, join }
    }

    pub fn update(&self, snapshot: &MprisSnapshot) {
        if let Ok(mut guard) = self.state.write() {
            *guard = snapshot.clone();
        }
    }

    pub fn shutdown(self) {
        drop(self);
    }
}

impl Drop for MprisService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn emit_properties_changed(conn: &Connection, changed: HashMap<String, OwnedValue>) {
    let invalidated: Vec<String> = Vec::new();
    let body = (MPRIS_PLAYER_INTERFACE, changed, invalidated);
    if let Err(e) = conn.emit_signal(
        None::<&str>,
        MPRIS_OBJECT_PATH,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        &body,
    ) {
        tracing::debug!("MPRIS PropertiesChanged failed: {e}");
    }
}

/// Build the subset of Player properties that changed between two snapshots
/// (everything except `Position`, which is intentionally not signalled).
fn changed_properties(old: &MprisSnapshot, new: &MprisSnapshot) -> HashMap<String, OwnedValue> {
    let mut changed: HashMap<String, OwnedValue> = HashMap::new();
    if old.playback_status != new.playback_status {
        changed.insert("PlaybackStatus".into(), ov_str(new.playback_status.clone()));
    }
    if old.loop_status != new.loop_status {
        changed.insert("LoopStatus".into(), ov_str(new.loop_status.clone()));
    }
    if old.shuffle != new.shuffle {
        changed.insert("Shuffle".into(), OwnedValue::from(new.shuffle));
    }
    if (old.volume - new.volume).abs() > 1e-9 {
        changed.insert("Volume".into(), OwnedValue::from(new.volume));
    }
    if (old.rate - new.rate).abs() > 1e-9 {
        changed.insert("Rate".into(), OwnedValue::from(new.rate));
    }
    if old.can_go_next != new.can_go_next {
        changed.insert("CanGoNext".into(), OwnedValue::from(new.can_go_next));
    }
    if old.can_go_previous != new.can_go_previous {
        changed.insert("CanGoPrevious".into(), OwnedValue::from(new.can_go_previous));
    }
    if old.can_seek != new.can_seek {
        changed.insert("CanSeek".into(), OwnedValue::from(new.can_seek));
    }
    let metadata_changed = old.track_id != new.track_id
        || old.has_track != new.has_track
        || old.title != new.title
        || old.artists != new.artists
        || old.album != new.album
        || old.art_url != new.art_url
        || old.duration_ms != new.duration_ms;
    if metadata_changed {
        changed.insert("Metadata".into(), OwnedValue::from(new.metadata_map()));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn sample() -> MprisSnapshot {
        MprisSnapshot {
            track_id: "/org/kgm/track/s01".into(),
            has_track: true,
            title: "夜航船".into(),
            artists: vec!["陈默".into(), "林深".into()],
            album: "夜航".into(),
            art_url: Some("file:///tmp/cover.png".into()),
            duration_ms: 30_000,
            position_ms: 12_000,
            volume: 0.7,
            playback_status: "Playing".into(),
            loop_status: "Playlist".into(),
            shuffle: false,
            rate: 1.0,
            can_go_next: true,
            can_go_previous: true,
            can_seek: true,
            playing: true,
        }
    }

    #[test]
    fn metadata_map_has_required_mpris_fields() {
        let map = sample().metadata_map();
        assert!(map.contains_key("mpris:trackid"));
        assert_eq!(i64::try_from(map["mpris:length"].try_clone().unwrap()).unwrap(), 30_000_000);
        assert_eq!(String::try_from(map["xesam:title"].try_clone().unwrap()).unwrap(), "夜航船");
        assert_eq!(String::try_from(map["xesam:album"].try_clone().unwrap()).unwrap(), "夜航");
        assert_eq!(
            String::try_from(map["mpris:artUrl"].try_clone().unwrap()).unwrap(),
            "file:///tmp/cover.png"
        );
        // artist is an array: serialize/deserialize round-trip via Value.
        let artist_val: Value<'_> = map["xesam:artist"].try_clone().unwrap().into();
        let arr = match artist_val {
            Value::Array(a) => a,
            other => panic!("expected array, got {other:?}"),
        };
        let artists: Vec<String> = arr.try_into().unwrap();
        assert_eq!(artists, vec!["陈默".to_string(), "林深".to_string()]);

        let empty = MprisSnapshot::default().metadata_map();
        assert!(empty.contains_key("mpris:trackid"));
        assert!(!empty.contains_key("xesam:title"));
    }

    #[test]
    fn changed_properties_tracks_playback_and_metadata() {
        let old = sample();
        let mut new = sample();
        new.position_ms = 20_000; // Position alone must not emit PropertiesChanged.
        assert!(changed_properties(&old, &new).is_empty());

        new.playback_status = "Paused".into();
        new.playing = false;
        new.volume = 0.25;
        new.title = "下一首".into();
        let changed = changed_properties(&old, &new);
        assert!(changed.contains_key("PlaybackStatus"));
        assert!(changed.contains_key("Volume"));
        assert!(changed.contains_key("Metadata"));
        assert!(!changed.contains_key("LoopStatus"));
        assert!(!changed.contains_key("Rate"));
    }

    #[test]
    fn mpris_service_exposes_properties_and_forwards_commands() {
        // Skip cleanly on systems without a session D-Bus (e.g. CI containers).
        if Connection::session().is_err() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let bus_name = format!("org.mpris.MediaPlayer2.kgm_test_{}", std::process::id());
        let service = MprisService::start_with_bus_name(tx, sample(), &bus_name);
        let conn = Connection::session().unwrap();

        // Wait for the service thread to acquire its bus name.
        let mut ready = false;
        for _ in 0..50 {
            thread::sleep(Duration::from_millis(40));
            let reply = conn.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &(bus_name.as_str(),),
            );
            if let Ok(reply) = reply {
                if let Ok(owned) = reply.body().deserialize::<bool>() {
                    if owned {
                        ready = true;
                        break;
                    }
                }
            }
        }
        assert!(ready, "MPRIS test service did not appear on session bus");

        // Properties.Get -> PlaybackStatus
        let reply = conn
            .call_method(
                Some(bus_name.as_str()),
                MPRIS_OBJECT_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(MPRIS_PLAYER_INTERFACE, "PlaybackStatus"),
            )
            .unwrap();
        let val: OwnedValue = reply.body().deserialize().unwrap();
        assert_eq!(String::try_from(val).unwrap(), "Playing");

        // Metadata property contains title + length.
        let reply = conn
            .call_method(
                Some(bus_name.as_str()),
                MPRIS_OBJECT_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(MPRIS_PLAYER_INTERFACE, "Metadata"),
            )
            .unwrap();
        let val: OwnedValue = reply.body().deserialize().unwrap();
        let map: HashMap<String, OwnedValue> = val.try_into().unwrap();
        assert_eq!(String::try_from(map["xesam:title"].try_clone().unwrap()).unwrap(), "夜航船");

        // Player.PlayPause -> command on channel.
        conn.call_method(
            Some(bus_name.as_str()),
            MPRIS_OBJECT_PATH,
            Some(MPRIS_PLAYER_INTERFACE),
            "PlayPause",
            &(),
        )
        .unwrap();
        let msg = rx.recv_timeout(Duration::from_secs(2)).expect("MPRIS command message");
        assert!(matches!(msg, Msg::Mpris(MprisCommand::PlayPause)));

        // Root.Raise -> Msg::Mpris(Raise)
        conn.call_method(
            Some(bus_name.as_str()),
            MPRIS_OBJECT_PATH,
            Some(MPRIS_ROOT_INTERFACE),
            "Raise",
            &(),
        )
        .unwrap();
        let msg = rx.recv_timeout(Duration::from_secs(2)).expect("MPRIS raise message");
        assert!(matches!(msg, Msg::Mpris(MprisCommand::Raise)));

        // Property set -> command on channel.
        conn.call_method(
            Some(bus_name.as_str()),
            MPRIS_OBJECT_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(
                MPRIS_PLAYER_INTERFACE,
                "Volume",
                Value::from(0.42_f64),
            ),
        )
        .unwrap();
        let msg = rx.recv_timeout(Duration::from_secs(2)).expect("MPRIS volume message");
        match msg {
            Msg::Mpris(MprisCommand::SetVolume(v)) => assert!((v - 0.42).abs() < 1e-9),
            other => panic!("unexpected MPRIS message: {other:?}"),
        }

        service.shutdown();
    }
}
