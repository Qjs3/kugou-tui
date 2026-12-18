//! Real Kugou implementation of the daily VIP endpoints:
//!
//! - `GET  /youth/v1/activity/get_month_vip_record?latest_limit=100`
//! - `POST /youth/v1/recharge/receive_vip_listen_song?source_id=90139&receive_day=YYYY-MM-DD`
//! - `POST /youth/v1/listen_song/upgrade_vip_reward?kugouid=<userid>&ad_type=1`
//!
//! These mirror e-cells' `rust/src/services/youth.rs` (`month_vip_record`,
//! `receive_one_day_vip`, `upgrade_vip`).

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::Value;

use super::session::KugouSession;
use super::signer::*;
use crate::domain::{VipOpResult, VipRecord};
use crate::vip::{VipClaimApi, VipHistory};

const QUERY_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub struct KugouVipApi {
    session: KugouSession,
    base_url: String,
    agent: ureq::Agent,
    timeout: Duration,
}

impl KugouVipApi {
    pub fn new(session: KugouSession) -> Self {
        let base_url = std::env::var("KUGOU_GATEWAY").unwrap_or_else(|_| DEFAULT_GATEWAY.to_string());
        let timeout = Duration::from_secs(12);
        Self {
            session,
            base_url: base_url.trim_end_matches('/').to_string(),
            agent: ureq::AgentBuilder::new().timeout(timeout).build(),
            timeout,
        }
    }

    pub fn session(&self) -> &KugouSession {
        &self.session
    }

    /// Build, sign and send a Default-signature request. Returns the raw JSON root.
    fn call(
        &self,
        method: &str,
        path: &str,
        params: &[(&str, String)],
        body: Option<&str>,
    ) -> Result<Value, String> {
        if !self.session.is_logged_in() {
            return Err("未登录酷狗账号（缺少 userid/token）".into());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
            .to_string();
        // Device identity is always re-derived from dfid (reference transport step 1),
        // even if the session file carries a stale mid/uuid.
        let dfid = self.session.dfid.clone();
        let mid = calc_new_mid(&dfid);
        let uuid = md5_str(&format!("{dfid}{mid}"));
        let mut merged: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in params {
            merged.insert((*k).to_string(), v.clone());
        }
        // Defaults; already-present explicit params win (same order as reference transport).
        merged.entry("appid".into()).or_insert_with(|| APP_ID.into());
        merged.entry("clientver".into()).or_insert_with(|| CLIENT_VER.into());
        merged.entry("dfid".into()).or_insert_with(|| dfid.clone());
        merged.entry("mid".into()).or_insert_with(|| mid.clone());
        merged.entry("uuid".into()).or_insert_with(|| uuid.clone());
        merged.entry("userid".into()).or_insert_with(|| self.session.userid.clone());
        merged.entry("clienttime".into()).or_insert_with(|| now.clone());
        if !self.session.token.is_empty() {
            merged.entry("token".into()).or_insert_with(|| self.session.token.clone());
        }
        let body_str = body.unwrap_or("");
        let signature = calc_signature(&merged, body_str);
        merged.insert("signature".into(), signature);

        let query = merged
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}={}",
                    utf8_percent_encode(k, QUERY_SET),
                    utf8_percent_encode(v, QUERY_SET)
                )
            })
            .collect::<Vec<_>>()
            .join("&");
        let url = format!("{}{}?{}", self.base_url, path, query);

        let cookie = format!(
            "userid={}; token={}; vip_type={}; vip_token={}",
            self.session.userid, self.session.token, self.session.vip_type, self.session.vip_token
        );
        let build = |req: ureq::Request| -> ureq::Request {
            req.set("User-Agent", USER_AGENT)
                .set("dfid", &dfid)
                .set("mid", &mid)
                .set("clienttime", &now)
                .set("kg-rc", KG_RC)
                .set("kg-thash", KG_THASH)
                .set("kg-rec", KG_REC)
                .set("kg-rf", KG_RF)
                .set("Cookie", &cookie)
                .timeout(self.timeout)
        };
        let response = if method.eq_ignore_ascii_case("POST") {
            let req = build(self.agent.post(&url));
            if body_str.is_empty() {
                // sign an empty body, but do not invent a JSON payload the reference does not send
                req.call()
            } else {
                req.set("Content-Type", "application/json").send_string(body_str)
            }
        } else {
            build(self.agent.get(&url)).call()
        };
        let resp = match response {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                return Err(format!("HTTP {code}: {}", text.chars().take(160).collect::<String>()));
            }
            Err(e) => return Err(format!("网络请求失败: {e}")),
        };
        let text = resp.into_string().map_err(|e| format!("读取响应失败: {e}"))?;
        serde_json::from_str::<Value>(&text).map_err(|e| {
            format!("响应不是合法 JSON: {e}（{}）", text.chars().take(120).collect::<String>())
        })
    }

    fn month_records_inner(&self) -> Result<(Value, VipHistory), String> {
        let root = self.call(
            "GET",
            "/youth/v1/activity/get_month_vip_record",
            &[("latest_limit", "100".to_string())],
            None,
        )?;
        // Same promotion as e-cells' api_response::parse: on success, lift `data` and
        // backfill status/error_code when the lifted object does not carry them.
        let promoted = promote_data(root);
        let status = promoted.get("status").and_then(Value::as_i64).unwrap_or(0);
        let error_code = promoted
            .get("error_code")
            .and_then(Value::as_i64)
            .or_else(|| promoted.get("errcode").and_then(Value::as_i64));
        // The list may be under `list`, `info`, or nested one level (`info.list`).
        let arr = find_array(&promoted, &["list", "info", "lists", "records", "data"]).cloned();
        let items = arr
            .as_ref()
            .map(|a| a.iter().map(record_from_value).collect::<Vec<_>>())
            .unwrap_or_default();
        Ok((
            promoted,
            VipHistory { items, status, error_code },
        ))
    }
}

/// Mirror of the reference `KgApiResponseParser.Parse` promotion semantics.
fn promote_data(root: Value) -> Value {
    let root_status = root.get("status").and_then(Value::as_i64);
    let root_err = root
        .get("error_code")
        .and_then(Value::as_i64)
        .or_else(|| root.get("errcode").and_then(Value::as_i64));
    let ok = matches!(root_status, Some(1) | Some(200)) && matches!(root_err, None | Some(0));
    if ok {
        if let Some(data) = root.get("data") {
            if !data.is_null() {
                let mut promoted = data.clone();
                if let Some(obj) = promoted.as_object_mut() {
                    if !obj.contains_key("status") {
                        if let Some(s) = root_status {
                            obj.insert("status".to_string(), serde_json::json!(s));
                        }
                    }
                    if !obj.contains_key("error_code") && !obj.contains_key("errcode") {
                        obj.insert("error_code".to_string(), serde_json::json!(root_err.unwrap_or(0)));
                    }
                }
                return promoted;
            }
        }
    }
    root
}

fn find_array<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Vec<Value>> {
    let obj = v.as_object()?;
    for k in keys {
        if let Some(arr) = obj.get(*k).and_then(Value::as_array) {
            return Some(arr);
        }
    }
    for k in keys {
        if let Some(inner) = obj.get(*k).and_then(Value::as_object) {
            for kk in keys {
                if let Some(arr) = inner.get(*kk).and_then(Value::as_array) {
                    return Some(arr);
                }
            }
        }
    }
    None
}

fn record_from_value(v: &Value) -> VipRecord {
    let day = v
        .get("day")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            v.get("receive_day")
                .or_else(|| v.get("date"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let vip_type = v
        .get("vip_type")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| v.get("vip_type").and_then(Value::as_i64).map(|n| n.to_string()));
    let receive_vip = v
        .get("receive_vip")
        .and_then(Value::as_i64)
        .or_else(|| v.get("receive_vip").and_then(Value::as_str).and_then(|s| s.parse().ok()));
    VipRecord { day, receive_vip, vip_type }
}

fn op_result(root: &Value) -> VipOpResult {
    let status = root.get("status").and_then(Value::as_i64).unwrap_or(0);
    let error_code = root
        .get("error_code")
        .and_then(Value::as_i64)
        .or_else(|| root.get("errcode").and_then(Value::as_i64));
    let message = root
        .get("error_msg")
        .or_else(|| root.get("message"))
        .or_else(|| root.get("msg"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    VipOpResult { status, error_code, message }
}

impl VipClaimApi for KugouVipApi {
    fn month_records(&self) -> Result<VipHistory, String> {
        Ok(self.month_records_inner()?.1)
    }

    fn receive_one_day(&self, today: &str) -> Result<VipOpResult, String> {
        let root = self.call(
            "POST",
            "/youth/v1/recharge/receive_vip_listen_song",
            &[
                ("source_id", "90139".to_string()),
                ("receive_day", today.to_string()),
            ],
            None,
        )?;
        Ok(op_result(&promote_data(root)))
    }

    fn upgrade(&self, userid: &str) -> Result<VipOpResult, String> {
        let uid = if userid.is_empty() || userid == "0" {
            self.session.userid.clone()
        } else {
            userid.to_string()
        };
        let root = self.call(
            "POST",
            "/youth/v1/listen_song/upgrade_vip_reward",
            &[("kugouid", uid), ("ad_type", "1".to_string())],
            None,
        )?;
        Ok(op_result(&promote_data(root)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_from_value_handles_numeric_vip_type() {
        let v = serde_json::json!({"day": "2026-12-18", "vip_type": 1, "receive_vip": "1"});
        let r = record_from_value(&v);
        assert_eq!(r.day, "2026-12-18");
        assert_eq!(r.vip_type.as_deref(), Some("1"));
        assert_eq!(r.receive_vip, Some(1));
    }

    #[test]
    fn find_array_finds_nested_info() {
        let v = serde_json::json!({"status": 1, "info": {"list": [{"day": "x"}]}});
        let arr = find_array(&v, &["list", "info"]).unwrap();
        assert_eq!(arr.len(), 1);
    }

    #[test]
    fn promote_data_lifts_payload_and_backfills_status() {
        let root = serde_json::json!({"status": 1, "error_code": 0, "data": {"list": [{"day": "2026-12-18"}], "month": "2026-12"}});
        let p = promote_data(root);
        assert_eq!(p["status"], 1);
        assert_eq!(p["error_code"], 0);
        assert_eq!(p["list"].as_array().unwrap().len(), 1);
        assert_eq!(p["month"], "2026-12");

        // status 200 with its own inner status is accepted and keeps the inner status
        let root = serde_json::json!({"status": 200, "error_code": 0, "data": {"status": 1, "error_code": 0}});
        assert_eq!(promote_data(root)["status"], 1);

        // failures are passed through untouched
        let root = serde_json::json!({"status": 0, "error_code": 20010, "data": {"ignored": true}});
        let p = promote_data(root);
        assert_eq!(p["status"], 0);
        assert_eq!(p["error_code"], 20010);
        assert!(p.get("ignored").is_none());
    }

    #[test]
    fn op_result_reads_error_fields() {
        let r = op_result(&serde_json::json!({"status": 0, "error_code": 20010, "error_msg": "busy"}));
        assert_eq!(r.status, 0);
        assert_eq!(r.error_code, Some(20010));
        assert_eq!(r.message.as_deref(), Some("busy"));
    }
}
