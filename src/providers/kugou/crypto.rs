//! Minimal AES-128-CBC + RSA PKCS#1 v1.5 helpers needed for Kugou cloud
//! playlist deletion (`/v2/delete_list`). Mirrors e-cells' `kugou/crypto.rs`
//! playlist encryption path.

#![allow(deprecated)]

use std::time::{SystemTime, UNIX_EPOCH};

use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes256};
use base64::Engine;
use rsa::pkcs8::DecodePublicKey;
use rsa::RsaPublicKey;

use super::signer::md5_str;

const PUBLIC_LITE_RSA_KEY_PEM: &str = "-----BEGIN PUBLIC KEY-----\nMIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDECi0Np2UR87scwrvTr72L6oO01rBbbBPriSDFPxr3Z5syug0O24QyQO8bg27+0+4kBzTBTBOZ/WWU0WryL1JSXRTXLgFVxtzIY41Pe7lPOgsfTCn5kZcvKhYKJesKnnJDNr5/abvTGf+rHG3YRwsCHcQ08/q6ifSioBszvb3QiwIDAQAB\n-----END PUBLIC KEY-----";

const BLOCK_SIZE: usize = 16;

fn random_key_6() -> String {
    // 6 lowercase alphanumeric characters; seeded from time + pid (only used as a
    // temporary symmetric key transported encrypted inside `p`).
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15)
        ^ ((std::process::id() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut out = String::with_capacity(6);
    for _ in 0..6 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        out.push(CHARS[(seed as usize) % CHARS.len()] as char);
    }
    out
}

fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad = BLOCK_SIZE - (data.len() % BLOCK_SIZE);
    let mut out = data.to_vec();
    out.extend(std::iter::repeat_n(pad as u8, pad));
    out
}

fn pkcs7_unpad(data: &[u8]) -> Option<Vec<u8>> {
    let pad = *data.last()? as usize;
    if pad == 0 || pad > BLOCK_SIZE || pad > data.len() {
        return None;
    }
    Some(data[..data.len() - pad].to_vec())
}

fn cbc_encrypt<Aes>(data: &[u8], key: &[u8], iv: &[u8]) -> Vec<u8>
where
    Aes: BlockCipherEncrypt + KeyInit,
{
    let cipher = Aes::new(Array::from_slice(key));
    let iv_arr: [u8; BLOCK_SIZE] = iv[..BLOCK_SIZE].try_into().expect("IV 须为 16 字节");
    let padded = pkcs7_pad(data);
    let mut prev = iv_arr;
    let mut out = Vec::with_capacity(padded.len());
    for chunk in padded.chunks(BLOCK_SIZE) {
        let mut block: [u8; BLOCK_SIZE] = chunk.try_into().expect("块大小");
        for i in 0..BLOCK_SIZE {
            block[i] ^= prev[i];
        }
        cipher.encrypt_block(Array::from_mut_slice(&mut block));
        out.extend_from_slice(&block);
        prev = block;
    }
    out
}

fn cbc_decrypt<Aes>(cipher_data: &[u8], key: &[u8], iv: &[u8]) -> Option<Vec<u8>>
where
    Aes: BlockCipherDecrypt + KeyInit,
{
    if cipher_data.is_empty() || cipher_data.len() % BLOCK_SIZE != 0 {
        return None;
    }
    let cipher = Aes::new(Array::from_slice(key));
    let iv_arr: [u8; BLOCK_SIZE] = iv[..BLOCK_SIZE].try_into().ok()?;
    let mut prev = iv_arr;
    let mut out = Vec::with_capacity(cipher_data.len());
    for chunk in cipher_data.chunks(BLOCK_SIZE) {
        let ct: [u8; BLOCK_SIZE] = chunk.try_into().ok()?;
        let mut block = ct;
        cipher.decrypt_block(Array::from_mut_slice(&mut block));
        for i in 0..BLOCK_SIZE {
            block[i] ^= prev[i];
        }
        out.extend_from_slice(&block);
        prev = ct;
    }
    pkcs7_unpad(&out)
}

/// AES-128-CBC encrypt (base64) with a random 6-char key; returns
/// `(cipher_text, temp_key)`.
pub fn playlist_aes_encrypt(json: &str) -> (String, String) {
    let key = random_key_6();
    let md5k = md5_str(&key);
    let encrypt_key = &md5k[..16];
    let iv = &md5k[16..32];
    let cipher = cbc_encrypt::<Aes128>(json.as_bytes(), encrypt_key.as_bytes(), iv.as_bytes());
    (base64::engine::general_purpose::STANDARD.encode(cipher), key)
}

/// AES-128-CBC decrypt of base64 ciphertext using the plaintext temp key.
pub fn playlist_aes_decrypt(b64: &str, key: &str) -> Option<String> {
    let md5k = md5_str(key);
    let encrypt_key = &md5k[..16];
    let iv = &md5k[16..32];
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let plain = cbc_decrypt::<Aes128>(&bytes, encrypt_key.as_bytes(), iv.as_bytes())?;
    String::from_utf8(plain).ok()
}

/// AES-256-CBC decrypt (hex ciphertext, md5(temp_key) as key+iv) — used for
/// the encrypted response of `/v2/delete_list` if the server uses the standard
/// playlist key derivation variant.
pub fn aes256_decrypt_hex(hex_data: &str, key: &str) -> Option<String> {
    let md5k = md5_str(key);
    let iv = &md5k[md5k.len() - 16..];
    let cipher = hex::decode(hex_data.trim()).ok()?;
    let plain = cbc_decrypt::<Aes256>(&cipher, md5k.as_bytes(), iv.as_bytes())?;
    String::from_utf8(plain).ok()
}

fn rewrap_pem(pem: &str) -> String {
    let lines: Vec<&str> = pem.lines().collect();
    let header = lines.first().copied().unwrap_or("");
    let footer = lines.last().copied().unwrap_or("");
    let body: String = lines
        .iter()
        .skip(1)
        .take(lines.len().saturating_sub(2))
        .flat_map(|s| s.chars())
        .collect();
    let mut out = String::from(header);
    out.push('\n');
    for chunk in body.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(footer);
    out
}

/// Standard PKCS#1 v1.5 RSA encryption of `data` with the Lite public key;
/// returns lowercase hex (caller uppercases where required).
pub fn rsa_encrypt_pkcs1(data: &str) -> Result<String, String> {
    let pub_key = RsaPublicKey::from_public_key_pem(&rewrap_pem(PUBLIC_LITE_RSA_KEY_PEM))
        .map_err(|e| format!("解析 RSA 公钥失败: {e}"))?;
    let mut rng = rsa::rand_core::OsRng;
    let encrypted = pub_key
        .encrypt(&mut rng, rsa::Pkcs1v15Encrypt, data.as_bytes())
        .map_err(|e| format!("RSA 加密失败: {e}"))?;
    Ok(hex::encode(encrypted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_aes_roundtrip() {
        let json = r#"{"listid":42,"total_ver":0,"type":1}"#;
        let (cipher, key) = playlist_aes_encrypt(json);
        assert_eq!(playlist_aes_decrypt(&cipher, &key).as_deref(), Some(json));
        assert_eq!(key.len(), 6);
        assert!(playlist_aes_decrypt(&cipher, "wrong!").is_none());
    }

    #[test]
    fn rsa_pkcs1_is_128_byte_hex() {
        let out = rsa_encrypt_pkcs1(r#"{"aes":"abc","uid":"1","token":"t"}"#).unwrap();
        assert_eq!(out.len(), 256);
        assert!(out.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
