//! Offline download worker (P1): local copy for Mock / already-cached sources
//! and ranged HTTP download for remote stream URLs. Supports cancellation and
//! resume from a `.part` file. Progress events are throttled to ~20/s.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Progress { task_id: String, bytes_done: u64, bytes_total: Option<u64> },
    Finished { task_id: String, path: String, bytes: u64 },
    Failed { task_id: String, error: String },
}

pub fn part_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", dest.display()))
}

/// Download `source` (local path or http/https URL) into `dest`. The progress
/// callback is invoked from the calling thread. On cancellation the `.part`
/// file is kept for a later resume; no Finished event is emitted.
pub fn run_download(
    task_id: &str,
    source: &str,
    dest: &Path,
    stop: Arc<AtomicBool>,
    on_event: impl FnMut(DownloadEvent),
) {
    run_download_with_finalize(task_id, source, dest, stop, |_| Ok(()), on_event);
}

/// Like [`run_download`], but runs `finalize` on the finished file before
/// emitting `Finished` (used to embed tags/cover/lyrics). Finalize errors are
/// logged and do not discard the successfully downloaded audio.
pub fn run_download_with_finalize(
    task_id: &str,
    source: &str,
    dest: &Path,
    stop: Arc<AtomicBool>,
    finalize: impl FnOnce(&Path) -> Result<(), String>,
    mut on_event: impl FnMut(DownloadEvent),
) {
    let report_err = |on_event: &mut dyn FnMut(DownloadEvent), msg: String| {
        on_event(DownloadEvent::Failed { task_id: task_id.to_string(), error: msg });
    };
    if let Some(parent) = dest.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            report_err(&mut on_event, format!("创建下载目录失败: {e}"));
            return;
        }
    }
    let part = part_path(dest);
    let result = if source.starts_with("http://") || source.starts_with("https://") {
        download_http(task_id, source, &part, &stop, &mut on_event)
    } else {
        download_local(task_id, source, &part, &stop, &mut on_event)
    };
    match result {
        Ok(true) => {
            let raw_bytes = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if let Err(e) = fs::rename(&part, dest) {
                report_err(&mut on_event, format!("保存下载文件失败: {e}"));
                return;
            }
            if let Err(e) = finalize(dest) {
                tracing::warn!("post-download metadata failed for {task_id}: {e}");
            }
            let bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(raw_bytes);
            on_event(DownloadEvent::Finished { task_id: task_id.to_string(), path: dest.to_string_lossy().into_owned(), bytes });
        }
        Ok(false) => { /* cancelled: keep .part for resume, emit nothing */ }
        Err(e) => report_err(&mut on_event, e),
    }
}

fn download_local(
    task_id: &str,
    source: &str,
    part: &Path,
    stop: &AtomicBool,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<bool, String> {
    let mut input = File::open(source).map_err(|e| format!("打开音源失败（{source}）: {e}"))?;
    let total = input.metadata().map(|m| m.len()).ok();
    let existing = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if let Some(t) = total {
        if existing >= t && t > 0 {
            // already fully downloaded into .part
            on_event(DownloadEvent::Progress { task_id: task_id.into(), bytes_done: t, bytes_total: Some(t) });
            return Ok(true);
        }
    }
    if existing > 0 {
        input.seek(SeekFrom::Start(existing)).map_err(|e| format!("断点定位失败: {e}"))?;
    }
    let mut out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(part)
        .map_err(|e| format!("打开临时文件失败: {e}"))?;
    let mut done = existing;
    let mut buf = [0u8; 16 * 1024];
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = out.flush();
            return Ok(false);
        }
        let n = input.read(&mut buf).map_err(|e| format!("读取音源失败: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| format!("写入下载文件失败: {e}"))?;
        done += n as u64;
        if last_emit.elapsed() >= Duration::from_millis(45) || Some(done) == total {
            let _ = out.flush();
            on_event(DownloadEvent::Progress { task_id: task_id.into(), bytes_done: done, bytes_total: total });
            last_emit = Instant::now();
            // small delay so progress is visible and cancellation can interleave
            std::thread::sleep(Duration::from_millis(18));
        }
    }
    let _ = out.flush();
    on_event(DownloadEvent::Progress { task_id: task_id.into(), bytes_done: done, bytes_total: total });
    Ok(true)
}

fn download_http(
    task_id: &str,
    source: &str,
    part: &Path,
    stop: &AtomicBool,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<bool, String> {
    let existing = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
    let mut req = agent.get(source);
    if existing > 0 {
        req = req.set("Range", &format!("bytes={existing}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => return Err(format!("下载请求失败: HTTP {code}")),
        Err(e) => return Err(format!("网络错误: {e}")),
    };
    let status = resp.status();
    let content_len: Option<u64> = resp.header("Content-Length").and_then(|v| v.parse().ok());
    let (mut out, mut done, total) = if status == 206 && existing > 0 {
        let out = OpenOptions::new().append(true).open(part).map_err(|e| format!("打开临时文件失败: {e}"))?;
        (out, existing, content_len.map(|c| c + existing))
    } else {
        // server ignored Range or fresh download: start over
        let out = File::create(part).map_err(|e| format!("创建临时文件失败: {e}"))?;
        (out, 0u64, content_len)
    };
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 32 * 1024];
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = out.flush();
            return Ok(false);
        }
        let n = reader.read(&mut buf).map_err(|e| format!("读取下载流失败: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| format!("写入下载文件失败: {e}"))?;
        done += n as u64;
        if last_emit.elapsed() >= Duration::from_millis(50) {
            let _ = out.flush();
            on_event(DownloadEvent::Progress { task_id: task_id.into(), bytes_done: done, bytes_total: total });
            last_emit = Instant::now();
        }
    }
    let _ = out.flush();
    on_event(DownloadEvent::Progress { task_id: task_id.into(), bytes_done: done, bytes_total: total });
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn local_download_copies_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.ogg");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &data).unwrap();
        let dest = dir.path().join("out/dst.ogg");
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev2 = events.clone();
        run_download("t1", src.to_str().unwrap(), &dest, Arc::new(AtomicBool::new(false)), move |ev| {
            ev2.lock().unwrap().push(ev);
        });
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert!(!part_path(&dest).exists());
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(e, DownloadEvent::Progress { bytes_done, bytes_total: Some(200_000), .. } if *bytes_done == 200_000)));
        assert!(evs.iter().any(|e| matches!(e, DownloadEvent::Finished { bytes: 200_000, .. })));
        let mut prev = 0u64;
        for e in evs.iter() {
            if let DownloadEvent::Progress { bytes_done, .. } = e {
                assert!(*bytes_done >= prev);
                prev = *bytes_done;
            }
        }
    }

    #[test]
    fn local_download_resumes_from_existing_part() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.ogg");
        let data: Vec<u8> = (0..150_000u32).map(|i| (i % 239) as u8).collect();
        fs::write(&src, &data).unwrap();
        let dest = dir.path().join("dst.ogg");
        fs::write(part_path(&dest), &data[..60_000]).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev2 = events.clone();
        run_download("t2", src.to_str().unwrap(), &dest, Arc::new(AtomicBool::new(false)), move |ev| {
            ev2.lock().unwrap().push(ev);
        });
        assert_eq!(fs::read(&dest).unwrap(), data);
        let evs = events.lock().unwrap();
        // first reported progress continues from the resumed offset, not from 0
        if let Some(DownloadEvent::Progress { bytes_done, .. }) = evs.iter().find(|e| matches!(e, DownloadEvent::Progress { .. })) {
            assert!(*bytes_done >= 60_000);
        } else {
            panic!("no progress events");
        }
    }

    #[test]
    fn cancelled_download_keeps_part_and_emits_no_finished() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.ogg");
        fs::write(&src, vec![7u8; 200_000]).unwrap();
        let dest = dir.path().join("dst.ogg");
        let stop = Arc::new(AtomicBool::new(true));
        let mut events = Vec::new();
        run_download("t3", src.to_str().unwrap(), &dest, stop, |ev| events.push(ev));
        assert!(!dest.exists());
        assert!(!events.iter().any(|e| matches!(e, DownloadEvent::Finished { .. })));
    }

    #[test]
    fn missing_source_reports_failure() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("dst.ogg");
        let mut events = Vec::new();
        run_download("t4", "/definitely/not/here.ogg", &dest, Arc::new(AtomicBool::new(false)), |ev| events.push(ev));
        assert!(matches!(events.first(), Some(DownloadEvent::Failed { .. })));
        assert!(!dest.exists());
    }
}
