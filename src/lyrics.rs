//! LRC parsing and lyric timeline helpers.
//!
//! Supported syntax:
//! - `[mm:ss.xx]` / `[mm:ss.xxx]` / `[mm:ss]`, several timestamps per line
//! - `[ti:] [ar:] [al:] [by:] [offset:ms]` metadata
//! - enhanced word timing: `<mm:ss.xx>word`
//! - bilingual lyrics: a second LRC (translation) merged by start timestamp

use crate::domain::RawLyrics;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub translation: Option<String>,
    pub words: Vec<LyricWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LyricDoc {
    pub lines: Vec<LyricLine>,
    pub instrumental: bool,
    pub has_translation: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LyricError {
    Parse(String),
}

impl std::fmt::Display for LyricError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LyricError::Parse(m) => write!(f, "歌词解析失败：{m}"),
        }
    }
}

impl LyricDoc {
    /// Index of the line active at `pos_ms`, with a user calibration offset.
    /// `offset_ms > 0` delays the lyrics (current position is reduced before lookup).
    pub fn active_index(&self, pos_ms: u64, offset_ms: i64) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let effective = pos_ms as i64 - offset_ms;
        if effective < 0 {
            return None;
        }
        let effective = effective as u64;
        // last line whose start <= effective
        let mut lo = 0usize;
        let mut hi = self.lines.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.lines[mid].start_ms <= effective {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 {
            None
        } else {
            Some(lo - 1)
        }
    }
}

#[derive(Debug, Clone)]
struct ParsedLine {
    start_ms: u64,
    text: String,
    words: Vec<LyricWord>,
}

#[derive(Debug, Default)]
struct ParseOutcome {
    lines: Vec<ParsedLine>,
    offset_ms: i64,
    saw_timestamp: bool,
    ignored_lines: usize,
}

fn parse_timestamp(s: &str) -> Option<u64> {
    // mm:ss(.xx)? ; also tolerate hh:mm:ss.xx by taking last two components
    let s = s.trim();
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() < 2 {
        return None;
    }
    let (min_part, sec_frac) = if parts.len() >= 3 {
        // treat the leading component as hours -> minutes
        let hours: u64 = parts[parts.len() - 3].parse().ok()?;
        let mins: u64 = parts[parts.len() - 2].parse().ok()?;
        return parse_secs(hours * 3600 * 1000 + mins * 60 * 1000, parts[parts.len() - 1]);
    } else {
        (parts[0], parts[1])
    };
    let mins: u64 = min_part.parse().ok()?;
    parse_secs(mins * 60 * 1000, sec_frac)
}

fn parse_secs(prefix_ms: u64, sec_frac: &str) -> Option<u64> {
    let (sec_str, frac_str) = match sec_frac.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (sec_frac, None),
    };
    if sec_str.is_empty() || sec_str.len() > 2 {
        return None;
    }
    let secs: u64 = sec_str.parse().ok()?;
    if secs >= 60 {
        return None;
    }
    let frac_ms = match frac_str {
        Some(f) if !f.is_empty() => {
            let digits: String = f.chars().take(3).collect();
            if !digits.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let padded = format!("{:0<3}", digits);
            padded.parse::<u64>().ok()?
        }
        _ => 0,
    };
    Some(prefix_ms + secs * 1000 + frac_ms)
}

/// Parse timestamp tags at the start of a line. Returns (timestamps, metadata, rest).
fn split_leading_tags(mut line: &str) -> (Vec<u64>, Vec<(String, String)>, &str) {
    let mut times = Vec::new();
    let mut meta = Vec::new();
    loop {
        line = line.trim_start();
        if !line.starts_with('[') {
            break;
        }
        let Some(end) = line.find(']') else { break };
        let inner = &line[1..end];
        let rest = &line[end + 1..];
        if let Some(ts) = parse_timestamp(inner) {
            times.push(ts);
            line = rest;
        } else if let Some((k, v)) = inner.split_once(':') {
            // metadata tag; treat as tag only if the key has no whitespace and is short
            let key = k.trim().to_ascii_lowercase();
            if !key.is_empty() && key.len() <= 12 && !key.contains(char::is_whitespace) && times.is_empty() {
                meta.push((key, v.trim().to_string()));
                line = rest;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    (times, meta, line)
}

fn parse_words(rest: &str, line_start: u64, line_end_hint: Option<u64>) -> Option<(String, Vec<LyricWord>)> {
    if !rest.contains('<') {
        return None;
    }
    let mut words: Vec<LyricWord> = Vec::new();
    let mut plain = String::new();
    let mut cursor = 0usize;
    let bytes = rest;
    let mut i = 0usize;
    let mut current_start: Option<u64> = None;
    let mut buf = String::new();
    while i < bytes.len() {
        let ch = bytes[i..].chars().next()?;
        if ch == '<' {
            if let Some(close_rel) = bytes[i..].find('>') {
                let close = i + close_rel;
                let inner = &bytes[i + 1..close];
                if let Some(ts) = parse_timestamp(inner) {
                    if let Some(start) = current_start {
                        words.push(LyricWord {
                            start_ms: start,
                            end_ms: ts.max(start),
                            text: std::mem::take(&mut buf),
                        });
                    } else if !buf.trim().is_empty() {
                        // text before first tag belongs to the line start
                        words.push(LyricWord {
                            start_ms: line_start,
                            end_ms: ts.max(line_start),
                            text: std::mem::take(&mut buf),
                        });
                    }
                    buf.clear();
                    current_start = Some(ts);
                    cursor = close + 1;
                    i = close + 1;
                    continue;
                }
            }
        }
        buf.push(ch);
        plain.push(ch);
        i += ch.len_utf8();
    }
    let _ = cursor;
    if let Some(start) = current_start {
        let end = line_end_hint.unwrap_or(start + 800).max(start);
        words.push(LyricWord { start_ms: start, end_ms: end, text: std::mem::take(&mut buf) });
    } else if !buf.trim().is_empty() {
        words.push(LyricWord { start_ms: line_start, end_ms: line_end_hint.unwrap_or(line_start + 800), text: buf });
    }
    // trim word texts slightly (keep spaces inside words minimal)
    for w in &mut words {
        w.text = w.text.trim().to_string();
    }
    words.retain(|w| !w.text.is_empty());
    // ensure monotonic end times
    for idx in 0..words.len() {
        let next_start = words.get(idx + 1).map(|w| w.start_ms);
        if let Some(ns) = next_start {
            if w_end(&words[idx]) > ns {
                words[idx].end_ms = ns;
            }
        }
        if let Some(ns) = next_start {
            if words[idx].end_ms == 0 {
                words[idx].end_ms = ns;
            }
        }
    }
    Some((plain.trim().to_string(), words))
}

fn w_end(w: &LyricWord) -> u64 {
    w.end_ms
}

fn parse_lrc(text: &str) -> ParseOutcome {
    let mut out = ParseOutcome::default();
    for raw_line in text.lines() {
        let line = raw_line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        let (times, meta, rest) = split_leading_tags(line);
        for (k, v) in meta {
            if k == "offset" {
                if let Ok(n) = v.parse::<i64>() {
                    out.offset_ms = n;
                }
            }
        }
        if times.is_empty() {
            // Metadata-only lines were fully consumed by split_leading_tags; any
            // leftover text without a timestamp is malformed and recorded as a warning.
            if !rest.trim().is_empty() {
                out.ignored_lines += 1;
            }
            continue;
        }
        out.saw_timestamp = true;
        let rest_trimmed = rest.trim();
        if rest_trimmed.is_empty() {
            // Could be an empty timed line (e.g. interlude); keep as spacer.
            for t in times {
                out.lines.push(ParsedLine { start_ms: t, text: String::new(), words: Vec::new() });
            }
            continue;
        }
        for t in times {
            if let Some((text, words)) = parse_words(rest_trimmed, t, None) {
                if !text.is_empty() || !words.is_empty() {
                    out.lines.push(ParsedLine { start_ms: t, text, words });
                }
            } else {
                out.lines.push(ParsedLine { start_ms: t, text: rest_trimmed.to_string(), words: Vec::new() });
            }
        }
    }
    out.lines.sort_by_key(|l| l.start_ms);
    // Word end times default: next line start (capped) if unknown
    out
}

fn simple_lines(text: &str) -> Vec<(u64, String)> {
    let out = parse_lrc(text);
    out.lines
        .into_iter()
        .filter(|l| !l.text.trim().is_empty())
        .map(|l| (l.start_ms, l.text))
        .collect()
}

/// Exposed for network integration tests to assert that online lyrics are KRC.
pub fn looks_like_krc_for_test(text: &str) -> bool {
    looks_like_krc(text)
}

fn looks_like_krc(text: &str) -> bool {
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                if let Some((a, b)) = rest[..end].split_once(',') {
                    if a.trim().parse::<i64>().is_ok() && b.trim().parse::<i64>().is_ok() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn merge_translation_lrc(doc: &mut LyricDoc, translation: &str) {
    let trans = simple_lines(translation);
    let mut used = vec![false; trans.len()];
    for line in &mut doc.lines {
        let mut best: Option<(usize, u64)> = None;
        for (j, (t, _)) in trans.iter().enumerate() {
            if used[j] {
                continue;
            }
            let diff = t.abs_diff(line.start_ms);
            if best.map(|(_, d)| diff < d).unwrap_or(true) {
                best = Some((j, diff));
            }
        }
        if let Some((j, diff)) = best {
            if diff <= 200 {
                used[j] = true;
                line.translation = Some(trans[j].1.clone());
                doc.has_translation = true;
            }
        }
    }
}

/// Parse provider lyrics into a normalised, translation-merged document.
pub fn parse_lyrics(raw: &RawLyrics) -> Result<LyricDoc, LyricError> {
    if raw.instrumental {
        return Ok(LyricDoc { instrumental: true, ..Default::default() });
    }
    let Some(text) = raw.text.as_deref() else {
        return Ok(LyricDoc::default());
    };
    if text.trim().is_empty() {
        return Ok(LyricDoc::default());
    }
    // Provider may hand us decrypted KRC text directly (detected by
    // `[start_ms,duration_ms]<word...>` lyric rows).
    if looks_like_krc(text) {
        if let Ok(mut doc) = parse_krc(text) {
            if doc.lines.is_empty() {
                return Ok(LyricDoc::default());
            }
            if raw.translation.is_some() && !doc.has_translation {
                merge_translation_lrc(&mut doc, raw.translation.as_deref().unwrap_or(""));
            }
            return Ok(doc);
        }
    }
    let parsed = parse_lrc(text);
    if parsed.lines.is_empty() {
        if !parsed.saw_timestamp && parsed.ignored_lines > 0 {
            return Err(LyricError::Parse("没有找到合法的时间戳".into()));
        }
        return Ok(LyricDoc::default());
    }
    let offset = parsed.offset_ms.clamp(-60_000, 60_000);
    let mut lines: Vec<LyricLine> = parsed
        .lines
        .into_iter()
        .map(|l| LyricLine {
            start_ms: (l.start_ms as i64 - offset).max(0) as u64,
            end_ms: 0,
            text: l.text,
            translation: None,
            words: l.words,
        })
        .collect();

    // Resolve word end times against the following line.
    for i in 0..lines.len() {
        let next_start = lines.get(i + 1).map(|l| l.start_ms);
        let line_start = lines[i].start_ms;
        let line_end = next_start.unwrap_or(line_start + 6000).max(line_start + 400);
        lines[i].end_ms = next_start.unwrap_or(line_start + 5000);
        for w in &mut lines[i].words {
            if w.end_ms <= w.start_ms {
                w.end_ms = next_start.unwrap_or(w.start_ms + 700).max(w.start_ms + 60);
            }
            w.end_ms = w.end_ms.min(line_end);
        }
    }

    let mut has_translation = false;
    if let Some(trans) = raw.translation.as_deref() {
        let trans_lines = simple_lines(trans);
        if !trans_lines.is_empty() {
            let mut used = vec![false; trans_lines.len()];
            for line in &mut lines {
                // exact first, then nearest within 200ms
                let mut best: Option<(usize, u64)> = None;
                for (j, (t, _txt)) in trans_lines.iter().enumerate() {
                    if used[j] {
                        continue;
                    }
                    let diff = t.abs_diff(line.start_ms);
                    if best.map(|(_, d)| diff < d).unwrap_or(true) {
                        best = Some((j, diff));
                    }
                }
                if let Some((j, diff)) = best {
                    if diff <= 200 {
                        used[j] = true;
                        line.translation = Some(trans_lines[j].1.clone());
                        has_translation = true;
                    }
                }
            }
        }
    }

    Ok(LyricDoc {
        lines,
        instrumental: false,
        has_translation,
        warnings: if parsed.ignored_lines > 0 {
            vec![format!("忽略了 {} 行无法解析的歌词", parsed.ignored_lines)]
        } else {
            vec![]
        },
    })
}

/// Parse an embedded LRC string directly (used by tests and tools).
pub fn parse_lrc_str(text: &str, translation: Option<&str>) -> Result<LyricDoc, LyricError> {
    parse_lyrics(&RawLyrics {
        text: Some(text.to_string()),
        translation: translation.map(str::to_owned),
        instrumental: false,
    })
}


// ---------------------------------------------------------------------------
// Word timing helpers (used by NowPlaying for karaoke-style highlighting)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordState {
    Upcoming,
    Current,
    Sung,
}

/// State of a timed word at `pos_ms` (already offset-adjusted by the caller).
pub fn word_state(pos_ms: u64, start_ms: u64, end_ms: u64) -> WordState {
    if pos_ms >= end_ms.max(start_ms + 1) {
        WordState::Sung
    } else if pos_ms >= start_ms {
        WordState::Current
    } else {
        WordState::Upcoming
    }
}

/// Map every character of `line.text` to the timing of the word it belongs to.
/// Characters that only serve as separators (spaces between LRC word chunks)
/// carry `None`. Falls back gracefully when a word's text does not appear
/// verbatim in `line.text`.
pub fn marked_chars(line: &LyricLine) -> Vec<(char, Option<(u64, u64)>)> {
    if line.words.is_empty() {
        return line.text.chars().map(|c| (c, None)).collect();
    }
    let mut out: Vec<(char, Option<(u64, u64)>)> = Vec::new();
    let mut cursor = 0usize; // byte offset into line.text
    for w in &line.words {
        if w.text.is_empty() {
            continue;
        }
        match line.text[cursor..].find(&w.text) {
            Some(rel) => {
                let at = cursor + rel;
                for ch in line.text[cursor..at].chars() {
                    out.push((ch, None));
                }
                for ch in w.text.chars() {
                    out.push((ch, Some((w.start_ms, w.end_ms))));
                }
                cursor = at + w.text.len();
            }
            None => {
                // line.text and words disagree: append the word text directly
                for ch in w.text.chars() {
                    out.push((ch, Some((w.start_ms, w.end_ms))));
                }
            }
        }
    }
    for ch in line.text[cursor..].chars() {
        out.push((ch, None));
    }
    if out.is_empty() {
        out = line.text.chars().map(|c| (c, None)).collect();
    }
    out
}

// ---------------------------------------------------------------------------
// KRC (Kugou encrypted lyric) decoding + parsing (protocol study from e-cells
// `rust/src/kugou/crypto.rs::decode_lyrics` and `music_api_lyric_parser.dart`)
// ---------------------------------------------------------------------------

const KRC_XOR_KEY: [u8; 16] = [64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105];

/// Decode a base64 KRC payload: drop the 4-byte header, XOR with the 16-byte
/// key, zlib-inflate, UTF-8. Returns a readable error instead of panicking.
pub fn decode_krc_base64(b64: &str) -> Result<String, String> {
    use base64::Engine;
    use std::io::Read;
    let trimmed = b64.trim();
    if trimmed.is_empty() {
        return Err("空的 KRC 数据".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(trimmed))
        .map_err(|e| format!("KRC base64 解码失败: {e}"))?;
    if bytes.len() <= 4 {
        return Err("KRC 数据过短".into());
    }
    let xored: Vec<u8> = bytes[4..]
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ KRC_XOR_KEY[i % KRC_XOR_KEY.len()])
        .collect();
    let mut decoder = flate2::read::ZlibDecoder::new(&xored[..]);
    let mut out = String::new();
    decoder.read_to_string(&mut out).map_err(|e| format!("KRC 解压失败: {e}"))?;
    Ok(out)
}

fn parse_krc_pair(inner: &str) -> Option<(i64, i64)> {
    let mut it = inner.split(',');
    let a = it.next()?.trim().parse::<i64>().ok()?;
    let b = it.next()?.trim().parse::<i64>().ok()?;
    Some((a, b))
}

/// Parse decrypted KRC text. Lines look like:
/// `[start_ms,duration_ms]<word_offset,word_duration,0>text<...>text...`
/// Supports `[offset:ms]` and ignores unrelated metadata.
pub fn parse_krc(text: &str) -> Result<LyricDoc, LyricError> {
    let mut offset_ms: i64 = 0;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("[offset:") {
            if let Some(num) = rest.strip_suffix(']') {
                if let Ok(v) = num.trim().parse::<i64>() {
                    offset_ms = v;
                }
            }
        }
    }
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut has_translation = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if !line.starts_with('[') {
            continue;
        }
        let Some(close) = line.find(']') else { continue };
        let inner = &line[1..close];
        // Only "[start,duration]" is a lyric row; skip metadata/language tags.
        let Some((start, duration)) = parse_krc_pair(inner) else { continue };
        if start < 0 || duration < 0 {
            continue;
        }
        let content = &line[close + 1..];
        // tokenise <a,b,c>text segments
        let mut words: Vec<LyricWord> = Vec::new();
        let mut i = 0usize;
        while i < content.len() {
            if content.as_bytes()[i] == b'<' {
                if let Some(rel_end) = content[i..].find('>') {
                    let seg_inner = &content[i + 1..i + rel_end];
                    let parts: Vec<&str> = seg_inner.split(',').collect();
                    if parts.len() >= 2 {
                        if let (Ok(wo), Ok(wd)) = (parts[0].trim().parse::<i64>(), parts[1].trim().parse::<i64>()) {
                            let text_start = i + rel_end + 1;
                            let text_end = content[text_start..]
                                .find('<')
                                .map(|r| text_start + r)
                                .unwrap_or(content.len());
                            let word_text = &content[text_start..text_end];
                            let w_start = (start + wo + offset_ms).max(0) as u64;
                            let w_dur = wd.max(0) as u64;
                            let w_end = (w_start + w_dur).max(w_start + 1);
                            if !word_text.is_empty() {
                                words.push(LyricWord { start_ms: w_start, end_ms: w_end, text: word_text.to_string() });
                            }
                            i = text_end;
                            continue;
                        }
                    }
                }
            }
            i += content[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
        // trim whitespace-only leading/trailing words but keep interior spacing
        while words.first().map(|w| w.text.trim().is_empty()).unwrap_or(false) {
            words.remove(0);
        }
        while words.last().map(|w| w.text.trim().is_empty()).unwrap_or(false) {
            words.pop();
        }
        // Keep interior spacing inside word texts (e.g. "Hello " + "world"); only
        // whitespace-only words are dropped.
        words.retain(|w| !w.text.trim().is_empty());
        let plain_text = if words.is_empty() {
            // strip any remaining <...> tags
            let mut out = String::new();
            let mut rest = content;
            while let Some(lt) = rest.find('<') {
                out.push_str(&rest[..lt]);
                match rest[lt..].find('>') {
                    Some(rel) => rest = &rest[lt + rel + 1..],
                    None => {
                        rest = "";
                        break;
                    }
                }
            }
            out.push_str(rest);
            out.trim().to_string()
        } else {
            words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join("").trim().to_string()
        };
        if plain_text.is_empty() {
            continue;
        }
        let line_start = (start + offset_ms).max(0) as u64;
        let line_end = (line_start + duration.max(0) as u64).max(line_start + 1);
        lines.push(LyricLine {
            start_ms: line_start,
            end_ms: line_end,
            text: plain_text,
            translation: None,
            words,
        });
        let _ = &mut has_translation;
    }
    if lines.is_empty() {
        return Err(LyricError::Parse("KRC 中没有合法的歌词行".into()));
    }
    lines.sort_by_key(|l| l.start_ms);
    // make sure word end times stay within their line
    for l in &mut lines {
        let end = l.end_ms;
        for w in &mut l.words {
            w.end_ms = w.end_ms.min(end).max(w.start_ms + 1);
        }
    }
    // Merge `[language:<base64 JSON>]` variants (translation / romanization).
    if let Some(json) = extract_krc_language_json(text) {
        let mut by_time: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        let mut by_index: Vec<String> = Vec::new();
        collect_krc_language(&json, &mut by_time, &mut by_index);
        if !by_time.is_empty() || !by_index.is_empty() {
            let mut idx = 0usize;
            for l in &mut lines {
                let mut found: Option<String> = None;
                if !by_time.is_empty() {
                    // exact timestamp first, then nearest within 100 ms
                    let mut best: Option<(i64, &String)> = None;
                    for (t, txt) in &by_time {
                        let diff = (t - l.start_ms as i64).abs();
                        if best.map(|(d, _)| diff < d).unwrap_or(true) {
                            best = Some((diff, txt));
                        }
                    }
                    if let Some((diff, txt)) = best {
                        if diff <= 100 {
                            found = Some(txt.clone());
                        }
                    }
                }
                if found.is_none() {
                    if let Some(txt) = by_index.get(idx) {
                        if !txt.is_empty() {
                            found = Some(txt.clone());
                        }
                    }
                }
                if let Some(t) = found {
                    l.translation = Some(t);
                    has_translation = true;
                }
                idx += 1;
            }
        }
    }
    Ok(LyricDoc { lines, instrumental: false, has_translation, warnings: vec![] })
}

/// Extract and decode a `[language:<base64>]` KRC variant payload (URL-safe base64
/// tolerated, padding optional). Returns `None` if absent or malformed.
pub fn extract_krc_language_json(text: &str) -> Option<serde_json::Value> {
    use base64::Engine;
    for line in text.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("[language:") else { continue };
        let Some(b64) = rest.strip_suffix(']') else { continue };
        let mut norm: String = b64.trim().chars().map(|c| match c { '-' => '+', '_' => '/', other => other }).collect();
        while norm.len() % 4 != 0 {
            norm.push('=');
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(norm).ok()?;
        return serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    }
    None
}

fn collect_krc_language(v: &serde_json::Value, by_time: &mut std::collections::HashMap<i64, String>, by_index: &mut Vec<String>) {
    match v {
        serde_json::Value::Array(items) => {
            for it in items {
                collect_krc_language(it, by_time, by_index);
            }
        }
        serde_json::Value::Object(map) => {
            let section_type = map.get("type").and_then(|x| x.as_i64()).unwrap_or(1);
            if let Some(rows) = map.get("lyricContent").and_then(|x| x.as_array()) {
                for row in rows {
                    let Some(arr) = row.as_array() else { continue };
                    if arr.is_empty() {
                        continue;
                    }
                    let time: Option<i64> = if arr.len() > 1 {
                        arr[0].as_i64().or_else(|| arr[0].as_str().and_then(|s| s.trim().parse().ok()))
                    } else {
                        None
                    };
                    let text = if time.is_some() && arr.len() > 1 {
                        arr[1].as_str().map(str::to_string).unwrap_or_default()
                    } else {
                        // No timestamp: join the row's string cells. type 0 is
                        // romanization (concatenate), other types are translations.
                        let parts: Vec<String> = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).filter(|x| !x.is_empty()).collect();
                        if section_type == 0 { parts.join("") } else { parts.join(" ") }.trim().to_string()
                    };
                    if !text.is_empty() {
                        if let Some(t) = time {
                            by_time.insert(t, text);
                        } else {
                            by_index.push(text);
                        }
                    } else if time.is_none() {
                        // placeholder row keeps index alignment
                        by_index.push(String::new());
                    }
                }
            }
            for (k, child) in map {
                if k == "lyricContent" {
                    continue;
                }
                if child.is_array() || child.is_object() {
                    collect_krc_language(child, by_time, by_index);
                }
            }
        }
        _ => {}
    }
}

/// Convenience: decode a base64 KRC payload and parse it.
pub fn decode_and_parse_krc(b64: &str) -> Result<LyricDoc, LyricError> {
    let text = decode_krc_base64(b64).map_err(LyricError::Parse)?;
    parse_krc(&text)
}

#[cfg(test)]
mod krc_and_word_tests {
    use super::*;
    use base64::Engine;
    use std::io::Write;

    fn encode_krc(plain: &str) -> String {
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(plain.as_bytes()).unwrap();
        let z = enc.finish().unwrap();
        let xored: Vec<u8> = z.iter().enumerate().map(|(i, &b)| b ^ KRC_XOR_KEY[i % KRC_XOR_KEY.len()]).collect();
        let mut payload = vec![0xAA, 0xBB, 0xCC, 0xDD];
        payload.extend(xored);
        base64::engine::general_purpose::STANDARD.encode(payload)
    }

    #[test]
    fn krc_roundtrip_decode_and_parse() {
        let plain = "[ti:测试]\n[offset:0]\n[1000,2000]<0,500,0>Hello <500,500,0>world\n[4000,1500]<0,700,0>第二<700,800,0>句\n";
        let b64 = encode_krc(plain);
        let text = decode_krc_base64(&b64).unwrap();
        assert_eq!(text, plain);
        let doc = decode_and_parse_krc(&b64).unwrap();
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.lines[0].start_ms, 1000);
        assert_eq!(doc.lines[0].end_ms, 3000);
        assert_eq!(doc.lines[0].text, "Hello world");
        assert_eq!(doc.lines[0].words.len(), 2);
        assert_eq!(doc.lines[0].words[0].start_ms, 1000);
        assert_eq!(doc.lines[0].words[0].end_ms, 1500);
        assert_eq!(doc.lines[0].words[1].start_ms, 1500);
        assert_eq!(doc.lines[1].start_ms, 4000);
        assert_eq!(doc.lines[1].text, "第二句");
        assert_eq!(doc.lines[1].words[1].start_ms, 4700);
        assert_eq!(doc.lines[1].words[1].end_ms, 5500);
    }

    #[test]
    fn krc_language_variants_add_translations() {
        let lang_json = serde_json::json!([
            {"type": 0, "lyricContent": [["", "ni hao"]]},
            {"type": 1, "lyricContent": [[1000, "Hello"], [4000, "Second line"]]}
        ]);
        let enc = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(&lang_json).unwrap());
        let plain = format!("[1000,2000]<0,1000,0>你好\n[4000,1500]<0,1500,0>第二句\n[language:{enc}]\n");
        let doc = parse_krc(&plain).unwrap();
        assert!(doc.has_translation);
        assert_eq!(doc.lines[0].translation.as_deref(), Some("Hello"));
        assert_eq!(doc.lines[1].translation.as_deref(), Some("Second line"));
        assert_eq!(doc.lines[0].text, "你好");
        // malformed language payload is ignored without breaking the main lyrics
        let plain_bad = "[1000,1000]<0,1000,0>好\n[language:!!!notbase64]\n";
        let doc_bad = parse_krc(plain_bad).unwrap();
        assert!(!doc_bad.has_translation);
        assert_eq!(doc_bad.lines.len(), 1);
        // index-based variants: row without timestamp attaches in line order
        let idx_json = serde_json::json!([{"type": 1, "lyricContent": [["First"], [""], ["Third"]]}]);
        let enc2 = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&idx_json).unwrap());
        let plain2 = format!("[1000,1000]<0,1000,0>一\n[3000,1000]<0,1000,0>二\n[5000,1000]<0,1000,0>三\n[language:{enc2}]\n");
        let doc2 = parse_krc(&plain2).unwrap();
        assert_eq!(doc2.lines[0].translation.as_deref(), Some("First"));
        assert_eq!(doc2.lines[1].translation, None);
        assert_eq!(doc2.lines[2].translation.as_deref(), Some("Third"));
    }

    #[test]
    fn parse_lyrics_autodetects_krc_text() {
        let raw = RawLyrics {
            text: Some("[ti:测试]\n[1000,2000]<0,500,0>Hello <500,500,0>world\n[4000,1000]<0,1000,0>再见\n".into()),
            translation: None,
            instrumental: false,
        };
        let doc = parse_lyrics(&raw).unwrap();
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.lines[0].text, "Hello world");
        assert_eq!(doc.lines[0].words.len(), 2);
        assert_eq!(doc.lines[1].start_ms, 4000);
        // plain LRC still takes the LRC path
        let lrc = parse_lrc_str("[00:01.00]plain\n", None).unwrap();
        assert_eq!(lrc.lines[0].text, "plain");
    }

    #[test]
    fn krc_offset_and_errors() {
        let doc = parse_krc("[offset:-500]\n[1000,1000]<0,500,0>a\n").unwrap();
        assert_eq!(doc.lines[0].start_ms, 500);
        assert_eq!(doc.lines[0].words[0].start_ms, 500);
        assert!(parse_krc("no lyrics here").is_err());
        assert!(decode_krc_base64("").is_err());
        assert!(decode_krc_base64("!!!not-base64!!!").is_err());
        assert!(decode_krc_base64("QUJD").is_err(), "too short after 4-byte header");
        assert!(parse_krc("[not,a,lyric]\n").is_err());
    }

    #[test]
    fn word_state_thresholds() {
        assert_eq!(word_state(999, 1000, 1500), WordState::Upcoming);
        assert_eq!(word_state(1000, 1000, 1500), WordState::Current);
        assert_eq!(word_state(1499, 1000, 1500), WordState::Current);
        assert_eq!(word_state(1500, 1000, 1500), WordState::Sung);
        assert_eq!(word_state(1500, 1000, 1000), WordState::Sung);
    }

    #[test]
    fn marked_chars_align_words_with_spaces_and_fallbacks() {
        let doc = parse_lrc_str("[00:01.00]<00:01.00>潮 <00:01.40>水 <00:01.80>漫过\n", None).unwrap();
        let marks = marked_chars(&doc.lines[0]);
        let text: String = marks.iter().map(|(c, _)| *c).collect();
        assert_eq!(text, "潮 水 漫过");
        let timed: Vec<(char, u64, u64)> = marks.iter().filter_map(|(c, t)| t.map(|(a, b)| (*c, a, b))).collect();
        assert_eq!(timed.len(), 4);
        assert_eq!(timed[0], ('潮', 1000, 1400));
        assert!(marks.iter().any(|(c, t)| *c == ' ' && t.is_none()));

        // mismatch between text and words must not panic or lose characters
        let line = LyricLine {
            start_ms: 0,
            end_ms: 1000,
            text: "abc".into(),
            translation: None,
            words: vec![LyricWord { start_ms: 0, end_ms: 500, text: "zz".into() }],
        };
        let marks = marked_chars(&line);
        let text: String = marks.iter().map(|(c, _)| *c).collect();
        assert!(text.contains("zz") && text.contains("abc"));

        // no words -> plain chars without timings
        let doc = parse_lrc_str("[00:01.00]plain line\n", None).unwrap();
        let marks = marked_chars(&doc.lines[0]);
        assert!(marks.iter().all(|(_, t)| t.is_none()));
    }
}
