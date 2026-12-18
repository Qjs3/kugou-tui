//! mpv backend over JSON IPC (Unix domain socket on Linux).

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::{AudioBackend, AudioEvent};
use crate::viz::FfmpegTap;

pub struct MpvBackend {
    child: Child,
    stream: UnixStream,
    socket_path: PathBuf,
    read_buf: Vec<u8>,
    next_req: i64,
    pending_events: Vec<AudioEvent>,
    load_req: Option<i64>,
    volume: u8,
    muted: bool,
    speed: f32,
    loaded: bool,
    paused: bool,
    source: Option<String>,
    last_pos_ms: u64,
    tap: Option<FfmpegTap>,
    ffmpeg_bin: String,
}

impl MpvBackend {
    /// Use environment overrides (`KGM_MPV_BIN` / `KGM_MPV_AO` /
    /// `KGM_MPV_EXTRA_ARGS` / `KGM_FFMPEG_BIN`) or defaults.
    pub fn new() -> Result<Self, String> {
        let cfg = crate::config::AudioConfig::default();
        Self::new_with_options(&cfg.mpv_bin_path(), &cfg.mpv_ao_value(), &cfg.mpv_extra_args_value(), &cfg.ffmpeg_bin_path())
    }

    /// Explicit tool configuration (resolved from TUI/config with env fallback).
    pub fn new_with_options(mpv: &str, ao: &str, extra: &str, ffmpeg_bin: &str) -> Result<Self, String> {
        let mpv = mpv.to_string();
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let socket_path = std::env::temp_dir().join(format!("kgm-mpv-{}-{}.sock", std::process::id(), stamp));
        let mut cmd = Command::new(&mpv);
        cmd.arg("--no-video")
            .arg("--idle=yes")
            .arg("--really-quiet")
            .arg("--no-terminal")
            .arg(format!("--input-ipc-server={}", socket_path.display()))
            .arg("--no-input-default-bindings")
            .arg("--msg-level=all=error")
            // Remote (Kugou CDN) URLs may check the HTTP User-Agent.
            .arg("--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if !ao.trim().is_empty() {
            cmd.arg(format!("--ao={}", ao.trim()));
        }
        for a in extra.split_whitespace() {
            cmd.arg(a);
        }
        let child = cmd.spawn().map_err(|e| format!("无法启动 mpv（{mpv}）: {e}"))?;

        // Wait for the IPC socket to appear, then connect.
        let deadline = Instant::now() + Duration::from_millis(3000);
        let stream = loop {
            match UnixStream::connect(&socket_path) {
                Ok(s) => break s,
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(40)),
                Err(e) => {
                    let mut child = child;
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = fs::remove_file(&socket_path);
                    return Err(format!("连接 mpv IPC 失败: {e}"));
                }
            }
        };
        stream.set_nonblocking(true).map_err(|e| format!("设置 mpv IPC 非阻塞失败: {e}"))?;

        let mut backend = Self {
            child,
            stream,
            socket_path,
            read_buf: Vec::new(),
            next_req: 1,
            pending_events: Vec::new(),
            load_req: None,
            volume: 70,
            muted: false,
            speed: 1.0,
            loaded: false,
            paused: false,
            source: None,
            last_pos_ms: 0,
            tap: None,
            ffmpeg_bin: ffmpeg_bin.to_string(),
        };
        for prop in [("time-pos", 1), ("duration", 2), ("paused-for-cache", 3)] {
            backend.send(&json!({"command": ["observe_property", prop.1, prop.0]}))?;
        }
        Ok(backend)
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        line.push(b'\n');
        self.stream.write_all(&line).map_err(|e| format!("写入 mpv IPC 失败: {e}"))?;
        let _ = self.stream.flush();
        Ok(())
    }

    fn request(&mut self, command: Value) -> Result<i64, String> {
        let id = self.next_req;
        self.next_req += 1;
        self.send(&json!({"command": command, "request_id": id}))?;
        Ok(id)
    }

    fn read_available(&mut self) {
        let mut chunk = [0u8; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => self.read_buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }
}

impl MpvBackend {
    /// (Re)start the ffmpeg PCM tap at `start_ms`, preserving the paused state.
    fn restart_tap(&mut self, start_ms: u64) {
        self.tap = None; // dropping kills the previous ffmpeg process
        let Some(source) = self.source.clone() else { return };
        let mut tap = FfmpegTap::spawn_with_bin(&source, start_ms, self.speed, &self.ffmpeg_bin);
        if self.paused {
            if let Some(t) = tap.as_mut() {
                t.pause();
            }
        }
        self.tap = tap;
    }
}

impl AudioBackend for MpvBackend {
    fn load(&mut self, source: &str, start_ms: u64, duration_hint: Option<u64>) -> Result<(), String> {
        self.source = Some(source.to_string());
        self.paused = false;
        self.last_pos_ms = start_ms;
        self.restart_tap(start_ms);
        let opts = format!("start={:.3}", start_ms as f64 / 1000.0);
        // mpv IPC signature: loadfile <url> <flags> <index> <options>
        let req = self.request(json!(["loadfile", source, "replace", "0", opts]))?;
        self.load_req = Some(req);
        self.loaded = true;
        self.pending_events.push(AudioEvent::Started { duration_ms: duration_hint });
        let _ = self.send(&json!({"command": ["set_property", "pause", false]}));
        let _ = self.send(&json!({"command": ["set_property", "speed", self.speed]}));
        let _ = self.send(&json!({"command": ["set_property", "volume", if self.muted { 0.0 } else { self.volume as f64 }]}));
        Ok(())
    }

    fn play(&mut self) -> Result<(), String> {
        self.paused = false;
        if let Some(t) = self.tap.as_mut() {
            t.resume();
        }
        self.send(&json!({"command": ["set_property", "pause", false]}))
    }

    fn pause(&mut self) -> Result<(), String> {
        self.paused = true;
        if let Some(t) = self.tap.as_mut() {
            t.pause();
        }
        self.send(&json!({"command": ["set_property", "pause", true]}))
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), String> {
        self.last_pos_ms = pos_ms;
        self.restart_tap(pos_ms);
        self.send(&json!({"command": ["seek", pos_ms as f64 / 1000.0, "absolute"]}))
    }

    fn set_volume(&mut self, volume: u8, muted: bool) -> Result<(), String> {
        self.volume = volume.min(100);
        self.muted = muted;
        let v = if muted { 0.0 } else { self.volume as f64 };
        self.send(&json!({"command": ["set_property", "volume", v]}))
    }

    fn set_speed(&mut self, speed: f32) -> Result<(), String> {
        let new_speed = speed.clamp(0.25, 4.0);
        let changed = (new_speed - self.speed).abs() > 0.01;
        self.speed = new_speed;
        if changed && self.loaded {
            let pos = self.last_pos_ms;
            self.restart_tap(pos);
        }
        self.send(&json!({"command": ["set_property", "speed", self.speed]}))
    }

    fn stop(&mut self) -> Result<(), String> {
        self.loaded = false;
        self.paused = false;
        self.tap = None;
        self.source = None;
        self.send(&json!({"command": ["stop"]}))
    }

    fn poll(&mut self) -> Vec<AudioEvent> {
        self.read_available();
        let mut events = std::mem::take(&mut self.pending_events);
        // Split complete lines out of the buffer.
        let mut lines: Vec<Vec<u8>> = Vec::new();
        let mut start = 0usize;
        for (i, b) in self.read_buf.iter().enumerate() {
            if *b == b'\n' {
                lines.push(self.read_buf[start..i].to_vec());
                start = i + 1;
            }
        }
        if start > 0 {
            self.read_buf.drain(..start);
        }
        for line in lines {
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if let Some(ev) = v.get("event").and_then(Value::as_str) {
                match ev {
                    "property-change" => {
                        let name = v.get("name").and_then(Value::as_str).unwrap_or("");
                        let data = v.get("data");
                        match name {
                            "time-pos" => {
                                if let Some(sec) = data.and_then(Value::as_f64) {
                                    if sec >= 0.0 {
                                        self.last_pos_ms = (sec * 1000.0) as u64;
                                        events.push(AudioEvent::Position(self.last_pos_ms));
                                    }
                                }
                            }
                            "duration" => {
                                if let Some(sec) = data.and_then(Value::as_f64) {
                                    // duration is also tracked by the player from the hint
                                    let _ = sec;
                                }
                            }
                            "paused-for-cache" => {
                                if let Some(b) = data.and_then(Value::as_bool) {
                                    events.push(AudioEvent::Buffering(b));
                                }
                            }
                            _ => {}
                        }
                    }
                    "end-file" => {
                        let reason = v.get("reason").and_then(Value::as_str).unwrap_or("");
                        if self.loaded && reason == "eof" {
                            self.loaded = false;
                            events.push(AudioEvent::Ended);
                        } else if self.loaded && (reason == "error" || reason == "redirect") {
                            self.loaded = false;
                            let msg = v
                                .get("file_error")
                                .and_then(Value::as_str)
                                .unwrap_or("mpv 文件播放失败")
                                .to_string();
                            events.push(AudioEvent::Error(msg));
                        }
                    }
                    "shutdown" => {
                        if self.loaded {
                            self.loaded = false;
                            events.push(AudioEvent::Error("mpv 意外退出".into()));
                        }
                    }
                    _ => {}
                }
            } else if let Some(err) = v.get("error").and_then(Value::as_str) {
                if err != "success" {
                    if let Some(req) = v.get("request_id").and_then(Value::as_i64) {
                        if Some(req) == self.load_req {
                            self.load_req = None;
                            self.loaded = false;
                            events.push(AudioEvent::Error(format!("mpv 加载失败: {err}")));
                        }
                    }
                }
            }
        }
        events
    }
    fn spectrum(&mut self) -> Option<Vec<f32>> {
        self.tap.as_ref().and_then(|t| t.latest())
    }
}

impl Drop for MpvBackend {
    fn drop(&mut self) {
        let _ = self.send(&json!({"command": ["quit"]}));
        std::thread::sleep(Duration::from_millis(30));
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket_path);
    }
}
