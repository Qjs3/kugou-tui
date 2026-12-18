use kugou_tui::domain::RawLyrics;
use kugou_tui::lyrics::*;

#[test]
fn parses_plain_lrc_with_metadata_and_multiple_timestamps() {
    let lrc = "\u{feff}[ti:测试]\n[ar:歌手]\n[offset:0]\n[00:01.00][00:10.50]副歌\n[00:05.2]主歌\n[00:20.005]结束\n";
    let doc = parse_lrc_str(lrc, None).unwrap();
    assert_eq!(doc.lines.len(), 4);
    assert_eq!(doc.lines[0].start_ms, 1000);
    assert_eq!(doc.lines[0].text, "副歌");
    assert_eq!(doc.lines[1].start_ms, 5200);
    assert_eq!(doc.lines[1].text, "主歌");
    assert_eq!(doc.lines[2].start_ms, 10500);
    assert_eq!(doc.lines[3].start_ms, 20005);
    assert_eq!(doc.lines[0].end_ms, 5200);
}

#[test]
fn active_index_boundaries_and_empty_before_first_line() {
    let doc = parse_lrc_str("[00:01.00]a\n[00:03.00]b\n[00:05.00]c\n", None).unwrap();
    assert_eq!(doc.active_index(0, 0), None);
    assert_eq!(doc.active_index(999, 0), None);
    assert_eq!(doc.active_index(1000, 0), Some(0));
    assert_eq!(doc.active_index(2999, 0), Some(0));
    assert_eq!(doc.active_index(3000, 0), Some(1));
    assert_eq!(doc.active_index(999_999, 0), Some(2));
}

#[test]
fn offset_ms_delays_lyrics() {
    let doc = parse_lrc_str("[00:01.00]a\n[00:03.00]b\n", None).unwrap();
    // offset +500ms: at t=1200 the effective position is 700 -> before first line
    assert_eq!(doc.active_index(1200, 500), None);
    assert_eq!(doc.active_index(1500, 500), Some(0));
    // negative offset makes lyrics appear earlier
    assert_eq!(doc.active_index(600, -500), Some(0));
}

#[test]
fn lrc_offset_tag_shifts_timestamps() {
    // Positive LRC offset means lyrics appear earlier.
    let doc = parse_lrc_str("[offset:500]\n[00:01.00]a\n", None).unwrap();
    assert_eq!(doc.lines[0].start_ms, 500);
}

#[test]
fn translation_is_merged_by_nearest_timestamp() {
    let orig = "[00:01.00]夜色\n[00:05.00]港口\n";
    let trans = "[00:01.02]Night\n[00:04.90]Harbor\n[00:30.00]unused\n";
    let doc = parse_lrc_str(orig, Some(trans)).unwrap();
    assert!(doc.has_translation);
    assert_eq!(doc.lines[0].translation.as_deref(), Some("Night"));
    assert_eq!(doc.lines[1].translation.as_deref(), Some("Harbor"));
}

#[test]
fn word_timestamps_become_words_and_text() {
    let doc = parse_lrc_str("[00:01.00]<00:01.00>潮 <00:01.40>水 <00:01.80>漫过\n[00:05.00]下一句\n", None).unwrap();
    let line = &doc.lines[0];
    assert_eq!(line.text, "潮 水 漫过");
    assert_eq!(line.words.len(), 3);
    assert_eq!(line.words[0].text, "潮");
    assert_eq!(line.words[0].start_ms, 1000);
    assert_eq!(line.words[0].end_ms, 1400);
    assert_eq!(line.words[2].start_ms, 1800);
    assert!(line.words[2].end_ms <= 5000);
}

#[test]
fn instrumental_and_missing_lyrics() {
    let instrumental = parse_lyrics(&RawLyrics { text: None, translation: None, instrumental: true }).unwrap();
    assert!(instrumental.instrumental);
    assert!(instrumental.lines.is_empty());

    let none = parse_lyrics(&RawLyrics::default()).unwrap();
    assert!(!none.instrumental);
    assert!(none.lines.is_empty());

    let empty_text = parse_lrc_str("   \n\n", None).unwrap();
    assert!(empty_text.lines.is_empty());
}

#[test]
fn malformed_lyrics_report_parse_error_instead_of_panicking() {
    let err = parse_lrc_str("这不是一段合法的 LRC\n没有任何时间戳\n", None).unwrap_err();
    assert!(matches!(err, LyricError::Parse(_)));

    // Garbage mixed with a few valid lines must not panic and keeps valid lines.
    let mixed = "[00:xx.xx]bad\n[00:01.00]ok\n[not a timestamp] ignored\n[00:02.00]\n";
    let doc = parse_lrc_str(mixed, None).unwrap();
    assert!(doc.lines.iter().any(|l| l.text == "ok"));
    assert!(!doc.warnings.is_empty());

    // Fuzz-ish: random junk should never panic.
    for s in ["[", "[00:", "[:::]", "<>", "[00:01.00]<", "[99:99.99]x", "\u{feff}[00:01.00]x", "<00:01.00>"] {
        let _ = parse_lrc_str(s, None);
    }
}

#[test]
fn bundled_mock_lyrics_parse() {
    let s01 = include_str!("../assets/mock/lyrics/s01.lrc");
    let t01 = include_str!("../assets/mock/lyrics/s01.trans.lrc");
    let doc = parse_lrc_str(s01, Some(t01)).unwrap();
    assert!(doc.lines.len() >= 8);
    assert!(doc.has_translation);
    assert!(doc.warnings.is_empty(), "warnings: {:?}", doc.warnings);

    let s02 = include_str!("../assets/mock/lyrics/s02.lrc");
    let doc2 = parse_lrc_str(s02, None).unwrap();
    assert_eq!(doc2.lines.len(), 9);
    assert!(doc2.lines.iter().all(|l| !l.words.is_empty()));

    let bad = include_str!("../assets/mock/lyrics/s11.lrc");
    assert!(parse_lrc_str(bad, None).is_err());
}
