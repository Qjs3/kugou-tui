//! General Kugou HTTP transport: default parameters, signatures (Default / Web
//! / V5), anti-risk headers, response `data` promotion. Modeled on e-cells'
//! `kugou/transport.rs`, `request.rs` and `signer.rs`.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::Value;

use super::session::KugouSession;
use super::signer::*;

const QUERY_SET: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SigType {
    #[default]
    Default,
    /// Web (QR login): md5(webSalt + sorted params + webSalt), no body.
    Web,
    /// Default signature + extra `key` = md5(hash + V5KeySalt + AppId + mid + userid).
    V5,
}

#[derive(Debug, Clone)]
pub struct KgRequest {
    pub method: &'static str,
    pub path: String,
    pub params: BTreeMap<String, String>,
    pub body: Option<Value>,
    /// Raw string body (used by a few endpoints such as playlist deletion).
    pub raw_body: Option<String>,
    pub sig: SigType,
    pub router: Option<String>,
    pub base_url: Option<String>,
    pub clear_default_params: bool,
    pub dfid_override: Option<String>,
    pub headers: Vec<(String, String)>,
}

impl KgRequest {
    pub fn get(path: impl Into<String>) -> Self {
        Self {
            method: "GET",
            path: path.into(),
            params: BTreeMap::new(),
            body: None,
            raw_body: None,
            sig: SigType::Default,
            router: None,
            base_url: None,
            clear_default_params: false,
            dfid_override: None,
            headers: Vec::new(),
        }
    }
    pub fn post_json(path: impl Into<String>, body: Value) -> Self {
        let mut r = Self::get(path);
        r.method = "POST";
        r.body = Some(body);
        r
    }
    pub fn raw_body(mut self, raw: impl Into<String>) -> Self {
        self.method = "POST";
        self.raw_body = Some(raw.into());
        self
    }
    pub fn param(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.params.insert(k.into(), v.into());
        self
    }
    pub fn sig(mut self, sig: SigType) -> Self {
        self.sig = sig;
        self
    }
    pub fn router(mut self, r: impl Into<String>) -> Self {
        self.router = Some(r.into());
        self
    }
    pub fn base_url(mut self, b: impl Into<String>) -> Self {
        self.base_url = Some(b.into());
        self
    }
    pub fn clear_defaults(mut self) -> Self {
        self.clear_default_params = true;
        self
    }
    pub fn dfid_override(mut self, dfid: impl Into<String>) -> Self {
        self.dfid_override = Some(dfid.into());
        self
    }
    pub fn header(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

#[derive(Clone)]
pub struct KugouClient {
    agent: ureq::Agent,
}

impl Default for KugouClient {
    fn default() -> Self {
        Self::new()
    }
}

impl KugouClient {
    pub fn new() -> Self {
        Self { agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).build() }
    }

    /// Send a signed request and return the (data-promoted) JSON response.
    /// Business failures (status != 1) are returned as `Ok(root)` so callers
    /// can inspect `status` / `error_code`; only transport / parse errors are `Err`.
    pub fn send(&self, session: &KugouSession, req: &KgRequest) -> Result<Value, String> {
        let bytes = self.execute_bytes(session, req)?;
        let text = String::from_utf8_lossy(&bytes);
        let root: Value = serde_json::from_str(&text).map_err(|e| {
            format!("响应不是合法 JSON: {e}（{}）", text.chars().take(120).collect::<String>())
        })?;
        Ok(promote_data(root))
    }

    /// Like [`Self::send`] but returns the undecoded response bytes (some
    /// endpoints, e.g. playlist deletion, return AES-encrypted binary data).
    pub fn send_raw_bytes(&self, session: &KugouSession, req: &KgRequest) -> Result<Vec<u8>, String> {
        self.execute_bytes(session, req)
    }

    pub fn send_raw(&self, session: &KugouSession, req: &KgRequest) -> Result<String, String> {
        let bytes = self.execute_bytes(session, req)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn execute_bytes(&self, session: &KugouSession, req: &KgRequest) -> Result<Vec<u8>, String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0).to_string();
        let dfid = req.dfid_override.clone().unwrap_or_else(|| {
            if session.dfid.trim().is_empty() { "-".into() } else { session.dfid.clone() }
        });
        let mid = calc_new_mid(&dfid);
        let uuid = md5_str(&format!("{dfid}{mid}"));
        let userid = session.userid.clone();
        let token = session.token.clone();

        let mut merged = req.params.clone();
        if !req.clear_default_params {
            merged.entry("appid".into()).or_insert_with(|| APP_ID.into());
            merged.entry("clientver".into()).or_insert_with(|| CLIENT_VER.into());
            merged.entry("dfid".into()).or_insert_with(|| dfid.clone());
            merged.entry("mid".into()).or_insert_with(|| mid.clone());
            merged.entry("uuid".into()).or_insert_with(|| uuid.clone());
            merged.entry("userid".into()).or_insert_with(|| userid.clone());
            merged.entry("clienttime".into()).or_insert_with(|| now.clone());
            if !token.is_empty() {
                merged.entry("token".into()).or_insert_with(|| token.clone());
            }
        }
        if req.sig == SigType::V5 {
            if let Some(hash) = merged.get("hash").cloned() {
                let pm = merged.get("mid").cloned().unwrap_or_else(|| mid.clone());
                let pu = merged.get("userid").cloned().unwrap_or_else(|| userid.clone());
                merged.insert("key".into(), calc_v5_key(&hash, &pu, &pm));
            }
        }
        let body_str = if let Some(raw) = &req.raw_body {
            raw.clone()
        } else {
            req.body.as_ref().map(|b| serde_json::to_string(b).unwrap_or_default()).unwrap_or_default()
        };
        let signature = match req.sig {
            SigType::Web => calc_web_signature(&merged),
            SigType::Default | SigType::V5 => calc_signature(&merged, &body_str),
        };
        merged.insert("signature".into(), signature);

        let query = merged
            .iter()
            .map(|(k, v)| format!("{}={}", utf8_percent_encode(k, QUERY_SET), utf8_percent_encode(v, QUERY_SET)))
            .collect::<Vec<_>>()
            .join("&");
        let base = req.base_url.clone().unwrap_or_else(|| DEFAULT_GATEWAY.to_string());
        let url = format!("{}/{}?{}", base.trim_end_matches('/'), req.path.trim_start_matches('/'), query);

        let call = |r: ureq::Request| -> ureq::Request {
            let mut r = r
                .set("User-Agent", USER_AGENT)
                .set("dfid", &dfid)
                .set("mid", &mid)
                .set("clienttime", &now)
                .set("kg-rc", KG_RC)
                .set("kg-thash", KG_THASH)
                .set("kg-rec", KG_REC)
                .set("kg-rf", KG_RF)
                .set(
                    "Cookie",
                    &format!(
                        "userid={}; token={}; vip_type={}; vip_token={}",
                        session.userid, session.token, session.vip_type, session.vip_token
                    ),
                );
            if let Some(router) = &req.router {
                r = r.set("x-router", router);
            }
            for (k, v) in &req.headers {
                r = r.set(k, v);
            }
            r
        };
        let result = if req.method.eq_ignore_ascii_case("POST") {
            let r = call(self.agent.post(&url)).set("Content-Type", "application/json");
            if body_str.is_empty() && req.raw_body.is_none() { r.call() } else { r.send_string(&body_str) }
        } else {
            call(self.agent.get(&url)).call()
        };
        let resp = match result {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                return Err(format!("HTTP {code}: {}", text.chars().take(160).collect::<String>()));
            }
            Err(e) => return Err(format!("网络请求失败: {e}")),
        };
        let mut bytes = Vec::new();
        use std::io::Read;
        let mut reader = resp.into_reader();
        reader.read_to_end(&mut bytes).map_err(|e| format!("读取响应失败: {e}"))?;
        Ok(bytes)
    }
}

/// Mirror of e-cells' `KgApiResponseParser.Parse`: on success (status 1 or 200
/// and error_code 0/absent), lift `data` and backfill status/error_code when the
/// lifted object lacks them. Business failures are returned unchanged.
pub fn promote_data(root: Value) -> Value {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promote_data_lifts_and_backfills() {
        let r = promote_data(serde_json::json!({"status":1,"error_code":0,"data":{"lists":[1,2],"total":2}}));
        assert_eq!(r["lists"].as_array().unwrap().len(), 2);
        assert_eq!(r["status"], 1);
        assert_eq!(r["error_code"], 0);
        // failure untouched
        let f = promote_data(serde_json::json!({"status":0,"error_code":20010,"data":null}));
        assert_eq!(f["status"], 0);
        assert_eq!(f["error_code"], 20010);
        // nested status preserved (QR check waiting: data.status=1; success: data.status=4)
        let q = promote_data(serde_json::json!({"status":1,"error_code":0,"data":{"status":4,"token":"t","userid":"42"}}));
        assert_eq!(q["status"], 4);
        assert_eq!(q["token"], "t");
        assert_eq!(q["userid"], "42");
    }

    #[test]
    fn client_hits_local_fixture_with_signed_query() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let cap2 = captured.clone();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            *cap2.lock().unwrap() = line;
            let body = r#"{"status":1,"error_code":0,"data":{"lists":[{"FileHash":"abc"}],"total":1}}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let client = KugouClient::new();
        let session = KugouSession { userid: "42".into(), token: "tok".into(), ..Default::default() };
        let req = KgRequest::get("/v3/search/song").base_url(format!("http://{addr}")).param("keyword", "夜航").router("complexsearch.kugou.com");
        let v = client.send(&session, &req).unwrap();
        assert_eq!(v["lists"][0]["FileHash"], "abc");
        assert_eq!(v["status"], 1);
        handle.join().unwrap();
        let request_line = captured.lock().unwrap().clone();
        assert!(request_line.starts_with("GET /v3/search/song?"));
        assert!(request_line.contains("keyword=%E5%A4%9C%E8%88%AA"));
        assert!(request_line.contains("signature="));
        assert!(request_line.contains("appid=3116"));
        assert!(request_line.contains("userid=42") && request_line.contains("token=tok"));
    }
}
