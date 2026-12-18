use std::time::Duration;

use kugou_tui::domain::*;
use kugou_tui::providers::kugou::{KugouSession, KugouVipApi};
use kugou_tui::vip::*;

#[test]
fn anonymous_kugou_vip_api_fails_fast_without_touching_the_network() {
    let api = KugouVipApi::new(KugouSession::default());
    let start = std::time::Instant::now();
    let err = api.month_records().unwrap_err();
    assert!(err.contains("未登录"), "unexpected error: {err}");
    assert!(api.receive_one_day("2026-12-18").unwrap_err().contains("未登录"));
    assert!(api.upgrade("42").unwrap_err().contains("未登录"));
    assert!(start.elapsed() < Duration::from_millis(200), "must not attempt HTTP when logged out");
}

#[test]
fn session_file_is_loaded_normalised_and_identity_is_selected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kugou_session.json");
    std::fs::write(
        &path,
        r#"{"userid":"10001","token":"tok","dfid":"d5dfidvalue","vip_type":"0","vip_token":"","t1":""}"#,
    )
    .unwrap();
    let s = KugouSession::load(&path).unwrap().unwrap();
    assert!(s.is_logged_in());
    assert_eq!(s.userid, "10001");
    assert_eq!(s.dfid, "d5dfidvalue");
    assert!(s.mid.chars().all(|c| c.is_ascii_digit()) && s.mid.len() > 20);
    assert_eq!(s.uuid.len(), 32);
    assert_eq!(s.identity().as_deref(), Some("10001"));

    // token-only sessions still produce a dedupe identity (fall through userid/session_id)
    let mut s2 = KugouSession { userid: "0".into(), token: "only-token".into(), ..Default::default() };
    s2.normalize();
    assert!(!s2.is_logged_in());
    assert_eq!(s2.identity().as_deref(), Some("only-token"));
    let mut s3 = KugouSession { userid: String::new(), session_id: "sid".into(), token: String::new(), ..Default::default() };
    s3.normalize();
    assert_eq!(s3.identity().as_deref(), Some("sid"));
}

#[test]
fn missing_or_broken_session_file_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.json");
    // Environment variables are not expected to be set in CI; if they are, a session
    // may legitimately be returned from env, so only assert the no-env case.
    if std::env::var("KUGOU_USERID").is_err() && std::env::var("KUGOU_TOKEN").is_err() {
        assert!(KugouSession::load(&missing).unwrap().is_none());
    }
    let broken = dir.path().join("broken.json");
    std::fs::write(&broken, "{not json").unwrap();
    assert!(KugouSession::load(&broken).unwrap_err().contains("解析酷狗会话失败"));
}

/// Scripted API to cover the branch matrix of `perform_claim`.
struct Scripted {
    history: VipHistory,
    receive: VipOpResult,
    upgrade: VipOpResult,
    calls: std::sync::Mutex<Vec<String>>,
}

impl VipClaimApi for Scripted {
    fn month_records(&self) -> Result<VipHistory, String> {
        self.calls.lock().unwrap().push("history".into());
        Ok(self.history.clone())
    }
    fn receive_one_day(&self, _today: &str) -> Result<VipOpResult, String> {
        self.calls.lock().unwrap().push("receive".into());
        Ok(self.receive.clone())
    }
    fn upgrade(&self, _userid: &str) -> Result<VipOpResult, String> {
        self.calls.lock().unwrap().push("upgrade".into());
        Ok(self.upgrade.clone())
    }
}

#[test]
fn claim_branch_matrix_matches_e_cells_semantics() {
    let today = "2026-12-18";
    // history status not 1 -> failed with error code, no receive attempted
    let api = Scripted {
        history: VipHistory { items: vec![], status: 0, error_code: Some(20010) },
        receive: VipOpResult { status: 1, error_code: Some(0), message: None },
        upgrade: VipOpResult { status: 1, error_code: Some(0), message: None },
        calls: Default::default(),
    };
    let r = perform_claim(&api, "42", today, Duration::ZERO);
    assert_eq!(r.status, VipStatus::Failed);
    assert!(r.message.contains("20010"));
    assert_eq!(*api.calls.lock().unwrap(), vec!["history"]);

    // receive rejected -> failed with its error code, upgrade not called
    let api = Scripted {
        history: VipHistory { items: vec![], status: 1, error_code: Some(0) },
        receive: VipOpResult { status: 0, error_code: Some(30001), message: None },
        upgrade: VipOpResult { status: 1, error_code: Some(0), message: None },
        calls: Default::default(),
    };
    let r = perform_claim(&api, "42", today, Duration::ZERO);
    assert_eq!(r.status, VipStatus::Failed);
    assert!(r.message.contains("30001"));
    assert_eq!(*api.calls.lock().unwrap(), vec!["history", "receive"]);

    // claim ok, upgrade rejected -> still a success for the daily VIP, message notes upgrade failure
    let api = Scripted {
        history: VipHistory { items: vec![], status: 1, error_code: Some(0) },
        receive: VipOpResult { status: 1, error_code: Some(0), message: None },
        upgrade: VipOpResult { status: 0, error_code: Some(40001), message: None },
        calls: Default::default(),
    };
    let r = perform_claim(&api, "42", today, Duration::ZERO);
    assert_eq!(r.status, VipStatus::Success);
    assert_eq!(r.message, "今日 VIP 已领取，升级未成功");
    assert_eq!(*api.calls.lock().unwrap(), vec!["history", "receive", "upgrade"]);

    // today's record exists but is not tvip -> already claimed, neither receive nor upgrade called
    let api = Scripted {
        history: VipHistory {
            items: vec![VipRecord { day: today.into(), receive_vip: Some(1), vip_type: Some("dvip".into()) }],
            status: 1,
            error_code: Some(0),
        },
        receive: VipOpResult { status: 1, error_code: Some(0), message: None },
        upgrade: VipOpResult { status: 1, error_code: Some(0), message: None },
        calls: Default::default(),
    };
    let r = perform_claim(&api, "42", today, Duration::ZERO);
    assert_eq!(r.status, VipStatus::AlreadyClaimed);
    assert_eq!(r.message, "今日 VIP 已领取");
    assert_eq!(*api.calls.lock().unwrap(), vec!["history"]);

    // a previous day's record does not count as today
    let api = Scripted {
        history: VipHistory {
            items: vec![VipRecord { day: "2026-12-17".into(), receive_vip: Some(1), vip_type: Some("tvip".into()) }],
            status: 1,
            error_code: Some(0),
        },
        receive: VipOpResult { status: 1, error_code: Some(0), message: None },
        upgrade: VipOpResult { status: 1, error_code: Some(0), message: None },
        calls: Default::default(),
    };
    let r = perform_claim(&api, "42", today, Duration::ZERO);
    assert_eq!(r.status, VipStatus::Success);
    assert_eq!(r.message, "今日已领取并升级为概念版 VIP");
}
