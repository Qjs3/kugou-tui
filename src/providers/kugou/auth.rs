//! Real Kugou QR login (web endpoints, signed with the Web signature).
//!
//! - `GET https://login-user.kugou.com/v2/qrcode` -> `{qrcode, qrcode_img}`
//! - `GET https://login-user.kugou.com/v2/get_userinfo_qrcode?qrcode=<key>`:
//!   `status` in data: 1 waiting, 2 scanned, 4 confirmed (with token/userid).
//!
//! The returned QR PNG is decoded into a module matrix and rendered in the
//! terminal with half-block cells so the user can scan it with the Kugou app.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::client::{KgRequest, KugouClient, SigType};
use super::session::KugouSession;
use crate::auth::{qr_matrix_from_data_uri, AuthBackend, AuthSession, QrKind, QrPoll, QrTicket};
use crate::domain::{User, VipInfo};

const WEB_HOST: &str = "https://login-user.kugou.com";

pub struct KugouAuthBackend {
    client: KugouClient,
    session: Arc<Mutex<KugouSession>>,
    session_path: PathBuf,
}

impl KugouAuthBackend {
    pub fn new(session: Arc<Mutex<KugouSession>>, session_path: PathBuf) -> Self {
        Self { client: KugouClient::new(), session, session_path }
    }

    fn current_session(&self) -> KugouSession {
        self.session.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

fn val_to_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

impl AuthBackend for KugouAuthBackend {
    fn id(&self) -> &'static str {
        "kugou"
    }

    fn begin_qr(&self, kind: QrKind) -> Result<QrTicket, String> {
        if kind != QrKind::Kugou {
            return Err("暂只支持酷狗扫码登录；微信扫码登录暂未启用".into());
        }
        let req = KgRequest::get("/v2/qrcode")
            .base_url(WEB_HOST)
            .param("appid", "1001")
            .param("clientver", "11040")
            .param("type", "1")
            .param("plat", "4")
            .param("srcappid", "2919")
            .param("qrcode_txt", "https://h5.kugou.com/apps/loginQRCode/html/index.html?appid=3116&")
            .sig(SigType::Web);
        let session = self.current_session();
        let v = self.client.send(&session, &req)?;
        let qrcode = val_to_string(v.get("qrcode"));
        if qrcode.is_empty() {
            let code = v.get("error_code").and_then(Value::as_i64).unwrap_or(-1);
            let msg = val_to_string(v.get("error_msg"));
            return Err(format!("获取登录二维码失败（error_code={code} {msg}）"));
        }
        let img = val_to_string(v.get("qrcode_img"));
        // Encode the login URL ourselves at ECC L -> 37x37 modules (19 terminal
        // rows with half blocks), which fits an 80x24 terminal with quiet zone.
        // Fall back to the upstream PNG if local encoding ever fails.
        let qr_text = format!(
            "https://h5.kugou.com/apps/loginQRCode/html/index.html?appid=3116&qrcode={qrcode}"
        );
        let matrix = crate::auth::qr_matrix_from_text(&qr_text).or_else(|| qr_matrix_from_data_uri(&img));
        Ok(QrTicket {
            ticket: qrcode,
            url: "使用酷狗 App 扫描二维码并在手机上确认登录".into(),
            matrix,
        })
    }

    fn poll_qr(&self, ticket: &QrTicket) -> Result<QrPoll, String> {
        if ticket.ticket.is_empty() {
            return Ok(QrPoll::Expired);
        }
        let req = KgRequest::get("/v2/get_userinfo_qrcode")
            .base_url(WEB_HOST)
            .param("plat", "4")
            .param("appid", "3116")
            .param("srcappid", "2919")
            .param("qrcode", &ticket.ticket)
            .sig(SigType::Web);
        let session = self.current_session();
        let v = self.client.send(&session, &req)?;
        let token = val_to_string(v.get("token"));
        let userid = val_to_string(v.get("userid"));
        let qr_status = v.get("status").and_then(Value::as_i64).unwrap_or(0);
        // Confirmed: upstream returns status=4 with token + userid.
        if !token.is_empty() && !userid.is_empty() && userid != "0" {
            let vip_type = val_to_string(v.get("vip_type"));
            let vip_token = val_to_string(v.get("vip_token"));
            let t1 = val_to_string(v.get("t1"));
            let mut new_session = session.clone();
            new_session.update_auth(&userid, &token, &vip_type, &vip_token, &t1);
            if let Ok(mut g) = self.session.lock() {
                *g = new_session.clone();
            }
            if let Err(e) = new_session.save(&self.session_path) {
                tracing::warn!("save kugou session failed: {e}");
            }
            let nickname = {
                let n = val_to_string(v.get("nickname"));
                if n.is_empty() {
                    let tail: String = userid.chars().rev().take(4).collect::<String>().chars().rev().collect();
                    format!("酷狗用户{tail}")
                } else {
                    n
                }
            };
            let pic = val_to_string(v.get("pic"));
            let is_vip = !vip_type.is_empty() && vip_type != "0";
            let user = User {
                id: userid.clone(),
                nickname,
                avatar: if pic.is_empty() { None } else { Some(pic) },
                login_kind: "kugou_qr".into(),
                is_guest: false,
                vip: VipInfo {
                    is_vip,
                    label: if is_vip { format!("酷狗 VIP（vip_type={vip_type}）") } else { "普通用户".into() },
                    expires_at: None,
                    daily_claimed_today: false,
                },
            };
            return Ok(QrPoll::Confirmed(AuthSession { user, token, kugou: Some(new_session) }));
        }
        match qr_status {
            0 => Ok(QrPoll::Expired),
            2 => Ok(QrPoll::Scanned),
            _ => Ok(QrPoll::Waiting),
        }
    }

    fn send_sms(&self, _phone: &str) -> Result<String, String> {
        Err("真实酷狗短信登录暂未启用（协议含 AES/RSA 设备加密），请使用扫码登录".into())
    }

    fn login_sms(&self, _phone: &str, _code: &str) -> Result<AuthSession, String> {
        Err("真实酷狗短信登录暂未启用，请使用扫码登录".into())
    }

    fn login_email(&self, _email: &str, _password: &str) -> Result<AuthSession, String> {
        Err("真实酷狗邮箱登录暂未启用，请使用扫码登录".into())
    }
}
