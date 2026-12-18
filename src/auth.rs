//! Account / login abstraction (P1). MockAuth implements the complete offline
//! demo flows (QR, SMS code, e-mail/password); the same trait is the integration
//! point for a real Kugou login provider.

use serde::{Deserialize, Serialize};

use crate::domain::{User, VipInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrKind {
    Kugou,
    Wechat,
}

#[derive(Debug, Clone)]
pub struct QrTicket {
    pub ticket: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub enum QrPoll {
    Waiting,
    Scanned,
    Confirmed(AuthSession),
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthState {
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub provider: String,
}

impl AuthState {
    pub fn is_logged_in(&self) -> bool {
        self.user.is_some()
    }
    pub fn nickname(&self) -> String {
        self.user.as_ref().map(|u| u.nickname.clone()).unwrap_or_else(|| "未登录".into())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthSession {
    pub user: User,
    pub token: String,
}

pub trait AuthBackend: Send + Sync {
    fn id(&self) -> &'static str;
    fn begin_qr(&self, kind: QrKind) -> Result<QrTicket, String>;
    fn poll_qr(&self, ticket: &QrTicket) -> Result<QrPoll, String>;
    fn send_sms(&self, phone: &str) -> Result<String, String>;
    fn login_sms(&self, phone: &str, code: &str) -> Result<AuthSession, String>;
    fn login_email(&self, email: &str, password: &str) -> Result<AuthSession, String>;
}

/// Offline demo auth backend. QR codes are deterministic pseudo-QR patterns
/// (not scannable); pressing Enter simulates a successful scan. SMS uses the
/// fixed demo code `123456` (returned by `send_sms`).
#[derive(Debug, Default, Clone)]
pub struct MockAuth;

pub const MOCK_SMS_CODE: &str = "123456";

fn hash_hex(s: &str) -> String {
    // FNV-1a 64-bit, rendered as hex (only for stable mock ids)
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn mock_session(kind: &str, nickname: &str, ident: &str) -> AuthSession {
    AuthSession {
        user: User {
            id: format!("mock_{}", &hash_hex(ident)[..12]),
            nickname: nickname.to_string(),
            avatar: None,
            login_kind: kind.to_string(),
            is_guest: false,
            vip: VipInfo { is_vip: true, label: "概念版 VIP（演示）".into(), expires_at: None, daily_claimed_today: false },
        },
        token: format!("mock-token-{}", hash_hex(ident)),
    }
}

/// Deterministic pseudo-QR grid for terminal display: returns rows of `##`/`  `
/// blocks (2 chars per module) with the three finder squares in the corners.
pub fn pseudo_qr_rows(seed: &str, size: usize) -> Vec<String> {
    let size = size.max(11);
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let mut grid = vec![vec![false; size]; size];
    let mut next = || {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
        h
    };
    // finder patterns (7x7 with border and 3x3 core)
    let draw_finder = |ox: usize, oy: usize, g: &mut Vec<Vec<bool>>| {
        for y in 0..7 {
            for x in 0..7 {
                let border = x == 0 || y == 0 || x == 6 || y == 6;
                let core = (2..=4).contains(&x) && (2..=4).contains(&y);
                g[oy + y][ox + x] = border || core;
            }
        }
    };
    draw_finder(0, 0, &mut grid);
    draw_finder(size - 7, 0, &mut grid);
    draw_finder(0, size - 7, &mut grid);
    for y in 0..size {
        for x in 0..size {
            let reserved = (x < 8 && y < 8) || (x >= size - 8 && y < 8) || (x < 8 && y >= size - 8);
            if !reserved {
                grid[y][x] = next() & 1 == 1;
            }
        }
    }
    grid.iter()
        .map(|row| row.iter().map(|b| if *b { "██" } else { "  " }).collect::<String>())
        .collect()
}

impl AuthBackend for MockAuth {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn begin_qr(&self, kind: QrKind) -> Result<QrTicket, String> {
        let provider = match kind {
            QrKind::Kugou => "kugou",
            QrKind::Wechat => "wechat",
        };
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let ticket = format!("mock-{provider}-{nonce:x}");
        let url = format!("https://kgm.mock.invalid/login/{provider}?ticket={ticket}");
        Ok(QrTicket { ticket, url })
    }

    fn poll_qr(&self, ticket: &QrTicket) -> Result<QrPoll, String> {
        if ticket.ticket.starts_with("expired") {
            return Ok(QrPoll::Expired);
        }
        // Mock: the "scan + confirm" happens synchronously when Enter is pressed.
        let (kind, name) = if ticket.ticket.contains("wechat") {
            ("mock_qr_wechat", "微信演示用户")
        } else {
            ("mock_qr_kugou", "酷狗演示用户")
        };
        Ok(QrPoll::Confirmed(mock_session(kind, name, &ticket.ticket)))
    }

    fn send_sms(&self, phone: &str) -> Result<String, String> {
        let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() < 6 {
            return Err("请输入至少 6 位手机号".into());
        }
        Ok(format!("验证码已发送至 {}（演示验证码：{MOCK_SMS_CODE}）", mask_phone(&digits)))
    }

    fn login_sms(&self, phone: &str, code: &str) -> Result<AuthSession, String> {
        let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() < 6 {
            return Err("请输入至少 6 位手机号".into());
        }
        if code.trim() != MOCK_SMS_CODE {
            return Err(format!("验证码不正确（演示验证码为 {MOCK_SMS_CODE}）"));
        }
        Ok(mock_session("mock_sms", &format!("手机用户{}", &digits[digits.len() - 4..]), &digits))
    }

    fn login_email(&self, email: &str, password: &str) -> Result<AuthSession, String> {
        let email = email.trim();
        if !email.contains('@') || email.starts_with('@') || email.ends_with('@') {
            return Err("请输入合法的邮箱地址".into());
        }
        if password.chars().count() < 4 {
            return Err("密码至少需要 4 位".into());
        }
        let prefix = email.split('@').next().unwrap_or("user");
        Ok(mock_session("mock_email", prefix, &email.to_lowercase()))
    }
}

fn mask_phone(digits: &str) -> String {
    if digits.len() >= 7 {
        format!("{}****{}", &digits[..3], &digits[digits.len() - 4..])
    } else {
        digits.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_flow_confirms_and_pseudo_qr_is_deterministic() {
        let auth = MockAuth;
        let t = auth.begin_qr(QrKind::Kugou).unwrap();
        assert!(t.ticket.starts_with("mock-kugou-"));
        assert!(t.url.contains(&t.ticket));
        match auth.poll_qr(&t).unwrap() {
            QrPoll::Confirmed(s) => {
                assert_eq!(s.user.login_kind, "mock_qr_kugou");
                assert!(s.user.vip.is_vip);
                assert!(!s.token.is_empty());
            }
            other => panic!("unexpected poll: {other:?}"),
        }
        let expired = QrTicket { ticket: "expired-x".into(), url: String::new() };
        assert!(matches!(auth.poll_qr(&expired).unwrap(), QrPoll::Expired));
        let rows = pseudo_qr_rows("seed", 21);
        assert_eq!(rows.len(), 21);
        assert_eq!(rows, pseudo_qr_rows("seed", 21));
        assert!(rows[0].starts_with("██████████████")); // finder top row
    }

    #[test]
    fn sms_flow_validates_phone_and_code() {
        let auth = MockAuth;
        assert!(auth.send_sms("123").is_err());
        let hint = auth.send_sms("13800138000").unwrap();
        assert!(hint.contains("138****8000") && hint.contains(MOCK_SMS_CODE));
        assert!(auth.login_sms("13800138000", "000000").is_err());
        let s = auth.login_sms("13800138000", MOCK_SMS_CODE).unwrap();
        assert_eq!(s.user.login_kind, "mock_sms");
        assert_eq!(s.user.nickname, "手机用户8000");
        // same phone -> deterministic identity
        assert_eq!(s.user.id, auth.login_sms("13800138000", MOCK_SMS_CODE).unwrap().user.id);
    }

    #[test]
    fn email_flow_validates_inputs() {
        let auth = MockAuth;
        assert!(auth.login_email("not-an-email", "pass").is_err());
        assert!(auth.login_email("a@b.com", "123").is_err());
        let s = auth.login_email("alice@example.com", "secret").unwrap();
        assert_eq!(s.user.nickname, "alice");
        assert_eq!(s.user.login_kind, "mock_email");
        assert_eq!(s.user.id, auth.login_email("ALICE@example.com", "other").unwrap().user.id);
    }
}
