//! Kugou session / device identity (protocol study from e-cells' `kugou/session.rs`).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::signer::{calc_new_mid, md5_str};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KugouSession {
    pub userid: String,
    pub token: String,
    pub vip_type: String,
    pub vip_token: String,
    pub dfid: String,
    pub mid: String,
    pub uuid: String,
    pub t1: String,
    /// Optional extra identity used for the daily-claim dedupe key.
    pub session_id: String,
}

impl Default for KugouSession {
    fn default() -> Self {
        Self {
            userid: "0".into(),
            token: String::new(),
            vip_type: "0".into(),
            vip_token: String::new(),
            dfid: "-".into(),
            mid: "-".into(),
            uuid: "-".into(),
            t1: String::new(),
            session_id: String::new(),
        }
    }
}

impl KugouSession {
    pub fn is_logged_in(&self) -> bool {
        !self.userid.is_empty() && self.userid != "0" && !self.token.is_empty()
    }

    /// Load a session from a JSON file, allowing environment variables to fill
    /// in a logged-in session when no file exists. Returns `None` if neither
    /// source provides credentials.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        let mut session = if path.exists() {
            let text = fs::read_to_string(path).map_err(|e| format!("读取酷狗会话失败: {e}"))?;
            serde_json::from_str::<KugouSession>(&text).map_err(|e| format!("解析酷狗会话失败: {e}"))?
        } else {
            let userid = std::env::var("KUGOU_USERID").unwrap_or_default();
            let token = std::env::var("KUGOU_TOKEN").unwrap_or_default();
            if userid.is_empty() || token.is_empty() {
                return Ok(None);
            }
            KugouSession { userid, token, ..Default::default() }
        };
        if let Ok(v) = std::env::var("KUGOU_DFID") {
            if !v.is_empty() {
                session.dfid = v;
            }
        }
        session.normalize();
        Ok(Some(session))
    }

    pub fn normalize(&mut self) {
        if self.dfid.is_empty() {
            self.dfid = "-".into();
        }
        if self.mid.is_empty() || self.mid == "-" || self.mid.len() < 30 {
            // e-cells derives mid from the dfid; when dfid is still the "-" placeholder
            // the derived value is stable, which is fine for anonymous device identity.
            self.mid = calc_new_mid(&self.dfid);
        }
        if self.uuid.is_empty() || self.uuid == "-" {
            self.uuid = md5_str(&format!("{}{}", self.dfid, self.mid));
        }
        if self.vip_type.is_empty() {
            self.vip_type = "0".into();
        }
    }

    /// Persist the session JSON atomically with owner-only permissions (0600 on Unix).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建会话目录失败: {e}"))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| format!("序列化会话失败: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text).map_err(|e| format!("写入会话失败: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path).map_err(|e| format!("保存会话失败: {e}"))?;
        Ok(())
    }

    /// Write credentials returned by a login flow into this session.
    pub fn update_auth(&mut self, userid: &str, token: &str, vip_type: &str, vip_token: &str, t1: &str) {
        self.userid = userid.to_string();
        self.token = token.to_string();
        if !vip_type.is_empty() {
            self.vip_type = vip_type.to_string();
        }
        if !vip_token.is_empty() {
            self.vip_token = vip_token.to_string();
        }
        if !t1.is_empty() {
            self.t1 = t1.to_string();
        }
        self.normalize();
    }

    /// Identity used for dedupe: userid, then session id, then token.
    pub fn identity(&self) -> Option<String> {
        [self.userid.as_str(), self.session_id.as_str(), self.token.as_str()]
            .into_iter()
            .find(|s| !s.is_empty() && *s != "0")
            .map(str::to_owned)
    }
}

/// Example session template written next to the README so users know how to
/// connect a real account for the daily VIP claim.
pub const EXAMPLE_SESSION_JSON: &str = r#"{
  "userid": "你的酷狗 userid",
  "token": "你的酷狗 token",
  "dfid": "设备 dfid（可留空）",
  "vip_type": "0",
  "vip_token": "",
  "t1": ""
}"#;
