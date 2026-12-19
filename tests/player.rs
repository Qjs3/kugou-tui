use kugou_tui::audio::{AudioCmd, AudioEvent};
use kugou_tui::domain::*;
use kugou_tui::player::*;

fn player_with_queue() -> Player {
    let mut p = Player::new(70, false, PlayMode::RepeatAll, 1.0, Quality::High);
    for (id, d) in [("s1", 30_000u64), ("s2", 40_000), ("s3", 50_000)] {
        p.register_song(id, d);
    }
    let _ = p.play_songs(&["s1".into(), "s2".into(), "s3".into()], 0);
    p
}

fn audio_cmds(effects: &[PlayerEffect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|e| match e {
            PlayerEffect::Audio(c) => Some(match c {
                AudioCmd::Play => "play".into(),
                AudioCmd::Pause => "pause".into(),
                AudioCmd::Stop => "stop".into(),
                AudioCmd::Seek(ms) => format!("seek:{ms}"),
                AudioCmd::SetVolume { volume, muted } => format!("vol:{volume}:{muted}"),
                AudioCmd::SetSpeed(s) => format!("speed:{s}"),
                AudioCmd::Load { .. } => "load".into(),
                AudioCmd::ConfigureViz { .. } => "viz".into(),
                AudioCmd::Shutdown => "shutdown".into(),
            }),
            _ => None,
        })
        .collect()
}

fn load_effects(effects: &[PlayerEffect]) -> Vec<(u64, String, u64)> {
    effects
        .iter()
        .filter_map(|e| match e {
            PlayerEffect::Load { token, song_id, start_ms } => Some((*token, song_id.clone(), *start_ms)),
            _ => None,
        })
        .collect()
}

#[test]
fn play_pause_toggle_roundtrip() {
    let mut p = player_with_queue();
    assert!(matches!(p.state, PlayerState::Loading { .. }));
    assert_eq!(audio_cmds(&p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) })), Vec::<String>::new());
    assert_eq!(p.state, PlayerState::Playing);
    let eff = p.toggle();
    assert_eq!(p.state, PlayerState::Paused);
    assert_eq!(audio_cmds(&eff), vec!["pause"]);
    let eff = p.toggle();
    assert_eq!(p.state, PlayerState::Playing);
    assert_eq!(audio_cmds(&eff), vec!["play"]);
}

#[test]
fn seek_clamps_and_emits_audio_command() {
    let mut p = player_with_queue();
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    let eff = p.seek(99_999);
    assert_eq!(p.position_ms, 30_000);
    assert_eq!(audio_cmds(&eff), vec!["seek:30000"]);
    let eff = p.seek_relative(-5_000);
    assert_eq!(p.position_ms, 25_000);
    assert_eq!(audio_cmds(&eff), vec!["seek:25000"]);
    let eff = p.seek_relative(-30_000);
    assert_eq!(p.position_ms, 0);
    assert_eq!(audio_cmds(&eff), vec!["seek:0"]);
}

#[test]
fn volume_and_mute_keep_original_volume() {
    let mut p = player_with_queue();
    let eff = p.adjust_volume(20);
    assert_eq!(p.volume, 90);
    assert_eq!(audio_cmds(&eff), vec!["vol:90:false"]);
    let eff = p.adjust_volume(50);
    assert_eq!(p.volume, 100);
    assert_eq!(audio_cmds(&eff), vec!["vol:100:false"]);
    let eff = p.toggle_mute();
    assert!(p.muted);
    assert_eq!(audio_cmds(&eff), vec!["vol:100:true"]);
    let eff = p.toggle_mute();
    assert!(!p.muted);
    assert_eq!(p.volume, 100);
    assert_eq!(audio_cmds(&eff), vec!["vol:100:false"]);
}

#[test]
fn sequential_stops_at_end_and_manual_next_toasts() {
    let mut p = player_with_queue();
    p.mode = PlayMode::Sequential;
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    let eff = p.next(true);
    assert_eq!(p.current_song_id(), Some("s2"));
    let eff2 = p.next(true);
    assert_eq!(p.current_song_id(), Some("s3"));
    assert!(audio_cmds(&eff).is_empty() && audio_cmds(&eff2).is_empty());
    let toast = p.next(true);
    assert!(matches!(toast[0], PlayerEffect::Toast(_)));
    assert_eq!(p.current_song_id(), Some("s3"));
    // natural end at last track -> stop & idle
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(50_000) });
    let end = p.on_audio_event(AudioEvent::Ended);
    assert_eq!(p.state, PlayerState::Idle);
    assert!(p.current.is_none());
    assert_eq!(audio_cmds(&end), vec!["stop"]);
}

#[test]
fn repeat_all_wraps_and_repeat_one_repeats_only_on_auto_end() {
    let mut p = player_with_queue();
    p.mode = PlayMode::RepeatAll;
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    p.next(true);
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(40_000) });
    p.next(true);
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(50_000) });
    assert_eq!(p.current_song_id(), Some("s3"));
    p.next(true);
    assert_eq!(p.current_song_id(), Some("s1"));
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    p.next(true);
    assert_eq!(p.current_song_id(), Some("s2"));

    // RepeatOne: auto end repeats, manual next moves on
    p.mode = PlayMode::RepeatOne;
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(40_000) });
    p.position_ms = 39_000;
    let eff = p.on_audio_event(AudioEvent::Ended);
    assert_eq!(p.current_song_id(), Some("s2"));
    assert!(matches!(p.state, PlayerState::Loading { .. }));
    assert_eq!(load_effects(&eff)[0].1, "s2");
    assert_eq!(load_effects(&eff)[0].2, 0);
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(40_000) });
    p.next(true);
    assert_eq!(p.current_song_id(), Some("s3"));
}

#[test]
fn shuffle_visits_every_track_and_prev_returns_to_current_start() {
    let mut p = Player::new(70, false, PlayMode::Shuffle, 1.0, Quality::High);
    for i in 0..6 {
        p.register_song(&format!("x{i}"), 20_000);
    }
    let ids: Vec<String> = (0..6).map(|i| format!("x{i}")).collect();
    p.play_songs(&ids, 0);
    let first = p.current_song_id().unwrap().to_string();
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(20_000) });
    let mut seen = vec![first.clone()];
    for _ in 0..5 {
        p.on_audio_event(AudioEvent::Ended);
        p.on_audio_event(AudioEvent::Started { duration_ms: Some(20_000) });
        seen.push(p.current_song_id().unwrap().to_string());
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 6, "shuffle must visit all 6 tracks once");

    // prev with position > 3s restarts current; with position < 3s goes to previous in shuffle order
    let cur = p.current_song_id().unwrap().to_string();
    p.position_ms = 5000;
    p.on_audio_event(AudioEvent::Position(5000));
    let eff = p.prev();
    assert_eq!(p.current_song_id(), Some(cur.as_str()));
    assert_eq!(audio_cmds(&eff), vec!["seek:0"]);
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(20_000) });
    let prev_eff = p.prev();
    assert!(!load_effects(&prev_eff).is_empty());
    assert_ne!(p.current_song_id(), Some(cur.as_str()));
}

#[test]
fn error_is_retried_once_then_skipped_to_next() {
    let mut p = player_with_queue();
    let token0 = p.load_token;
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    let eff = p.on_audio_event(AudioEvent::Error("decoder failed".into()));
    assert!(matches!(p.state, PlayerState::Loading { .. }));
    let loads = load_effects(&eff);
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].0, token0 + 1);
    assert_eq!(loads[0].1, "s1");
    assert!(eff.iter().any(|e| matches!(e, PlayerEffect::Toast(t) if t.contains("重试"))));

    // second failure skips s1 and plays s2
    let eff2 = p.on_audio_event(AudioEvent::Error("decoder failed again".into()));
    assert_eq!(p.current_song_id(), Some("s2"));
    let loads2 = load_effects(&eff2);
    assert_eq!(loads2.len(), 1);
    assert_eq!(loads2[0].1, "s2");
    assert!(eff2.iter().any(|e| matches!(e, PlayerEffect::Toast(t) if t.contains("下一首"))));
}

#[test]
fn all_tracks_failing_stops_in_error_state_and_space_retries() {
    let mut p = Player::new(70, false, PlayMode::RepeatAll, 1.0, Quality::High);
    p.register_song("a", 10_000);
    p.register_song("b", 10_000);
    p.play_songs(&["a".into(), "b".into()], 0);
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(10_000) });
    for _ in 0..3 {
        // a retry -> skip to b
        p.on_audio_event(AudioEvent::Error("e".into()));
    }
    // b retry attempt -> second failure => both failed, no next
    p.on_audio_event(AudioEvent::Error("e".into()));
    assert!(matches!(p.state, PlayerState::Error { .. }));
    // Space retries current even in Error state
    let eff = p.toggle();
    assert!(!load_effects(&eff).is_empty());
    assert!(matches!(p.state, PlayerState::Loading { .. }));
}

#[test]
fn restricted_stream_skips_without_retry() {
    let mut p = player_with_queue();
    let token = p.load_token;
    let eff = p.on_stream_restricted(token, "会员专享".into());
    let loads = load_effects(&eff);
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].1, "s2");
    assert!(eff.iter().any(|e| matches!(e, PlayerEffect::Toast(t) if t.contains("不可播放"))));
}

#[test]
fn stale_stream_failure_is_ignored() {
    let mut p = player_with_queue();
    let old_token = p.load_token;
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    p.next(true);
    let before = p.state.clone();
    let eff = p.on_stream_failed(old_token, "late".into());
    assert!(eff.is_empty());
    assert_eq!(p.state, before);
}

#[test]
fn queue_append_play_next_remove_move_clear() {
    let mut p = player_with_queue();
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    // append at end
    p.register_song("s4", 20_000);
    p.append(&["s4".into()]);
    assert_eq!(p.queue.len(), 4);
    assert_eq!(p.queue[3].song_id, "s4");
    // play next inserts after current
    p.play_next(&["s5".into()]);
    assert_eq!(p.queue[1].song_id, "s5");
    assert_eq!(p.current_song_id(), Some("s1"));
    // move s5 down
    let uid5 = p.queue[1].uid.clone();
    p.move_item(&uid5, 1);
    assert_eq!(p.queue[2].song_id, "s5");
    // move a non-current item before current keeps current pointing at s1
    let uid4 = p.queue[4].uid.clone();
    p.move_item(&uid4, -4);
    assert_eq!(p.queue[0].song_id, "s4");
    assert_eq!(p.current, Some(4), "current index follows the swapped item");
    assert_eq!(p.current_song_id(), Some("s1"));
    // remove non-current item before current adjusts index
    let uid4b = p.queue[0].uid.clone();
    p.remove_item(&uid4b);
    assert_eq!(p.current_song_id(), Some("s1"));
    // remove current starts next track
    let cur_uid = p.current_item().unwrap().uid.clone();
    let eff = p.remove_item(&cur_uid);
    assert!(!load_effects(&eff).is_empty());
    assert_eq!(p.queue.len(), 3);
    // clear stops and resets
    let eff = p.clear_queue();
    assert!(p.queue.is_empty());
    assert_eq!(p.state, PlayerState::Idle);
    assert!(audio_cmds(&eff).contains(&"stop".to_string()));
}

#[test]
fn restore_resumes_paused_at_saved_position() {
    let mut p = player_with_queue();
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(40_000) });
    p.next(true);
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(40_000) });
    p.on_audio_event(AudioEvent::Position(12_345));
    let snap = PlaybackSnapshot { position_ms: 12_345, volume: 55, muted: true, mode: PlayMode::RepeatOne, ..p.snapshot() };
    let queue = p.queue.clone();

    let mut restored = Player::new(70, false, PlayMode::RepeatAll, 1.0, Quality::High);
    for (id, d) in [("s1", 30_000u64), ("s2", 40_000), ("s3", 50_000)] {
        restored.register_song(id, d);
    }
    let eff = restored.restore(queue, &snap);
    let loads = load_effects(&eff);
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].1, "s2");
    assert_eq!(loads[0].2, 12_345);
    assert_eq!(restored.volume, 55);
    assert!(restored.muted);
    assert_eq!(restored.mode, PlayMode::RepeatOne);
    // autoplay=false => backends starts, player immediately pauses
    let pause_eff = restored.on_audio_event(AudioEvent::Started { duration_ms: Some(40_000) });
    assert_eq!(restored.state, PlayerState::Paused);
    assert_eq!(audio_cmds(&pause_eff), vec!["pause"]);
    assert_eq!(restored.position_ms, 12_345);
    assert_eq!(audio_cmds(&pause_eff).len(), 1);
}

#[test]
fn buffering_transitions_and_mode_cycles() {
    let mut p = player_with_queue();
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    p.on_audio_event(AudioEvent::Buffering(true));
    assert_eq!(p.state, PlayerState::Buffering);
    p.on_audio_event(AudioEvent::Buffering(false));
    assert_eq!(p.state, PlayerState::Playing);
    assert_eq!(p.mode, PlayMode::RepeatAll);
    p.cycle_mode();
    assert_eq!(p.mode, PlayMode::Shuffle);
    p.cycle_mode();
    assert_eq!(p.mode, PlayMode::Sequential);
    p.cycle_mode();
    assert_eq!(p.mode, PlayMode::RepeatOne);
    p.cycle_mode();
    assert_eq!(p.mode, PlayMode::RepeatAll);
}

#[test]
fn playback_events_do_not_advance_position_while_loading_or_seeking_guard() {
    let mut p = player_with_queue();
    assert!(matches!(p.state, PlayerState::Loading { .. }));
    p.on_audio_event(AudioEvent::Position(9_999));
    assert_eq!(p.position_ms, 0, "position events while Loading are ignored");
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    p.on_audio_event(AudioEvent::Position(9_999));
    assert_eq!(p.position_ms, 9_999);
    // far-out position (> duration + 500) is ignored as bogus
    p.on_audio_event(AudioEvent::Position(999_999));
    assert_eq!(p.position_ms, 9_999);
}

#[test]
fn explicit_pause_play_stop_and_idle_toggle_restarts_current() {
    let mut p = player_with_queue();
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    let stop = p.stop();
    assert_eq!(p.state, PlayerState::Idle);
    assert_eq!(p.current_song_id(), Some("s1"), "stop keeps current track for Play");
    assert!(audio_cmds(&stop).contains(&"stop".to_string()));
    // toggle from Idle restarts the current track.
    let eff = p.toggle();
    assert!(matches!(p.state, PlayerState::Loading { .. }));
    assert_eq!(load_effects(&eff)[0].1, "s1");
    p.on_audio_event(AudioEvent::Started { duration_ms: Some(30_000) });
    // explicit pause / play are idempotent.
    assert_eq!(audio_cmds(&p.pause()), vec!["pause"]);
    assert!(p.pause().is_empty());
    assert_eq!(audio_cmds(&p.play()), vec!["play"]);
    assert!(p.play().is_empty());
    // play from Stopped restarts current from the start.
    p.stop();
    let eff = p.play();
    assert!(matches!(p.state, PlayerState::Loading { .. }));
    assert_eq!(load_effects(&eff)[0].2, 0);
}
