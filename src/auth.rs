//! Account / login abstraction (P1). MockAuth implements the complete offline
//! demo flows (QR, SMS code, e-mail/password); the same trait is the integration
//! point for a real Kugou login provider.

use serde::{Deserialize, Serialize};

use crate::domain::{User, VipInfo};
use crate::providers::kugou::session::KugouSession;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrKind {
    Kugou,
    Wechat,
}

#[derive(Debug, Clone)]
pub struct QrTicket {
    pub ticket: String,
    pub url: String,
    /// Optional QR matrix (true = dark module) for real login QR codes decoded
    /// from the upstream PNG; rendered in the terminal with half-block cells.
    pub matrix: Option<Vec<Vec<bool>>>,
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
    /// Present for real Kugou logins; carries userid/token/dfid/t1/... for the
    /// session file and authenticated requests.
    #[serde(default)]
    pub kugou: Option<KugouSession>,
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
        kugou: None,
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
        Ok(QrTicket { ticket, url, matrix: None })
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

/// Encode `text` as a QR code matrix (true = dark module) with low error
/// correction (the smallest symbol for a given payload). For the Kugou login
/// URL this yields a 37x37 grid, which fits an 80x24 terminal using half-block
/// cells plus a quiet zone.
pub fn qr_matrix_from_text(text: &str) -> Option<Vec<Vec<bool>>> {
    let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::L).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let mut out = Vec::with_capacity(width);
    for row in 0..width {
        let mut line = Vec::with_capacity(width);
        for col in 0..width {
            line.push(colors[row * width + col] == qrcode::Color::Dark);
        }
        out.push(line);
    }
    Some(out)
}

/// Decode a QR PNG (raw bytes or `data:image/...;base64,...` data URI) into its
/// exact module matrix (true = dark module, quiet zone cropped). The module size
/// is derived from the 7-module finder pattern column, so the QR grid is never
/// resampled/aliased and remains scannable.
pub fn qr_matrix_from_png_bytes(bytes: &[u8]) -> Option<Vec<Vec<bool>>> {
    let img = image::load_from_memory(bytes).ok()?.to_luma8();
    let (w, h) = img.dimensions();
    let dark = |x: u32, y: u32| img.get_pixel(x, y)[0] < 128;
    // bounding box of dark pixels
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            if dark(x, y) {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x > max_x || min_y > max_y {
        return None;
    }
    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;
    if bw < 15 || bh < 15 {
        return None;
    }
    // Top-left finder outer column: 7 dark modules, then a light separator.
    let mut run = 0u32;
    while min_y + run <= max_y && dark(min_x, min_y + run) {
        run += 1;
    }
    if run < 7 {
        return None;
    }
    let module_px = run as f32 / 7.0;
    let n_x = (bw as f32 / module_px).round() as usize;
    let n_y = (bh as f32 / module_px).round() as usize;
    if n_x < 21 || n_y < 21 || n_x > 177 || n_x != n_y {
        return None;
    }
    let n = n_x;
    if n % 4 != 1 {
        return None; // valid QR sizes are 21, 25, 29, 33, 37, ...
    }
    let mut out = Vec::with_capacity(n);
    for row in 0..n {
        let cy = min_y as f32 + (row as f32 + 0.5) * bh as f32 / n as f32;
        let mut line = Vec::with_capacity(n);
        for col in 0..n {
            let cx = min_x as f32 + (col as f32 + 0.5) * bw as f32 / n as f32;
            let x = (cx.floor() as u32).min(max_x);
            let y = (cy.floor() as u32).min(max_y);
            line.push(dark(x, y));
        }
        out.push(line);
    }
    Some(out)
}

pub fn qr_matrix_from_data_uri(uri: &str) -> Option<Vec<Vec<bool>>> {
    use base64::Engine;
    let b64 = uri.split(",").nth(1).unwrap_or(uri);
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    qr_matrix_from_png_bytes(&bytes)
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
        let expired = QrTicket { ticket: "expired-x".into(), url: String::new(), matrix: None };
        assert!(matches!(auth.poll_qr(&expired).unwrap(), QrPoll::Expired));
        let rows = pseudo_qr_rows("seed", 21);
        assert_eq!(rows.len(), 21);
        assert_eq!(rows, pseudo_qr_rows("seed", 21));
        assert!(rows[0].starts_with("██████████████")); // finder top row
    }

    #[test]
    fn qr_png_decodes_exact_module_matrix() {
        use image::{ImageBuffer, Luma};
        // Synthesize a 21-module QR-like grid scaled 4 px per module: dark outer
        // border, light separator and a dark centre block; the top-left finder
        // column is exactly 7 modules tall so the detector can recover 21x21.
        let modules = 21usize;
        let scale = 4usize;
        let px = (modules * scale) as u32;
        let finder = |x: usize, y: usize| -> bool {
            x == 0 || y == 0 || x == 6 || y == 6 || ((2..=4).contains(&x) && (2..=4).contains(&y))
        };
        let is_dark_module = |mx: usize, my: usize| -> bool {
            if mx < 7 && my < 7 { return finder(mx, my); }
            if mx >= 14 && my < 7 { return finder(mx - 14, my); }
            if mx < 7 && my >= 14 { return finder(mx, my - 14); }
            if mx == 0 || my == 0 || mx == 20 || my == 20 { return false; }
            (mx * 3 + my * 5) % 7 < 3
        };
        let img: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_fn(px, px, |x, y| {
            let mx = (x as usize) / scale;
            let my = (y as usize) / scale;
            if is_dark_module(mx, my) { Luma([0u8]) } else { Luma([255u8]) }
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let m = qr_matrix_from_png_bytes(&png).expect("detect modules");
        assert_eq!(m.len(), modules);
        assert_eq!(m[0].len(), modules);
        for my in 0..modules {
            for mx in 0..modules {
                assert_eq!(m[my][mx], is_dark_module(mx, my), "module ({mx},{my})");
            }
        }
        assert!(qr_matrix_from_png_bytes(b"not an image").is_none());
    }

    #[test]
    fn qr_text_encoding_fits_compact_terminal() {
        let text = "https://h5.kugou.com/apps/loginQRCode/html/index.html?appid=3116&qrcode=8a4c52770568b5fd0330d2bab8a0c5601001";
        let m = qr_matrix_from_text(text).expect("encode QR");
        assert_eq!(m.len(), 37, "Kugou login URL should fit a 37x37 (v5-L) symbol");
        assert!(m.iter().all(|r| r.len() == 37));
        // finder pattern: top-left 7x7 has dark outer ring and dark 3x3 core
        assert!(m[0][0] && m[0][6] && m[6][0] && m[3][3] && !m[1][1]);
        assert!(!m[7][7], "separator around finder pattern is light");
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
