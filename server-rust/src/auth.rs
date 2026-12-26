//! Port 1:1 dari lib/auth.ts — primitif keamanan sesi & secret key.
//! Semua fungsi publik dipakai lintas modul (auth routes, users, proxy).

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use once_cell::sync::OnceCell;
use rand::RngCore;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::error::ApiError;
use crate::types::{PublicUserRecord, RegisteredUserInternal, SessionTokenPayload};

static SIGNING_SECRET: OnceCell<String> = OnceCell::new();

pub const DEFAULT_ADMIN_EMAIL: &str = "arthanusantarakonsultan@gmail.com";

fn b64url_encode(bytes: &[u8]) -> String {
    let mut s = B64URL.encode(bytes);
    // base64 URL engine tanpa pad; samakan perilaku Node (buang '=')
    while s.ends_with('=') {
        s.pop();
    }
    s
}

fn b64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut s = input.replace('-', "+").replace('_', "/");
    let pad = (4 - (s.len() % 4)) % 4;
    for _ in 0..pad {
        s.push('=');
    }
    base64::engine::general_purpose::STANDARD.decode(s.as_bytes()).ok()
}

fn hmac_sha256(secret: &str, data: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// Memuat/membuat signing secret — port getSigningSecret().
pub fn get_signing_secret(config: &Config) -> Result<&'static String, ApiError> {
    if let Some(s) = SIGNING_SECRET.get() {
        return Ok(s);
    }
    let env_secret = std::env::var("SESSION_SIGNING_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let is_production = config.is_production();

    let resolved = if is_production {
        match env_secret {
            Some(s) if s.len() >= 32 => s,
            Some(s) if !s.is_empty() => {
                return Err(ApiError::internal(
                    "SESSION_SIGNING_SECRET minimal harus 32 karakter di lingkungan produksi.",
                ))
            }
            _ => {
                if let Ok(existing) = std::fs::read_to_string(&config.signing_key_file) {
                    let trimmed = existing.trim().to_string();
                    if trimmed.len() >= 32 {
                        trimmed
                    } else {
                        return Err(ApiError::internal(
                            "SESSION_SIGNING_SECRET wajib dikonfigurasi di produksi (NODE_ENV=production).",
                        ));
                    }
                } else {
                    return Err(ApiError::internal(
                        "SESSION_SIGNING_SECRET wajib dikonfigurasi di produksi (NODE_ENV=production).",
                    ));
                }
            }
        }
    } else {
        match env_secret {
            Some(s) if s.len() >= 16 => s,
            _ => {
                // dev: baca/buat file key persisten
                if let Ok(existing) = std::fs::read_to_string(&config.signing_key_file) {
                    let trimmed = existing.trim().to_string();
                    if trimmed.len() >= 32 {
                        trimmed
                    } else {
                        generate_and_write_key(&config.signing_key_file)?
                    }
                } else {
                    if let Some(parent) = config.signing_key_file.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    generate_and_write_key(&config.signing_key_file)?
                }
            }
        }
    };

    let _ = SIGNING_SECRET.set(resolved);
    Ok(SIGNING_SECRET.get().expect("secret set"))
}

fn generate_and_write_key(path: &std::path::Path) -> Result<String, ApiError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let generated = hex::encode(bytes);
    // 0600: signing key adalah secret utama untuk menandai token sesi.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| ApiError::internal("Gagal membaca atau menyimpan signing key persisten. Konfigurasikan SESSION_SIGNING_SECRET."))?;
    file.write_all(generated.as_bytes())
        .map_err(|_| ApiError::internal("Gagal membaca atau menyimpan signing key persisten. Konfigurasikan SESSION_SIGNING_SECRET."))?;
    let _ = file.sync_all();
    Ok(generated)
}

/// Port signSessionToken(): header {"alg":"HS256","typ":"JWT"} + payload.
pub fn sign_session_token(
    secret: &str,
    sub: &str,
    role: &str,
    tv: i64,
    ttl_ms: i64,
) -> String {
    let now = chrono::Utc::now().timestamp_millis();
    let header = json!({"alg": "HS256", "typ": "JWT"});
    let body = json!({
        "sub": sub,
        "role": role,
        "tv": tv,
        "iat": now,
        "exp": now + ttl_ms,
    });
    let header_b64 = b64url_encode(header.to_string().as_bytes());
    let body_b64 = b64url_encode(body.to_string().as_bytes());
    let signing_input = format!("{}.{}", header_b64, body_b64);
    let sig = hmac_sha256(secret, &signing_input);
    format!("{}.{}", signing_input, b64url_encode(&sig))
}

/// Port verifySessionToken().
pub fn verify_session_token(secret: &str, token: &str) -> Option<SessionTokenPayload> {
    if token.is_empty() {
        return None;
    }
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let (header_b64, body_b64, sig_b64) = (parts[0], parts[1], parts[2]);
    if header_b64.is_empty() || body_b64.is_empty() || sig_b64.is_empty() {
        return None;
    }
    let signing_input = format!("{}.{}", header_b64, body_b64);
    let expected_sig = hmac_sha256(secret, &signing_input);
    let actual_sig = b64url_decode(sig_b64)?;
    if actual_sig.len() != expected_sig.len() {
        return None;
    }
    // compare konstanta-waktu
    let mut diff = 0u8;
    for (a, b) in actual_sig.iter().zip(expected_sig.iter()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        return None;
    }
    let decoded = b64url_decode(body_b64)?;
    let parsed: SessionTokenPayload = serde_json::from_slice(&decoded).ok()?;
    let now = chrono::Utc::now().timestamp_millis();
    if parsed.sub.is_empty() {
        return None;
    }
    if parsed.role != "member" && parsed.role != "admin" {
        return None;
    }
    if parsed.exp <= now {
        return None;
    }
    Some(parsed)
}

pub fn extract_bearer_token(headers: &axum::http::HeaderMap) -> Option<String> {
    let auth = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    let rest = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer "))?;
    let t = rest.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Helper: secret untuk instansi aplikasi saat ini.
pub fn secret_for(app: &crate::state::AppState) -> Result<String, ApiError> {
    Ok(get_signing_secret(&app.config)?.clone())
}

pub fn compute_lookup_fingerprint(secret: &str, raw: &str) -> String {
    hex::encode(hmac_sha256(secret, raw.trim()))
}

fn const_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn sha256_hex(data: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data.as_bytes());
    h.finalize().into()
}

pub fn verify_constant_time_digest(a: &str, b: &str) -> bool {
    const_time_eq(&sha256_hex(a), &sha256_hex(b))
}

fn scrypt_params() -> scrypt::Params {
    // Node crypto.scryptSync default: N=16384 (log2=14), r=8, p=1, keylen 64
    scrypt::Params::new(14, 8, 1, 64).expect("scrypt params")
}

/// Port hashSecret(): "salt(16B hex):derived(64B hex)".
pub fn hash_secret(secret: &str) -> String {
    let mut salt_bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt_bytes);
    let salt = hex::encode(salt_bytes);
    let mut out = [0u8; 64];
    let params = scrypt_params();
    scrypt::scrypt(secret.trim().as_bytes(), salt.as_bytes(), &params, &mut out)
        .expect("scrypt derive");
    format!("{}:{}", salt, hex::encode(out))
}

/// Port verifySecretHash().
pub fn verify_secret_hash(secret: &str, stored_hash: &str) -> bool {
    let parts: Vec<&str> = stored_hash.split(':').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return false;
    }
    let expected = match hex::decode(parts[1]) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let mut out = [0u8; 64];
    let params = scrypt_params();
    if scrypt::scrypt(secret.trim().as_bytes(), parts[0].as_bytes(), &params, &mut out).is_err() {
        return false;
    }
    const_time_eq(&out, &expected)
}

/// Port verifyAdminSecret(): cek env ADMIN_SECRET_KEY dulu, lalu hash tersimpan.
pub fn verify_admin_secret(candidate: &str, stored_admin_hash: Option<&str>) -> (bool, &'static str) {
    let cleaned = candidate.trim();
    if cleaned.is_empty() {
        return (false, "none");
    }
    let env_admin_key = std::env::var("ADMIN_SECRET_KEY").ok().map(|s| s.trim().to_string());
    if let Some(k) = env_admin_key {
        if !k.is_empty() && verify_constant_time_digest(cleaned, &k) {
            return (true, "env");
        }
    }
    if let Some(h) = stored_admin_hash {
        if verify_secret_hash(cleaned, h) {
            return (true, "stored");
        }
    }
    (false, "none")
}

const BASE32_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Port generateClientSecretKey(): 160 bit CSPRNG -> 32 char base32 -> CAT-8-8-8-8.
pub fn generate_client_secret_key() -> String {
    let mut bytes = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut bytes);
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for &byte in bytes.iter() {
        buffer = (buffer << 8) | byte as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buffer >> bits) & 0x1f) as usize;
            out.push(BASE32_ALPHABET[idx] as char);
        }
    }
    let encoded: String = out.chars().take(32).collect();
    format!(
        "CAT-{}-{}-{}-{}",
        &encoded[0..8],
        &encoded[8..16],
        &encoded[16..24],
        &encoded[24..32]
    )
}

pub fn sha256_hex_str(data: &str) -> String {
    hex::encode(sha256_hex(data))
}

/// Port validateSecretKeyStrength().
pub fn validate_secret_key_strength(raw_key: &str) -> Result<String, String> {
    let canonical = raw_key.trim().to_string();
    if canonical.is_empty() {
        return Err("Secret Key tidak boleh kosong.".into());
    }
    if canonical.chars().any(|c| c.is_whitespace()) {
        return Err("Secret Key tidak boleh mengandung spasi atau karakter baris baru.".into());
    }
    if canonical.chars().count() < 16 {
        return Err("Secret Key minimal harus 16 karakter.".into());
    }
    if canonical.chars().count() > 128 {
        return Err("Secret Key maksimal 128 karakter.".into());
    }
    let unique: std::collections::HashSet<char> = canonical.chars().collect();
    if unique.len() < 6 {
        return Err("Secret Key terlalu lemah (minimal memiliki 6 karakter unik yang bervariasi).".into());
    }
    let lower = canonical.to_lowercase();
    let weak = lower.starts_with("12345678")
        || lower.contains("password")
        || lower.contains("qwerty")
        || lower.contains("abcdefg")
        || lower.contains("katalis123");
    if weak {
        return Err("Secret Key menggunakan pola yang mudah ditebak. Gunakan kombinasi acak atau generator.".into());
    }
    let mut classes = 0;
    if canonical.chars().any(|c| c.is_ascii_lowercase()) {
        classes += 1;
    }
    if canonical.chars().any(|c| c.is_ascii_uppercase()) {
        classes += 1;
    }
    if canonical.chars().any(|c| c.is_ascii_digit()) {
        classes += 1;
    }
    if canonical.chars().any(|c| !c.is_ascii_alphanumeric()) {
        classes += 1;
    }
    if classes < 2 {
        return Err("Secret Key harus memadukan minimal 2 jenis karakter (huruf besar/kecil, angka, atau simbol).".into());
    }
    Ok(canonical)
}

pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_lowercase()
}

pub fn get_admin_emails() -> Vec<String> {
    let mut set: Vec<String> = vec![DEFAULT_ADMIN_EMAIL.to_string()];
    if let Ok(cfg) = std::env::var("ADMIN_EMAIL") {
        for e in cfg.split(',') {
            let n = normalize_email(e);
            if !n.is_empty() && !set.contains(&n) {
                set.push(n);
            }
        }
    }
    set
}

pub fn is_admin_email(raw: &str) -> bool {
    let normalized = normalize_email(raw);
    if normalized.is_empty() || !normalized.contains('@') {
        return false;
    }
    get_admin_emails().contains(&normalized)
}

pub fn is_valid_email(raw: &str) -> bool {
    let normalized = normalize_email(raw);
    lazy_static_email_re().is_match(&normalized)
}

fn lazy_static_email_re() -> &'static regex::Regex {
    use once_cell::sync::Lazy;
    static RE: Lazy<regex::Regex> =
        Lazy::new(|| regex::Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]{2,}$").expect("email re"));
    &RE
}

pub fn normalize_phone(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    if digits.starts_with('0') {
        return format!("62{}", &digits[1..]);
    }
    if digits.starts_with('8') && digits.chars().count() >= 8 {
        return format!("62{}", digits);
    }
    digits
}

pub fn is_valid_phone(raw: &str) -> bool {
    let normalized = normalize_phone(raw);
    normalized.len() >= 9 && normalized.len() <= 15 && normalized.chars().all(|c| c.is_ascii_digit())
}

pub fn mask_secret_key(raw: &str) -> String {
    let cleaned = raw.trim();
    if cleaned.is_empty() {
        return String::new();
    }
    if cleaned.chars().count() <= 4 {
        return "••••".into();
    }
    let tail: String = cleaned.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("••••{}", tail)
}

pub fn compute_remaining_days(expires_at_iso: &str, now_ms: i64) -> (i64, bool) {
    let exp_ms = match crate::jsonutil::parse_iso_ms(expires_at_iso) {
        Some(v) => v,
        None => return (0, true),
    };
    let diff = exp_ms - now_ms;
    if diff <= 0 {
        return (0, true);
    }
    ((diff / 86_400_000).max(if diff % 86_400_000 > 0 { 1 } else { 0 }).max(1), false)
}

/// Port sanitizeUserForAdmin().
pub fn sanitize_user_for_admin(user: &RegisteredUserInternal, now_ms: i64) -> PublicUserRecord {
    let (remaining_days, is_expired) = compute_remaining_days(&user.expires_at, now_ms);
    let has_secret_key = user.secret_key_hash.is_some();
    PublicUserRecord {
        id: user.id.clone(),
        name: user.name.clone(),
        email: user.email.clone(),
        phone: user.phone.clone(),
        secret_key_masked: user.secret_key_masked.clone(),
        has_secret_key,
        key_mode: user
            .key_mode
            .clone()
            .unwrap_or_else(|| if has_secret_key { "custom".into() } else { "none".into() }),
        auth_method: user
            .auth_method
            .clone()
            .unwrap_or_else(|| if has_secret_key { "secret_key".into() } else { "legacy_contact".into() }),
        token_version: user.token_version.unwrap_or(1),
        version: user.version.unwrap_or(1),
        duration_days: user.duration_days,
        created_at: user.created_at.clone(),
        updated_at: user.updated_at.clone().unwrap_or_else(|| user.created_at.clone()),
        expires_at: user.expires_at.clone(),
        status: user.status.clone(),
        last_login_at: user.last_login_at.clone(),
        note: user.note.clone(),
        remaining_days,
        is_expired,
    }
}
