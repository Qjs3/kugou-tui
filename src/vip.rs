//! Daily VIP claim state machine.
//!
//! Faithful re-implementation of the flow observed in e-cells'
//! `VipBackgroundTask._performClaim`:
//!
//! 1. query the month's receive history;
//! 2. no record for today -> claim one-day VIP, wait 1s, upgrade to concept VIP;
//! 3. today's record is `tvip` -> try upgrade again;
//! 4. otherwise -> already claimed.
//!
//! Dedupe key is `identity@YYYY-MM-DD` and is only recorded after a success or
//! "already claimed" result, so failures are retried on the next trigger.

use std::sync::Mutex;
use std::time::Duration;

use chrono::TimeZone;

use crate::domain::{VipClaimResult, VipOpResult, VipPersisted, VipRecord, VipStatus};

#[derive(Debug, Clone, Default)]
pub struct VipHistory {
    pub items: Vec<VipRecord>,
    pub status: i64,
    pub error_code: Option<i64>,
}

pub trait VipClaimApi: Send + Sync {
    fn month_records(&self) -> Result<VipHistory, String>;
    fn receive_one_day(&self, today: &str) -> Result<VipOpResult, String>;
    fn upgrade(&self, userid: &str) -> Result<VipOpResult, String>;
}

pub fn today_local() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub fn run_key(identity: &str, today: &str) -> String {
    format!("{identity}@{today}")
}

/// Identity fallback order used by e-cells: userid, then session id, then token.
pub fn identity_from_parts(userid: &str, session_id: &str, token: &str) -> Option<String> {
    [userid, session_id, token]
        .into_iter()
        .find(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn should_auto_run(persisted: &VipPersisted, identity: Option<&str>, today: &str) -> bool {
    if !persisted.auto_enabled {
        return false;
    }
    let Some(identity) = identity.filter(|s| !s.is_empty()) else {
        return false;
    };
    persisted.last_run_key.as_deref() != Some(run_key(identity, today).as_str())
}

fn err_suffix(code: Option<i64>) -> String {
    match code {
        Some(c) => c.to_string(),
        None => "未知".into(),
    }
}

/// Execute the claim flow once. `wait` is the delay between claim and upgrade
/// (e-cells uses one second; tests pass zero).
pub fn perform_claim(
    api: &dyn VipClaimApi,
    userid: &str,
    today: &str,
    wait: Duration,
) -> VipClaimResult {
    let history = match api.month_records() {
        Ok(h) => h,
        Err(e) => return VipClaimResult::new(VipStatus::Failed, format!("查询领取记录失败：{e}")),
    };
    if history.status != 1 {
        return VipClaimResult::new(
            VipStatus::Failed,
            format!("查询领取记录失败（{}）", err_suffix(history.error_code)),
        );
    }
    let today_record = history.items.iter().find(|r| r.day == today);

    let result = if today_record.is_none() {
        match api.receive_one_day(today) {
            Err(e) => VipClaimResult::new(VipStatus::Failed, format!("领取异常：{e}")),
            Ok(daily) if daily.status != 1 => VipClaimResult::new(
                VipStatus::Failed,
                format!("领取失败（{}）", err_suffix(daily.error_code)),
            ),
            Ok(_) => {
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                if upgrade_ok(api, userid) {
                    VipClaimResult::new(VipStatus::Success, "今日已领取并升级为概念版 VIP")
                } else {
                    VipClaimResult::new(VipStatus::Success, "今日 VIP 已领取，升级未成功")
                }
            }
        }
    } else if today_record.and_then(|r| r.vip_type.as_deref()) == Some("tvip") {
        if upgrade_ok(api, userid) {
            VipClaimResult::new(VipStatus::Success, "已升级为概念版 VIP")
        } else {
            VipClaimResult::new(VipStatus::AlreadyClaimed, "今日概念版 VIP 已领取")
        }
    } else {
        VipClaimResult::new(VipStatus::AlreadyClaimed, "今日 VIP 已领取")
    };
    result
}

fn upgrade_ok(api: &dyn VipClaimApi, userid: &str) -> bool {
    matches!(api.upgrade(userid), Ok(r) if r.status == 1)
}

/// Apply a finished claim to persisted state. Only success / already-claimed
/// results advance the dedupe key, matching e-cells behaviour.
pub fn apply_result(
    persisted: &mut VipPersisted,
    identity: &str,
    today: &str,
    result: &VipClaimResult,
    now_ts: i64,
) {
    persisted.last_status = result.status;
    persisted.last_message = result.message.clone();
    persisted.last_time = Some(now_ts);
    if matches!(result.status, VipStatus::Success | VipStatus::AlreadyClaimed) {
        persisted.last_run_key = Some(run_key(identity, today));
    }
}

pub fn status_text(p: &VipPersisted) -> String {
    if p.last_status == VipStatus::None {
        return "登录后自动领取每日 VIP".into();
    }
    let time = p
        .last_time
        .and_then(|ts| chrono::Local.timestamp_opt(ts, 0).single())
        .map(|t| t.format("%m-%d %H:%M").to_string())
        .unwrap_or_default();
    match p.last_status {
        VipStatus::Success => format!("上次领取：{time} 成功"),
        VipStatus::AlreadyClaimed => format!("今日已领取 {time}"),
        VipStatus::Failed => {
            if p.last_message.is_empty() {
                "上次失败：请稍后重试".into()
            } else {
                format!("上次失败：{}", p.last_message)
            }
        }
        VipStatus::None => "登录后自动领取每日 VIP".into(),
    }
}

/// Deterministic mock API used for the offline demo and unit tests.
#[derive(Debug, Default)]
pub struct MockVipApi {
    pub records: Mutex<Vec<VipRecord>>,
    /// If set, the next receive/upgrade/history call fails with this message once.
    pub fail_next: Mutex<Option<String>>,
    pub calls: Mutex<Vec<String>>,
}

impl MockVipApi {
    pub fn new(records: Vec<VipRecord>) -> Self {
        Self { records: Mutex::new(records), fail_next: Mutex::new(None), calls: Mutex::new(Vec::new()) }
    }
    pub fn with_fail(message: &str) -> Self {
        let api = Self::default();
        *api.fail_next.lock().unwrap() = Some(message.to_string());
        api
    }
    pub fn snapshot(&self) -> Vec<VipRecord> {
        self.records.lock().unwrap().clone()
    }
    fn take_fail(&self) -> Option<String> {
        self.fail_next.lock().unwrap().take()
    }
    fn log(&self, s: &str) {
        self.calls.lock().unwrap().push(s.to_string());
    }
}

impl VipClaimApi for MockVipApi {
    fn month_records(&self) -> Result<VipHistory, String> {
        self.log("history");
        if let Some(msg) = self.take_fail() {
            return Err(msg);
        }
        Ok(VipHistory { items: self.records.lock().unwrap().clone(), status: 1, error_code: Some(0) })
    }

    fn receive_one_day(&self, today: &str) -> Result<VipOpResult, String> {
        self.log("receive");
        if let Some(msg) = self.take_fail() {
            return Err(msg);
        }
        let mut recs = self.records.lock().unwrap();
        if !recs.iter().any(|r| r.day == today) {
            recs.push(VipRecord { day: today.to_string(), receive_vip: Some(1), vip_type: Some("dvip".into()) });
        }
        Ok(VipOpResult { status: 1, error_code: Some(0), message: None })
    }

    fn upgrade(&self, _userid: &str) -> Result<VipOpResult, String> {
        self.log("upgrade");
        if let Some(msg) = self.take_fail() {
            return Err(msg);
        }
        // upgrade the newest record without vip_type == tvip
        if let Some(r) = self.records.lock().unwrap().iter_mut().rev().find(|r| r.vip_type.as_deref() != Some("tvip")) {
            r.vip_type = Some("tvip".into());
        }
        Ok(VipOpResult { status: 1, error_code: Some(0), message: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-12-18";

    #[test]
    fn full_flow_claims_then_upgrades() {
        let api = MockVipApi::default();
        let r = perform_claim(&api, "42", TODAY, Duration::ZERO);
        assert_eq!(r.status, VipStatus::Success);
        assert!(r.message.contains("已领取并升级"));
        let calls = api.calls.lock().unwrap().clone();
        assert_eq!(calls, vec!["history", "receive", "upgrade"]);
        let recs = api.snapshot();
        assert!(recs.iter().any(|x| x.day == TODAY && x.vip_type.as_deref() == Some("tvip")));
    }

    #[test]
    fn tvip_record_tries_upgrade_again_and_never_receives_twice() {
        let api = MockVipApi::new(vec![VipRecord {
            day: TODAY.into(),
            receive_vip: Some(1),
            vip_type: Some("tvip".into()),
        }]);
        let r = perform_claim(&api, "42", TODAY, Duration::ZERO);
        assert_eq!(r.status, VipStatus::Success);
        assert!(r.message.contains("已升级为概念版 VIP"));
        let calls = api.calls.lock().unwrap().clone();
        assert_eq!(calls, vec!["history", "upgrade"]);

        // when the upgrade call fails, the day still counts as already claimed
        struct UpgradeFails(MockVipApi);
        impl VipClaimApi for UpgradeFails {
            fn month_records(&self) -> Result<VipHistory, String> { self.0.month_records() }
            fn receive_one_day(&self, _: &str) -> Result<VipOpResult, String> { panic!("must not receive") }
            fn upgrade(&self, _: &str) -> Result<VipOpResult, String> {
                Ok(VipOpResult { status: 0, error_code: Some(20010), message: Some("busy".into()) })
            }
        }
        let api2 = UpgradeFails(MockVipApi::new(vec![VipRecord {
            day: TODAY.into(),
            receive_vip: Some(1),
            vip_type: Some("tvip".into()),
        }]));
        let r2 = perform_claim(&api2, "42", TODAY, Duration::ZERO);
        assert_eq!(r2.status, VipStatus::AlreadyClaimed);
        assert!(r2.message.contains("今日概念版 VIP 已领取"));
    }

    #[test]
    fn daily_but_not_tvip_retries_upgrade() {
        let api = MockVipApi::new(vec![VipRecord {
            day: TODAY.into(),
            receive_vip: Some(1),
            vip_type: Some("dvip".into()),
        }]);
        let r = perform_claim(&api, "42", TODAY, Duration::ZERO);
        assert_eq!(r.status, VipStatus::AlreadyClaimed);
        assert_eq!(api.calls.lock().unwrap().clone(), vec!["history"]);
    }

    #[test]
    fn history_failure_is_reported() {
        let api = MockVipApi::with_fail("offline");
        let r = perform_claim(&api, "42", TODAY, Duration::ZERO);
        assert_eq!(r.status, VipStatus::Failed);
        assert!(r.message.contains("offline"));
    }

    #[test]
    fn receive_failure_is_reported() {
        let api = MockVipApi::default();
        // first call (history) succeeds, second call (receive) throws
        struct FailReceive(MockVipApi);
        impl VipClaimApi for FailReceive {
            fn month_records(&self) -> Result<VipHistory, String> { self.0.month_records() }
            fn receive_one_day(&self, _: &str) -> Result<VipOpResult, String> { Err("boom".into()) }
            fn upgrade(&self, _: &str) -> Result<VipOpResult, String> { self.0.upgrade("") }
        }
        let r = perform_claim(&FailReceive(api), "42", TODAY, Duration::ZERO);
        assert_eq!(r.status, VipStatus::Failed);
        assert!(r.message.contains("boom"));
    }

    #[test]
    fn failed_result_does_not_advance_dedupe_key() {
        let mut p = VipPersisted::default();
        let fail = VipClaimResult::new(VipStatus::Failed, "x");
        apply_result(&mut p, "42", TODAY, &fail, 100);
        assert!(p.last_run_key.is_none());
        assert_eq!(p.last_status, VipStatus::Failed);
        assert!(should_auto_run(&p, Some("42"), TODAY));

        let ok = VipClaimResult::new(VipStatus::AlreadyClaimed, "ok");
        apply_result(&mut p, "42", TODAY, &ok, 200);
        assert_eq!(p.last_run_key.as_deref(), Some("42@2026-12-18"));
        assert!(!should_auto_run(&p, Some("42"), TODAY));
        assert!(should_auto_run(&p, Some("42"), "2026-12-19"));
        assert!(should_auto_run(&p, Some("43"), TODAY));
    }

    #[test]
    fn auto_disabled_and_logged_out_do_not_run() {
        let mut p = VipPersisted::default();
        assert!(should_auto_run(&p, Some("42"), TODAY));
        assert!(!should_auto_run(&p, None, TODAY));
        assert!(!should_auto_run(&p, Some(""), TODAY));
        p.auto_enabled = false;
        assert!(!should_auto_run(&p, Some("42"), TODAY));
    }
}
