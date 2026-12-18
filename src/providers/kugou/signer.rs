//! Kugou request signing primitives (protocol study from e-cells' `kugou/signer.rs`).
//!
//! Default signature: `md5(salt + sorted(k=v, no separator) + body + salt)`,
//! lowercase hex, passed as the `signature` query parameter.

use std::collections::BTreeMap;

use md5::{Digest, Md5};

pub const APP_ID: &str = "3116";
pub const CLIENT_VER: &str = "11440";
pub const LITE_SALT: &str = "LnT6xpN3khm36zse0QzvmgTZ3waWdRSA";
pub const USER_AGENT: &str = "Android15-1070-11083-46-0-DiscoveryDRADProtocol-wifi";
pub const DEFAULT_GATEWAY: &str = "https://gateway.kugou.com";
pub const KG_RC: &str = "1";
pub const KG_THASH: &str = "5d816a0";
pub const KG_REC: &str = "1";
pub const KG_RF: &str = "B9EDA08A64250DEFFBCADDEE00F8F25F";

/// Lowercase hex MD5. Empty input maps to empty output (same quirk as the
/// reference implementation's `KgUtils.Md5`).
pub fn md5_str(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut hasher = Md5::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// Derive `mid` from a dfid/guid: md5(guid) interpreted as a 128-bit decimal.
pub fn calc_new_mid(guid: &str) -> String {
    let hex = md5_str(guid);
    if hex.is_empty() {
        return "0".into();
    }
    u128::from_str_radix(&hex, 16)
        .map(|v| v.to_string())
        .unwrap_or_else(|_| "0".into())
}

/// `md5(salt + sorted "k=v" concatenated without separators + body + salt)`.
pub fn calc_signature(params: &BTreeMap<String, String>, body: &str) -> String {
    let mut buf = String::with_capacity(64 + params.len() * 24 + body.len());
    buf.push_str(LITE_SALT);
    for (k, v) in params {
        buf.push_str(k);
        buf.push('=');
        buf.push_str(v);
    }
    buf.push_str(body);
    buf.push_str(LITE_SALT);
    md5_str(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_md5_quirk() {
        assert_eq!(md5_str(""), "");
        assert_eq!(md5_str("abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn mid_is_decimal_u128() {
        let mid = calc_new_mid("somereald5");
        assert!(mid.chars().all(|c| c.is_ascii_digit()));
        assert!(!mid.is_empty());
    }

    #[test]
    fn signature_matches_hand_computation() {
        let mut p = BTreeMap::new();
        p.insert("b".to_string(), "2".to_string());
        p.insert("a".to_string(), "1".to_string());
        // sorted: a=1b=2 ; signature = md5(salt + "a=1b=2" + body + salt)
        let expected = md5_str(&format!("{LITE_SALT}a=1b=2{LITE_SALT}"));
        assert_eq!(calc_signature(&p, ""), expected);
        let with_body = md5_str(&format!("{LITE_SALT}a=1b=2{{\"x\":1}}{LITE_SALT}"));
        assert_eq!(calc_signature(&p, "{\"x\":1}"), with_body);
    }
}
