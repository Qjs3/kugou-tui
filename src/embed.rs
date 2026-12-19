//! Embed lyrics and cover art into downloaded audio files using Lofty.
//!
//! Supports the formats supported by Lofty (MP3/ID3v2, FLAC, Ogg Vorbis/Opus,
//! MP4/M4A, etc.). Metadata failures are non-fatal for downloads: the raw
//! audio file is kept if tagging is unsupported or malformed.

use std::path::Path;

use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, TagType};

use crate::domain::RawLyrics;

pub struct EmbedTags<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub lyrics: Option<&'a str>,
    pub cover: Option<&'a [u8]>,
}

/// Build a standard LRC string from provider lyrics. KRC word-level lyrics are
/// converted to ordinary `[mm:ss.xx]` lines so normal music players can show
/// them; translation lines are appended with the same timestamp.
pub fn lyrics_lrc_text(raw: &RawLyrics) -> Option<String> {
    if raw.instrumental {
        return None;
    }
    if let Ok(doc) = crate::lyrics::parse_lyrics(raw) {
        if !doc.lines.is_empty() {
            let mut out = String::new();
            for line in &doc.lines {
                let cs = line.start_ms / 10;
                let stamp = format!("[{:02}:{:02}.{:02}]", cs / 6000, (cs % 6000) / 100, cs % 100);
                out.push_str(&stamp);
                out.push_str(&line.text);
                out.push('\n');
                if let Some(tr) = &line.translation {
                    out.push_str(&stamp);
                    out.push_str(tr);
                    out.push('\n');
                }
            }
            let text = out.trim_end().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    raw.text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn cover_mime(data: &[u8]) -> MimeType {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        MimeType::Png
    } else if data.starts_with(&[0xFF, 0xD8]) {
        MimeType::Jpeg
    } else if data.len() > 12 && &data[8..12] == b"WEBP" {
        MimeType::from_str("image/webp")
    } else {
        MimeType::Unknown("application/octet-stream".into())
    }
}

/// Write common metadata, optional lyrics and optional front cover to `path`.
/// The container format is detected from file content (downloads use a generic
/// `.audio` extension, so extension-based detection is not sufficient).
pub fn embed_tags(path: &Path, info: &EmbedTags<'_>) -> Result<(), String> {
    let mut tagged = Probe::open(path)
        .map_err(|e| format!("打开音频失败: {e}"))?
        .guess_file_type()
        .map_err(|e| format!("识别音频格式失败: {e}"))?
        .read()
        .map_err(|e| format!("解析音频标签失败: {e}"))?;
    let tag_type = tagged.primary_tag_type();
    let mut tag = tagged
        .primary_tag()
        .cloned()
        .unwrap_or_else(|| Tag::new(tag_type));

    if !info.title.trim().is_empty() {
        tag.set_title(info.title.trim().to_string());
    }
    if !info.artist.trim().is_empty() {
        tag.set_artist(info.artist.trim().to_string());
    }
    if !info.album.trim().is_empty() {
        tag.set_album(info.album.trim().to_string());
    }

    if let Some(lyrics) = info.lyrics.map(str::trim).filter(|s| !s.is_empty()) {
        let primary = if tag_type == TagType::Id3v2 {
            ItemKey::UnsyncLyrics
        } else {
            ItemKey::Lyrics
        };
        let fallback = if primary == ItemKey::Lyrics {
            ItemKey::UnsyncLyrics
        } else {
            ItemKey::Lyrics
        };
        if !tag.insert_text(primary, lyrics.to_string()) {
            tag.insert_text(fallback, lyrics.to_string());
        }
    }

    if let Some(cover) = info.cover.filter(|c| !c.is_empty()) {
        tag.remove_picture_type(PictureType::CoverFront);
        let pic = Picture::unchecked(cover.to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(cover_mime(cover))
            .description("Cover")
            .build();
        tag.push_picture(pic);
    }

    tagged.insert_tag(tag);
    tagged
        .save_to_path(path, WriteOptions::default())
        .map_err(|e| format!("写入音频标签失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::assets::asset;
    use lofty::picture::PictureType;

    #[test]
    fn embeds_title_lyrics_and_cover_into_mock_ogg_with_generic_extension() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloaded.audio");
        std::fs::write(&path, asset("audio/s01.ogg").unwrap()).unwrap();
        let cover = asset("covers/s01.png").unwrap();
        let info = EmbedTags {
            title: "夜航船",
            artist: "林深",
            album: "夜航船",
            lyrics: Some("[00:00.00]第一句\n[00:05.00]第二句"),
            cover: Some(cover),
        };
        embed_tags(&path, &info).unwrap();

        let tagged = Probe::open(&path)
            .unwrap()
            .guess_file_type()
            .unwrap()
            .read()
            .unwrap();
        let tag = tagged.primary_tag().expect("tag written");
        assert_eq!(tag.title().as_deref(), Some("夜航船"));
        assert_eq!(tag.artist().as_deref(), Some("林深"));
        let lyrics = tag
            .get_string(ItemKey::Lyrics)
            .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
            .expect("lyrics written");
        assert!(lyrics.contains("[00:05.00]第二句"), "lyrics: {lyrics}");
        let front = tag.get_picture_type(PictureType::CoverFront).expect("front cover written");
        assert_eq!(front.data(), cover);

        // Updating again replaces the front cover rather than duplicating it.
        let info2 = EmbedTags { title: "夜航船（重制）", ..info };
        embed_tags(&path, &info2).unwrap();
        let tagged = Probe::open(&path)
            .unwrap()
            .guess_file_type()
            .unwrap()
            .read()
            .unwrap();
        let tag = tagged.primary_tag().unwrap();
        assert_eq!(tag.title().as_deref(), Some("夜航船（重制）"));
        assert_eq!(tag.pictures().iter().filter(|p| p.pic_type() == PictureType::CoverFront).count(), 1);
    }

    #[test]
    fn converts_krc_lyrics_to_standard_lrc() {
        let raw = RawLyrics {
            text: Some("[1000,2000]<0,500,0>你好<500,500,0>世界".into()),
            translation: None,
            instrumental: false,
        };
        let lrc = lyrics_lrc_text(&raw).expect("converted lyrics");
        assert!(lrc.contains("[00:01.00]"), "lrc: {lrc}");
        assert!(lrc.contains("你好世界"), "lrc: {lrc}");
    }

    #[test]
    fn invalid_file_returns_error_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.audio");
        std::fs::write(&path, b"not audio").unwrap();
        let info = EmbedTags { title: "x", artist: "", album: "", lyrics: None, cover: None };
        assert!(embed_tags(&path, &info).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"not audio");
    }
}
