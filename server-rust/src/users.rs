//! [MILIK AGEN R4] Store users + kredensial admin — port lib/server-store.ts
//! (baris 430-1604): needsAdminSetup, claimInitialAdminSecret, authenticateAdmin,
//! getAdminSecurityInfo, rotateAdminSecretKey, registerUser, rotateUserSecretKey,
//! updateUser, deleteUser, findMemberForLogin, authenticateUnifiedIdentifier.
//!
//! Kontrak perilaku (sumber kebenaran: lib/server-store.ts):
//! - Path yang di TS memakai writeStoreAtomic tanpa emit (claim/rotate admin key,
//!   lastLoginAt, log konflik rotasi) memakai `store::save_store_raw`.
//! - Path yang memakai saveAndEmit memakai `store::mutate_store` (bump syncVersion
//!   + emit event otomatis).
//! - User disimpan sebagai array of `Value` pada key "users"; field yang diubah
//!   dimutasi langsung pada Value agar field tak dikenal tidak hilang.

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::state::AppState;
use crate::store::{self, add_sync_log};
use crate::types::RegisteredUserInternal;
use crate::{auth, jsonutil};

#[derive(Debug, Clone)]
pub struct UnifiedAuth {
    pub role: String,
    pub matched_by: String,
    pub identifier: String,
    pub admin_token_version: i64,
    pub user: Option<RegisteredUserInternal>,
}

fn err_at(status: u16, message: &str) -> ApiError {
    ApiError::with_body(
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
        json!({ "ok": false, "error": message }),
    )
}

fn err_at_reason(status: u16, message: &str, reason: &str) -> ApiError {
    ApiError::with_body(
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
        json!({ "ok": false, "error": message, "reason": reason }),
    )
}

/// Port isProductionRuntime(): NODE_ENV=production && NEXT_PHASE bukan build-phase.
pub fn is_production_runtime() -> bool {
    std::env::var("NODE_ENV").as_deref() == Ok("production")
        && std::env::var("NEXT_PHASE").as_deref() != Ok("phase-production-build")
}

fn env_admin_configured() -> bool {
    std::env::var("ADMIN_SECRET_KEY")
        .ok()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

fn users_array_mut(state: &mut Value) -> Option<&mut Vec<Value>> {
    state.get_mut("users").and_then(|u| u.as_array_mut())
}

fn users_array(state: &Value) -> Vec<Value> {
    state
        .get("users")
        .and_then(|u| u.as_array())
        .cloned()
        .unwrap_or_default()
}

fn find_user_index(users: &[Value], id: &str) -> Option<usize> {
    users.iter().position(|u| jsonutil::get_str_or(u, "id", "") == id)
}

fn parse_timestamp_or_zero(s: &str) -> i64 {
    // Date.parse("2024-01-01") -> ms (UTC). RFC3339 dengan offset juga didukung.
    if let Some(ms) = jsonutil::parse_iso_ms(s) {
        return ms;
    }
    // Fallback: yyyy-mm-dd (dianggap UTC midnight) atau yyyy-mm-ddTHH:mm:ss(.sss) tanpa offset.
    let formats = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d"];
    for f in formats {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return dt.and_utc().timestamp_millis();
        }
    }
    0
}

fn epoch_ms_to_iso(ms: i64) -> String {
    jsonutil::epoch_ms_to_iso(ms)
}

fn new_id(prefix: &str, bytes_len: usize) -> String {
    use rand::RngCore;
    let mut b = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut b);
    format!("{}_{}_{}", prefix, chrono::Utc::now().timestamp_millis(), hex::encode(b))
}

/// Port needsAdminSetup() -> (needsAdminSetup, envAdminConfigured).
pub fn needs_admin_setup(app: &AppState) -> Result<(bool, bool), ApiError> {
    let env_configured = env_admin_configured();
    let state = store::load_store(app)?;
    let has_hash = state
        .get("adminCredentialHash")
        .map(|h| h.is_string() && !h.as_str().unwrap_or("").is_empty())
        .unwrap_or(false);
    Ok((!env_configured && !has_hash, env_configured))
}

/// Port authenticateAdmin() -> adminTokenVersion (dipakai helper internal/route).
pub fn authenticate_admin(app: &AppState, secret: &str) -> Result<i64, ApiError> {
    let state = store::load_store(app)?;
    let (needs, _) = needs_admin_setup(app)?;
    if needs {
        return Err(err_at(
            400,
            "Admin Secret Key belum diatur. Silakan buat Admin Secret Key terlebih dahulu.",
        ));
    }
    let stored_hash = state.get("adminCredentialHash").and_then(|h| h.as_str());
    let (valid, _) = auth::verify_admin_secret(secret, stored_hash);
    if !valid {
        return Err(err_at(401, "Admin Secret Key tidak valid."));
    }
    Ok(state.get("adminTokenVersion").and_then(|x| x.as_i64()).unwrap_or(1))
}

/// Port claimInitialAdminSecret() -> adminTokenVersion baru.
/// Di TS memakai writeStoreAtomic tanpa emit -> save_store_raw.
pub fn claim_initial_admin_secret(
    app: &AppState,
    secret_key: &str,
    bootstrap_token: Option<&str>,
) -> Result<i64, ApiError> {
    let (needs, _) = needs_admin_setup(app)?;
    if !needs {
        return Err(err_at(
            409,
            "Admin Secret Key sudah dikonfigurasi dan tidak dapat di-reset ulang dari publik.",
        ));
    }

    // Gate bootstrap admin:
    // - ADMIN_BOOTSTRAP_TOKEN terkonfigurasi -> WAJIB selalu (semua environment),
    //   dibandingkan secara constant-time.
    // - Token tidak dikonfigurasi -> hanya diizinkan pada mode development EKSPLISIT
    //   (NODE_ENV=development / KATALIS_DEV=1). Gateway produksi yang dijalankan
    //   tanpa NODE_ENV kini gagal-tertutup (fail-closed), tidak lagi mengandalkan
    //   deteksi NODE_ENV semata.
    let required = std::env::var("ADMIN_BOOTSTRAP_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let bootstrap_allowed = match required {
        Some(req) => bootstrap_token
            .map(|t| t.trim())
            .map(|s| !s.is_empty() && auth::verify_constant_time_digest(s, &req))
            .unwrap_or(false),
        None => {
            std::env::var("NODE_ENV").as_deref() == Ok("development")
                || std::env::var("KATALIS_DEV").as_deref() == Ok("1")
        }
    };
    if !bootstrap_allowed {
        return Err(err_at(
            403,
            "Bootstrap Admin publik dinonaktifkan di mode produksi. Atur ADMIN_SECRET_KEY atau sertakan token bootstrap yang valid.",
        ));
    }

    let canonical = auth::validate_secret_key_strength(secret_key).map_err(|e| {
        err_at(
            400,
            &if e.is_empty() {
                "Admin Secret Key minimal 16 karakter dengan kombinasi acak yang kuat.".to_string()
            } else {
                e
            },
        )
    })?;

    let mut state = store::load_store(app)?;
    let hash = auth::hash_secret(&canonical);
    let current_tv = state.get("adminTokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
    let new_tv = current_tv + 1;
    if let Some(o) = state.as_object_mut() {
        o.insert("adminCredentialHash".into(), Value::String(hash));
        o.insert("adminTokenVersion".into(), Value::from(new_tv));
    }
    store::save_store_raw(app, &state)?;
    Ok(new_tv)
}

/// Port getAdminSecurityInfo().
pub fn get_admin_security_info(app: &AppState) -> Result<Value, ApiError> {
    let state = store::load_store(app)?;
    Ok(json!({
        "defaultAdminEmail": auth::DEFAULT_ADMIN_EMAIL,
        "hasStoredAdminSecret": state
            .get("adminCredentialHash")
            .map(|h| h.is_string() && !h.as_str().unwrap_or("").is_empty())
            .unwrap_or(false),
        "envAdminSecretConfigured": env_admin_configured(),
    }))
}

/// Port rotateAdminSecretKey() -> (generatedKey, masked).
/// Di TS memakai writeStoreAtomic + addSyncLog tanpa emit -> save_store_raw.
pub fn rotate_admin_secret_key(
    app: &AppState,
    custom_secret: Option<&str>,
    actor: &str,
) -> Result<(String, String), ApiError> {
    let final_key = match custom_secret {
        Some(cs) if !cs.trim().is_empty() => {
            let canonical = auth::validate_secret_key_strength(cs).map_err(|e| {
                err_at(
                    400,
                    &if e.is_empty() {
                        "Admin Secret Key tidak memenuhi syarat kekuatan.".to_string()
                    } else {
                        e
                    },
                )
            })?;
            canonical
        }
        _ => auth::generate_client_secret_key(),
    };

    let masked = auth::mask_secret_key(&final_key);
    let hash = auth::hash_secret(&final_key);

    let mut state = store::load_store(app)?;
    let current_tv = state.get("adminTokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
    let new_tv = current_tv + 1;
    if let Some(o) = state.as_object_mut() {
        o.insert("adminCredentialHash".into(), Value::String(hash));
        o.insert("adminTokenVersion".into(), Value::from(new_tv));
    }
    add_sync_log(
        &mut state,
        json!({
            "section": "users",
            "action": "rotate-key",
            "actor": actor,
            "targetId": "admin",
            "result": "success",
            "summary": "Admin Secret Key diperbarui (sesi admin lama dihentikan)",
            "count": 1,
            "engine": "typescript",
        }),
    );
    store::save_store_raw(app, &state)?;
    Ok((final_key, masked))
}

/// Fingerprint lookup = HMAC(signing_secret, secret) — port computeLookupFingerprint().
fn lookup_fingerprint(app: &AppState, candidate: &str) -> Result<String, ApiError> {
    let signing = auth::secret_for(app)?;
    Ok(auth::compute_lookup_fingerprint(&signing, candidate))
}

/// Port registerUser() -> (userJson, issuedKey, idempotentReplay, httpStatus).
pub fn register_user(
    app: &AppState,
    input: &Value,
    _actor_fallback: &str,
) -> Result<(Value, Option<String>, bool, u16), ApiError> {
    let state = store::load_store(app)?;
    let signing = auth::secret_for(app)?;

    let actor = input
        .get("actor")
        .and_then(|x| x.as_str())
        .unwrap_or("admin")
        .to_string();

    // Idempotency (replay)
    let idem_key = input
        .get("idempotencyKey")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(key) = &idem_key {
        let rec_key = format!("create_user:{}", key);
        if let Some(rec) = state
            .get("idempotencyRecords")
            .and_then(|r| r.get(&rec_key))
            .and_then(|r| r.get("resourceId"))
            .and_then(|r| r.as_str())
        {
            let existing = users_array(&state)
                .into_iter()
                .find(|u| jsonutil::get_str_or(u, "id", "") == rec);
            if let Some(existing) = existing {
                let typed: RegisteredUserInternal = serde_json::from_value(existing).map_err(|_| {
                    err_at(500, "Data akun tidak valid.")
                })?;
                let sanitized = serde_json::to_value(auth::sanitize_user_for_admin(&typed, store::now_ms()))
                    .unwrap_or(Value::Null);
                return Ok((sanitized, None, true, 200));
            }
        }
    }

    let name = input
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(err_at(400, "Nama klien wajib diisi."));
    }

    let raw_email = input
        .get("email")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let raw_phone = input
        .get("phone")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let raw_key_input = input
        .get("secretKey")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let key_mode_raw = input.get("keyMode").and_then(|x| x.as_str());
    let has_explicit_key_mode =
        key_mode_raw == Some("auto") || key_mode_raw == Some("custom") || key_mode_raw == Some("none");
    if key_mode_raw.is_some() && !has_explicit_key_mode {
        return Err(err_at(400, "Opsi mode key tidak dikenali."));
    }

    let generate_key = input.get("generateKey").and_then(|x| x.as_bool());
    let has_verified_auth = input.get("hasVerifiedAuthMethod").and_then(|x| x.as_bool()).unwrap_or(false);

    if key_mode_raw == Some("none") && (generate_key == Some(true) || !raw_key_input.is_empty()) {
        return Err(err_at(
            400,
            "Opsi bertentangan: mode Tanpa Key tidak dapat digabung dengan Secret Key atau pembuatan key otomatis.",
        ));
    }
    if key_mode_raw == Some("custom") && generate_key == Some(true) {
        return Err(err_at(
            400,
            "Opsi bertentangan: mode Key Kustom tidak dapat digabung dengan generateKey=true.",
        ));
    }
    if key_mode_raw == Some("auto") && generate_key == Some(false) {
        return Err(err_at(
            400,
            "Opsi bertentangan: mode Buat Key Otomatis bertentangan dengan generateKey=false.",
        ));
    }

    let resolved_mode: String = if let Some(km) = key_mode_raw {
        km.to_string()
    } else if generate_key == Some(true) {
        "auto".into()
    } else if !raw_key_input.is_empty() {
        "custom".into()
    } else if generate_key == Some(false) {
        "none".into()
    } else {
        "auto".into()
    };

    if resolved_mode == "none" && !has_verified_auth {
        return Err(err_at(
            400,
            "Mode Tanpa Key ditolak: akun harus memiliki metode autentikasi alternatif yang terverifikasi oleh server.",
        ));
    }

    let email = if raw_email.is_empty() {
        String::new()
    } else {
        auth::normalize_email(&raw_email)
    };
    if !email.is_empty() && !auth::is_valid_email(&email) {
        return Err(err_at(400, "Format Gmail / Email tidak valid."));
    }
    if !email.is_empty() && auth::is_admin_email(&email) {
        return Err(err_at(
            409,
            &format!("Email {} terdaftar sebagai Administrator sistem.", email),
        ));
    }

    let phone = if raw_phone.is_empty() {
        String::new()
    } else {
        auth::normalize_phone(&raw_phone)
    };
    if !raw_phone.is_empty() && !auth::is_valid_phone(&raw_phone) {
        return Err(err_at(400, "Nomor HP harus terdiri dari 9–15 digit angka."));
    }

    // TS: Math.round(Number(input.durationDays)) lalu validasi range — NaN/Infinity/luar range ditolak.
    let duration_days_raw = match input.get("durationDays") {
        None | Some(Value::Null) => 30.0,
        Some(v) => v
            .as_f64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
            .unwrap_or(f64::NAN),
    };
    let duration_days_rounded = duration_days_raw.round();
    if !duration_days_rounded.is_finite() || duration_days_rounded < 1.0 || duration_days_rounded > 3650.0 {
        return Err(err_at(400, "Durasi akses harus antara 1 hingga 3650 hari."));
    }
    let duration_days = duration_days_rounded as i64;

    let mut final_key = String::new();
    if resolved_mode == "custom" {
        if raw_key_input.is_empty() {
            return Err(err_at(
                400,
                "Secret Key kustom wajib diisi saat memilih mode Key Kustom.",
            ));
        }
        match auth::validate_secret_key_strength(&raw_key_input) {
            Ok(k) => final_key = k,
            Err(e) => {
                return Err(err_at(
                    400,
                    &if e.is_empty() {
                        "Secret Key tidak memenuhi kebijakan keamanan.".to_string()
                    } else {
                        e
                    },
                ))
            }
        }
    } else if resolved_mode == "auto" {
        if !raw_key_input.is_empty() {
            match auth::validate_secret_key_strength(&raw_key_input) {
                Ok(k) => final_key = k,
                Err(e) => {
                    return Err(err_at(
                        400,
                        &if e.is_empty() {
                            "Key otomatis dari formulir tidak memenuhi kebijakan kekuatan minimum.".to_string()
                        } else {
                            e
                        },
                    ))
                }
            }
        } else {
            // Generate CSPRNG 160-bit, coba hingga 5x hindari collision fingerprint.
            for _attempt in 0..5 {
                let candidate = auth::generate_client_secret_key();
                let fp_candidate = auth::compute_lookup_fingerprint(&signing, &candidate);
                let dup = users_array(&state).iter().any(|u| {
                    u.get("secretKeyFingerprint").and_then(|x| x.as_str()) == Some(fp_candidate.as_str())
                });
                if !dup {
                    final_key = candidate;
                    break;
                }
            }
            if final_key.is_empty() {
                return Err(err_at(500, "Gagal menghasilkan Secret Key unik. Silakan coba lagi."));
            }
        }
    }

    let fingerprint = if !final_key.is_empty() {
        Some(auth::compute_lookup_fingerprint(&signing, &final_key))
    } else {
        None
    };

    for existing in users_array(&state).iter() {
        let ex_email = jsonutil::get_str_or(existing, "email", "");
        let ex_phone = jsonutil::get_str_or(existing, "phone", "");
        let ex_fp = existing.get("secretKeyFingerprint").and_then(|x| x.as_str());
        if !email.is_empty() && !ex_email.is_empty() && ex_email == email {
            return Err(err_at(409, &format!("Email {} sudah terdaftar.", email)));
        }
        if !phone.is_empty() && !ex_phone.is_empty() && ex_phone == phone {
            return Err(err_at(409, &format!("Nomor HP {} sudah terdaftar.", phone)));
        }
        if let (Some(fp), Some(ex_fp)) = (&fingerprint, ex_fp) {
            if fp == ex_fp {
                return Err(err_at(409, "Secret Key tersebut sudah digunakan klien lain."));
            }
        }
    }

    let now_ms = chrono::Utc::now().timestamp_millis();
    let created_at = epoch_ms_to_iso(now_ms);
    let expires_at = epoch_ms_to_iso(now_ms + duration_days * 86_400_000);
    let user_id = format!("usr_{}_{}", now_ms, {
        use rand::RngCore;
        let mut b = [0u8; 3];
        rand::thread_rng().fill_bytes(&mut b);
        hex::encode(b)
    });

    let mut new_user = json!({
        "id": user_id,
        "name": name,
        "email": email,
        "phone": phone,
    });
    if let Some(o) = new_user.as_object_mut() {
        if !final_key.is_empty() {
            o.insert("secretKeyHash".into(), Value::String(auth::hash_secret(&final_key)));
            o.insert(
                "secretKeyFingerprint".into(),
                Value::String(fingerprint.clone().unwrap_or_default()),
            );
            o.insert(
                "secretKeyMasked".into(),
                Value::String(auth::mask_secret_key(&final_key)),
            );
        }
        o.insert("keyMode".into(), Value::String(resolved_mode.clone()));
        o.insert(
            "authMethod".into(),
            Value::String(if !final_key.is_empty() { "secret_key" } else { "verified_contact" }.into()),
        );
        o.insert("tokenVersion".into(), Value::from(1));
        o.insert("version".into(), Value::from(1));
        o.insert("durationDays".into(), Value::from(duration_days));
        o.insert("createdAt".into(), Value::String(created_at.clone()));
        o.insert("updatedAt".into(), Value::String(created_at.clone()));
        o.insert("expiresAt".into(), Value::String(expires_at));
        o.insert("status".into(), Value::String("active".into()));
        o.insert("lastLoginAt".into(), Value::Null);
        let note = input
            .get("note")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(n) = note {
            o.insert("note".into(), Value::String(n));
        }
    }

    let issued_key = if final_key.is_empty() { None } else { Some(final_key) };
    let issued_key_for_closure = issued_key.clone();

    let typed: RegisteredUserInternal = serde_json::from_value(new_user.clone())
        .map_err(|_| err_at(500, "Data akun tidak valid."))?;
    let sanitized = serde_json::to_value(auth::sanitize_user_for_admin(&typed, store::now_ms()))
        .unwrap_or(Value::Null);

    store::mutate_store(app, json!({"type": "admin_updated", "section": "users"}), move |v| {
        if let Some(arr) = users_array_mut(v) {
            arr.insert(0, new_user.clone());
        }
        if let Some(key) = &idem_key {
            let rec_key = format!("create_user:{}", key);
            if let Some(o) = v.as_object_mut() {
                let records = o
                    .entry("idempotencyRecords".to_string())
                    .or_insert_with(|| json!({}));
                if let Some(ro) = records.as_object_mut() {
                    ro.insert(
                        rec_key,
                        json!({
                            "action": "create_user",
                            "resourceId": typed.id,
                            "status": 201,
                            "createdAt": created_at,
                        }),
                    );
                }
            }
        }
        add_sync_log(
            v,
            json!({
                "section": "users",
                "action": "create",
                "actor": actor,
                "targetId": typed.id,
                "result": "success",
                "summary": format!("Registrasi klien {} ({} hari · mode {})", typed.name, typed.duration_days, typed.key_mode.clone().unwrap_or_default()),
                "count": 1,
                "engine": "typescript",
            }),
        );
        let _ = issued_key_for_closure;
    })?;

    Ok((sanitized, issued_key, false, 201))
}

/// Port updateUser() -> (userJson, issuedKey?).
pub fn update_user(
    app: &AppState,
    id: &str,
    patch: &Value,
    _actor_fallback: &str,
) -> Result<(Value, Option<String>), ApiError> {
    let signing = auth::secret_for(app)?;
    let state = store::load_store(app)?;
    let users = users_array(&state);
    let Some(_idx) = find_user_index(&users, id) else {
        return Err(err_at(404, "Klien tidak ditemukan."));
    };
    let current = users[_idx].clone();

    let actor = patch
        .get("actor")
        .and_then(|x| x.as_str())
        .unwrap_or("admin")
        .to_string();

    let mut user = current.clone();
    let current_version = user.get("version").and_then(|x| x.as_i64()).unwrap_or(1);

    if let Some(expected) = patch.get("expectedVersion").and_then(|x| x.as_i64()) {
        if current_version != expected {
            return Err(err_at(
                409,
                "Konflik versi data klien. Muat ulang daftar klien terlebih dahulu.",
            ));
        }
    }

    // name
    if let Some(name) = patch.get("name").and_then(|x| x.as_str()) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err(err_at(400, "Nama klien tidak boleh kosong."));
        }
        jsonutil::set_str(&mut user, "name", &trimmed);
    }

    // email
    if let Some(email_raw) = patch.get("email").and_then(|x| x.as_str()) {
        let trimmed = email_raw.trim();
        let normalized = if trimmed.is_empty() { String::new() } else { auth::normalize_email(trimmed) };
        if !normalized.is_empty() && !auth::is_valid_email(&normalized) {
            return Err(err_at(400, "Format Gmail / Email tidak valid."));
        }
        if !normalized.is_empty() && auth::is_admin_email(&normalized) {
            return Err(err_at(
                409,
                &format!("Email {} terdaftar sebagai Administrator sistem.", normalized),
            ));
        }
        if !normalized.is_empty()
            && users
                .iter()
                .any(|u| jsonutil::get_str_or(u, "id", "") != id && jsonutil::get_str_or(u, "email", "") == normalized)
        {
            return Err(err_at(409, &format!("Email {} sudah digunakan.", normalized)));
        }
        jsonutil::set_str(&mut user, "email", &normalized);
    }

    // phone
    if let Some(phone_raw) = patch.get("phone").and_then(|x| x.as_str()) {
        let trimmed = phone_raw.trim();
        let normalized = if trimmed.is_empty() { String::new() } else { auth::normalize_phone(trimmed) };
        if !trimmed.is_empty() && !auth::is_valid_phone(trimmed) {
            return Err(err_at(400, "Nomor HP tidak valid."));
        }
        if !normalized.is_empty()
            && users
                .iter()
                .any(|u| jsonutil::get_str_or(u, "id", "") != id && jsonutil::get_str_or(u, "phone", "") == normalized)
        {
            return Err(err_at(409, &format!("Nomor HP {} sudah digunakan.", normalized)));
        }
        jsonutil::set_str(&mut user, "phone", &normalized);
    }

    let mut should_invalidate_session = false;
    let mut issued_key: Option<String> = None;

    // secretKey
    if let Some(secret_raw) = patch.get("secretKey").and_then(|x| x.as_str()) {
        if !secret_raw.trim().is_empty() {
            let key = auth::validate_secret_key_strength(secret_raw).map_err(|e| {
                err_at(
                    400,
                    &if e.is_empty() {
                        "Secret Key tidak memenuhi kebijakan keamanan.".to_string()
                    } else {
                        e
                    },
                )
            })?;
            let fp = auth::compute_lookup_fingerprint(&signing, &key);
            if users.iter().any(|u| {
                jsonutil::get_str_or(u, "id", "") != id
                    && u.get("secretKeyFingerprint").and_then(|x| x.as_str()) == Some(fp.as_str())
            }) {
                return Err(err_at(409, "Secret Key sudah dipakai klien lain."));
            }
            jsonutil::set_str(&mut user, "secretKeyHash", &auth::hash_secret(&key));
            jsonutil::set_str(&mut user, "secretKeyFingerprint", &fp);
            jsonutil::set_str(&mut user, "secretKeyMasked", &auth::mask_secret_key(&key));
            jsonutil::set_str(&mut user, "keyMode", "custom");
            jsonutil::set_str(&mut user, "authMethod", "secret_key");
            let tv = user.get("tokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
            jsonutil::set_i64(&mut user, "tokenVersion", tv + 1);
            should_invalidate_session = true;
            issued_key = Some(key);
        }
    }

    // minimal satu kredensial aktif
    let has_email = !jsonutil::get_str_or(&user, "email", "").is_empty();
    let has_phone = !jsonutil::get_str_or(&user, "phone", "").is_empty();
    let has_hash = user
        .get("secretKeyHash")
        .and_then(|x| x.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if !has_email && !has_phone && !has_hash {
        return Err(err_at(400, "Klien wajib memiliki minimal satu kredensial aktif."));
    }

    // extendDays / durationDays
    let extend_raw = patch.get("extendDays").and_then(|x| {
        x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    });
    let duration_raw = patch.get("durationDays").and_then(|x| {
        x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    });
    if let Some(extend) = extend_raw.filter(|v| v.is_finite()) {
        let add_days = extend.round() as i64;
        if add_days < 1 || add_days > 3650 {
            return Err(err_at(400, "Perpanjangan durasi tidak valid."));
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let current_exp = jsonutil::get_str_or(&user, "expiresAt", "");
        let base_ms = now_ms.max(parse_timestamp_or_zero(current_exp));
        jsonutil::set_str(&mut user, "expiresAt", &epoch_ms_to_iso(base_ms + add_days * 86_400_000));
        let cur_dur = user.get("durationDays").and_then(|x| x.as_i64()).unwrap_or(0);
        jsonutil::set_i64(&mut user, "durationDays", cur_dur + add_days);
    } else if let Some(days_f) = duration_raw.filter(|v| v.is_finite()) {
        let days = days_f.round() as i64;
        if days < 1 || days > 3650 {
            return Err(err_at(400, "Durasi akses harus 1–3650 hari."));
        }
        jsonutil::set_i64(&mut user, "durationDays", days);
        jsonutil::set_str(
            &mut user,
            "expiresAt",
            &epoch_ms_to_iso(chrono::Utc::now().timestamp_millis() + days * 86_400_000),
        );
    }

    // status
    let status_raw = patch.get("status").and_then(|x| x.as_str());
    if status_raw == Some("active") || status_raw == Some("revoked") {
        let status = status_raw.unwrap();
        let current_status = jsonutil::get_str_or(&user, "status", "active");
        if status == "revoked" && current_status != "revoked" {
            let tv = user.get("tokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
            jsonutil::set_i64(&mut user, "tokenVersion", tv + 1);
            should_invalidate_session = true;
        }
        jsonutil::set_str(&mut user, "status", status);
    }

    // note
    if let Some(note) = patch.get("note").and_then(|x| x.as_str()) {
        let trimmed = note.trim().to_string();
        if let Some(o) = user.as_object_mut() {
            if trimmed.is_empty() {
                o.remove("note");
            } else {
                o.insert("note".into(), Value::String(trimmed));
            }
        }
    }

    jsonutil::set_i64(&mut user, "version", current_version + 1);
    jsonutil::set_str(&mut user, "updatedAt", &jsonutil::now_iso());

    let user_id = id.to_string();
    let user_name = jsonutil::get_str_or(&user, "name", "").to_string();
    let user_status = jsonutil::get_str_or(&user, "status", "active").to_string();
    let typed: RegisteredUserInternal = serde_json::from_value(user.clone())
        .map_err(|_| err_at(500, "Data akun tidak valid."))?;
    let sanitized = serde_json::to_value(auth::sanitize_user_for_admin(&typed, store::now_ms()))
        .unwrap_or(Value::Null);

    let event_type = if should_invalidate_session { "session_invalidated" } else { "admin_updated" };
    let actor_clone = actor.clone();
    store::mutate_store(
        app,
        json!({"type": event_type, "section": "users", "userId": user_id}),
        move |v| {
            if let Some(arr) = users_array_mut(v) {
                if let Some(pos) = find_user_index(arr, &user_id) {
                    arr[pos] = user.clone();
                }
            }
            add_sync_log(
                v,
                json!({
                    "section": "users",
                    "action": "update",
                    "actor": actor_clone,
                    "targetId": user_id,
                    "result": "success",
                    "summary": format!("Update akses {} ({})", user_name, user_status),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
        },
    )?;

    Ok((sanitized, issued_key))
}

/// Port deleteUser().
pub fn delete_user(app: &AppState, id: &str, actor: &str) -> Result<(), ApiError> {
    let state = store::load_store(app)?;
    let users = users_array(&state);
    let Some(target_pos) = find_user_index(&users, id) else {
        return Err(err_at(404, "Klien tidak ditemukan."));
    };
    let target_name = jsonutil::get_str_or(&users[target_pos], "name", "").to_string();

    let user_id = id.to_string();
    let actor_owned = actor.to_string();
    store::mutate_store(
        app,
        json!({"type": "session_invalidated", "section": "users", "userId": user_id}),
        move |v| {
            if let Some(arr) = users_array_mut(v) {
                arr.retain(|u| jsonutil::get_str_or(u, "id", "") != user_id);
            }
            add_sync_log(
                v,
                json!({
                    "section": "users",
                    "action": "delete",
                    "actor": actor_owned,
                    "targetId": user_id,
                    "result": "success",
                    "summary": format!("Hapus klien {}", target_name),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
        },
    )?;
    Ok(())
}

pub struct MemberLoginMatch {
    pub user_value: Value,
    pub typed: RegisteredUserInternal,
    pub matched_by: String,
}

/// Port LoginAuthOptions + findMemberForLogin().
/// `verified_contact_proof` = options.verifiedContactProof.
/// Sukses memperbarui lastLoginAt (writeStoreAtomic tanpa emit -> save_store_raw).
pub fn find_member_for_login(
    app: &AppState,
    raw_identifier: &str,
    now_ms: i64,
    secret_key: Option<&str>,
    verified_contact_proof: bool,
) -> Result<MemberLoginMatch, ApiError> {
    let cleaned = raw_identifier.trim().to_string();
    let explicit_secret = secret_key.map(|s| s.trim().to_string()).unwrap_or_default();

    if cleaned.is_empty() && explicit_secret.is_empty() {
        return Err(err_at(400, "Masukkan Secret Key akses Anda."));
    }

    let state = store::load_store(app)?;
    let signing = auth::secret_for(app)?;

    let phone_shape_re = regex::Regex::new(r"^[\d\s+\-().]{7,20}$").expect("phone shape re");
    let mut matched: Option<(Value, String)> = None; // (user, matchedBy)

    let secret_candidate = if !explicit_secret.is_empty() {
        explicit_secret.clone()
    } else {
        cleaned.clone()
    };
    let looks_like_email = auth::is_valid_email(&cleaned);
    let looks_like_phone = !looks_like_email && phone_shape_re.is_match(&cleaned) && auth::is_valid_phone(&cleaned);

    if (looks_like_email || looks_like_phone) && explicit_secret.is_empty() {
        let email = if looks_like_email { auth::normalize_email(&cleaned) } else { String::new() };
        let phone = if looks_like_phone { auth::normalize_phone(&cleaned) } else { String::new() };
        let contact = users_array(&state).into_iter().find(|u| {
            (!email.is_empty() && jsonutil::get_str_or(u, "email", "") == email)
                || (!phone.is_empty() && jsonutil::get_str_or(u, "phone", "") == phone)
        });
        let ok_contact = contact
            .as_ref()
            .map(|u| jsonutil::get_str_or(u, "authMethod", "") == "verified_contact")
            .unwrap_or(false);
        if ok_contact && verified_contact_proof {
            matched = contact.map(|u| (u, "verified_contact".to_string()));
        } else {
            return Err(err_at(
                401,
                "Login hanya dengan Email atau Nomor HP tidak diizinkan. Masukkan Secret Key Anda untuk verifikasi.",
            ));
        }
    }

    if matched.is_none() && !secret_candidate.is_empty() {
        let fp = auth::compute_lookup_fingerprint(&signing, &secret_candidate);
        let by_fp = users_array(&state).into_iter().find(|u| {
            u.get("secretKeyFingerprint").and_then(|x| x.as_str()) == Some(fp.as_str())
                && u.get("secretKeyHash").and_then(|x| x.as_str()).map(|h| !h.is_empty()).unwrap_or(false)
        });
        if let Some(by_fp_user) = by_fp {
            let hash_ok = by_fp_user
                .get("secretKeyHash")
                .and_then(|x| x.as_str())
                .map(|h| auth::verify_secret_hash(&secret_candidate, h))
                .unwrap_or(false);
            if hash_ok {
                let by_email = jsonutil::get_str_or(&by_fp_user, "email", "");
                let by_phone = jsonutil::get_str_or(&by_fp_user, "phone", "");
                if looks_like_email && !by_email.is_empty() && by_email != auth::normalize_email(&cleaned) {
                    return Err(err_at(401, "Kombinasi Email dan Secret Key tidak cocok."));
                }
                if looks_like_phone && !by_phone.is_empty() && by_phone != auth::normalize_phone(&cleaned) {
                    return Err(err_at(401, "Kombinasi Nomor HP dan Secret Key tidak cocok."));
                }
                matched = Some((by_fp_user, "secretKey".to_string()));
            }
        }
        if matched.is_none() {
            // Kompatibilitas legacy: scan langsung hash (fingerprint pra-rotasi signing key).
            let by_hash = users_array(&state).into_iter().find(|u| {
                u.get("secretKeyHash")
                    .and_then(|x| x.as_str())
                    .map(|h| auth::verify_secret_hash(&secret_candidate, h))
                    .unwrap_or(false)
            });
            if let Some(by_hash_user) = by_hash {
                matched = Some((by_hash_user, "secretKey".to_string()));
            }
        }
    }

    let Some((matched_user, matched_by_final)) = matched else {
        return Err(err_at(
            401,
            "Akses ditolak. Secret Key tidak terdaftar atau tidak valid.",
        ));
    };

    if jsonutil::get_str_or(&matched_user, "status", "active") != "active" {
        return Err(err_at(
            403,
            "Akses diblokir. Akun Anda sedang dinonaktifkan oleh administrator.",
        ));
    }

    let expires_at = jsonutil::get_str_or(&matched_user, "expiresAt", "").to_string();
    let (_, is_expired) = auth::compute_remaining_days(&expires_at, now_ms);
    if is_expired {
        return Err(err_at(
            403,
            "Masa aktif berakhir. Durasi akses Anda telah habis, hubungi administrator untuk perpanjangan.",
        ));
    }

    // lastLoginAt — writeStoreAtomic tanpa emit.
    let mut updated = matched_user.clone();
    jsonutil::set_str(&mut updated, "lastLoginAt", &epoch_ms_to_iso(now_ms));
    let mut new_state = state.clone();
    if let Some(arr) = users_array_mut(&mut new_state) {
        if let Some(pos) = find_user_index(arr, jsonutil::get_str_or(&updated, "id", "")) {
            arr[pos] = updated.clone();
        }
    }
    store::save_store_raw(app, &new_state)?;

    let typed: RegisteredUserInternal = serde_json::from_value(updated)
        .map_err(|_| err_at(401, "Akses ditolak. Secret Key tidak terdaftar atau tidak valid."))?;
    Ok(MemberLoginMatch {
        user_value: typed_user_value(&typed),
        typed,
        matched_by: matched_by_final,
    })
}

fn typed_user_value(t: &RegisteredUserInternal) -> Value {
    serde_json::to_value(t).unwrap_or(Value::Null)
}

/// Port authenticateUnifiedIdentifier() + findMemberForLogin().
/// Error memakai ApiError::with_body berisi {ok:false, error, reason?, status}.
pub fn authenticate_unified_identifier(
    app: &AppState,
    identifier: &str,
    secret_key: Option<&str>,
    now_ms: i64,
) -> Result<UnifiedAuth, ApiError> {
    let cleaned = identifier.trim().to_string();
    let explicit_secret = secret_key.map(|s| s.trim().to_string()).unwrap_or_default();
    if cleaned.is_empty() && explicit_secret.is_empty() {
        return Err(err_at_reason(400, "Masukkan Secret Key akses Anda.", "invalid_input"));
    }

    let state = store::load_store(app)?;

    // 1. Email admin TIDAK PERNAH ter-autentikasi tanpa Admin Secret Key.
    if !cleaned.is_empty() && auth::is_admin_email(&cleaned) {
        if explicit_secret.is_empty() {
            return Err(err_at_reason(
                401,
                "Login Administrator wajib menggunakan Admin Secret Key. Email saja tidak dapat melewati verifikasi.",
                "admin_secret_required",
            ));
        }
        let stored_hash = state.get("adminCredentialHash").and_then(|h| h.as_str());
        let (valid, _) = auth::verify_admin_secret(&explicit_secret, stored_hash);
        if !valid {
            return Err(err_at_reason(401, "Admin Secret Key tidak valid.", "not_registered"));
        }
        return Ok(UnifiedAuth {
            role: "admin".into(),
            matched_by: "admin_secret".into(),
            identifier: auth::normalize_email(&cleaned),
            admin_token_version: state.get("adminTokenVersion").and_then(|x| x.as_i64()).unwrap_or(1),
            user: None,
        });
    }

    // 2. Autentikasi langsung Admin Secret Key.
    let admin_candidate = if !explicit_secret.is_empty() { &explicit_secret } else { &cleaned };
    let stored_hash = state.get("adminCredentialHash").and_then(|h| h.as_str());
    let (admin_valid, _) = auth::verify_admin_secret(admin_candidate, stored_hash);
    if admin_valid {
        return Ok(UnifiedAuth {
            role: "admin".into(),
            matched_by: "admin_secret".into(),
            identifier: auth::DEFAULT_ADMIN_EMAIL.to_string(),
            admin_token_version: state.get("adminTokenVersion").and_then(|x| x.as_i64()).unwrap_or(1),
            user: None,
        });
    }

    // 3. Verifikasi member (Secret Key atau verified_contact).
    let member = find_member_for_login(app, &cleaned, now_ms, secret_key, false).map_err(|e| {
        let status = e.status.as_u16();
        let error_msg = e
            .body
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let reason = if status == 400 {
            "invalid_input"
        } else if error_msg.to_lowercase().contains("diblokir")
            || error_msg.to_lowercase().contains("dinonaktifkan")
        {
            "revoked"
        } else if error_msg.to_lowercase().contains("berakhir") {
            "expired"
        } else {
            "not_registered"
        };
        err_at_reason(status, &error_msg, reason)
    })?;

    Ok(UnifiedAuth {
        role: "member".into(),
        matched_by: member.matched_by,
        identifier: String::new(),
        admin_token_version: 0,
        user: Some(member.typed),
    })
}

/// Port rotateUserSecretKey() -> body JSON sukses (dipakai langsung oleh route).
pub fn rotate_user_secret_key(
    app: &AppState,
    id: &str,
    body: &Value,
    _actor_fallback: &str,
) -> Result<Value, ApiError> {
    let signing = auth::secret_for(app)?;
    let state = store::load_store(app)?;
    let users = users_array(&state);
    let Some(_idx) = find_user_index(&users, id) else {
        return Err(err_at(404, "Klien tidak ditemukan."));
    };
    let current = users[_idx].clone();

    let actor = body
        .get("actor")
        .and_then(|x| x.as_str())
        .unwrap_or("admin")
        .to_string();

    let idem_key = body
        .get("idempotencyKey")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(key) = &idem_key {
        let rec_key = format!("rotate_key:{}:{}", id, key);
        if state.get("idempotencyRecords").and_then(|r| r.get(&rec_key)).is_some() {
            let typed: RegisteredUserInternal = serde_json::from_value(current).map_err(|_| {
                err_at(500, "Data akun tidak valid.")
            })?;
            let sanitized = serde_json::to_value(auth::sanitize_user_for_admin(&typed, store::now_ms()))
                .unwrap_or(Value::Null);
            return Ok(json!({
                "ok": true,
                "user": sanitized,
                "issuedKey": Value::Null,
                "idempotentReplay": true,
            }));
        }
    }

    let current_version = current.get("version").and_then(|x| x.as_i64()).unwrap_or(1);
    let user_name = jsonutil::get_str_or(&current, "name", "").to_string();

    if let Some(expected) = body.get("expectedVersion").and_then(|x| x.as_i64()) {
        if current_version != expected {
            // Log konflik ditulis tanpa bump syncVersion (writeStoreAtomic di TS).
            let mut conflict_state = state.clone();
            add_sync_log(
                &mut conflict_state,
                json!({
                    "section": "users",
                    "action": "rotate-key",
                    "actor": actor,
                    "targetId": id,
                    "result": "conflict",
                    "summary": format!("Konflik versi rotasi key klien {}", user_name),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
            store::save_store_raw(app, &conflict_state)?;
            return Err(err_at(
                409,
                "Data klien telah diubah oleh sesi lain. Muat ulang daftar sebelum mengganti key.",
            ));
        }
    }

    let raw_key = body
        .get("secretKey")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mode = body.get("mode").and_then(|x| x.as_str());
    let generate_key = body.get("generateKey").and_then(|x| x.as_bool());

    if mode == Some("custom") && generate_key == Some(true) {
        return Err(err_at(
            400,
            "Opsi bertentangan: mode kustom tidak dapat digabung dengan generateKey=true.",
        ));
    }
    if mode == Some("auto") && generate_key == Some(false) {
        return Err(err_at(
            400,
            "Opsi bertentangan: mode otomatis bertentangan dengan generateKey=false.",
        ));
    }

    let resolved_mode: &str = if mode == Some("custom")
        || (mode != Some("auto") && !raw_key.is_empty() && generate_key != Some(true))
    {
        "custom"
    } else {
        "auto"
    };

    #[allow(unused_assignments)]
    let mut final_key = String::new();
    if resolved_mode == "custom" {
        if raw_key.is_empty() {
            return Err(err_at(400, "Secret Key baru wajib diisi pada mode key kustom."));
        }
        match auth::validate_secret_key_strength(&raw_key) {
            Ok(k) => final_key = k,
            Err(e) => {
                return Err(err_at(
                    400,
                    &if e.is_empty() {
                        "Secret Key baru tidak memenuhi kebijakan keamanan.".to_string()
                    } else {
                        e
                    },
                ))
            }
        }
    } else if !raw_key.is_empty() {
        match auth::validate_secret_key_strength(&raw_key) {
            Ok(k) => final_key = k,
            Err(e) => {
                return Err(err_at(
                    400,
                    &if e.is_empty() {
                        "Secret Key otomatis tidak memenuhi kebijakan keamanan.".to_string()
                    } else {
                        e
                    },
                ))
            }
        }
    } else {
        final_key = auth::generate_client_secret_key();
    }

    let current_hash = current.get("secretKeyHash").and_then(|x| x.as_str());
    if let Some(h) = current_hash {
        if auth::verify_secret_hash(&final_key, h) {
            return Err(err_at(400, "Key baru harus berbeda dari Secret Key aktif sebelumnya."));
        }
    }

    let fp = auth::compute_lookup_fingerprint(&signing, &final_key);
    if users.iter().any(|u| {
        jsonutil::get_str_or(u, "id", "") != id
            && u.get("secretKeyFingerprint").and_then(|x| x.as_str()) == Some(fp.as_str())
    }) {
        return Err(err_at(409, "Secret Key tersebut sudah digunakan klien lain."));
    }

    let now_iso = jsonutil::now_iso();
    let had_key = current_hash.map(|h| !h.is_empty()).unwrap_or(false);
    let mut updated = current.clone();
    jsonutil::set_str(&mut updated, "secretKeyHash", &auth::hash_secret(&final_key));
    jsonutil::set_str(&mut updated, "secretKeyFingerprint", &fp);
    jsonutil::set_str(&mut updated, "secretKeyMasked", &auth::mask_secret_key(&final_key));
    jsonutil::set_str(&mut updated, "keyMode", resolved_mode);
    jsonutil::set_str(&mut updated, "authMethod", "secret_key");
    let tv = updated.get("tokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
    jsonutil::set_i64(&mut updated, "tokenVersion", tv + 1);
    jsonutil::set_i64(&mut updated, "version", current_version + 1);
    jsonutil::set_str(&mut updated, "updatedAt", &now_iso);

    let user_id = id.to_string();
    let typed: RegisteredUserInternal = serde_json::from_value(updated.clone())
        .map_err(|_| err_at(500, "Data akun tidak valid."))?;
    let sanitized = serde_json::to_value(auth::sanitize_user_for_admin(&typed, store::now_ms()))
        .unwrap_or(Value::Null);
    let summary_prefix = if had_key { "Rotasi" } else { "Penerbitan" };
    let issued_key = final_key.clone();
    let idem_payload = idem_key.clone();

    store::mutate_store(
        app,
        json!({"type": "session_invalidated", "section": "users", "userId": user_id}),
        move |v| {
            if let Some(arr) = users_array_mut(v) {
                if let Some(pos) = find_user_index(arr, &user_id) {
                    arr[pos] = updated.clone();
                }
            }
            if let Some(key) = &idem_payload {
                let rec_key = format!("rotate_key:{}:{}", user_id, key);
                if let Some(o) = v.as_object_mut() {
                    let records = o
                        .entry("idempotencyRecords".to_string())
                        .or_insert_with(|| json!({}));
                    if let Some(ro) = records.as_object_mut() {
                        ro.insert(
                            rec_key,
                            json!({
                                "action": "rotate_key",
                                "resourceId": user_id,
                                "status": 200,
                                "createdAt": now_iso,
                            }),
                        );
                    }
                }
            }
            add_sync_log(
                v,
                json!({
                    "section": "users",
                    "action": "rotate-key",
                    "actor": actor,
                    "targetId": user_id,
                    "result": "success",
                    "summary": format!("{} Secret Key klien {} (sesi lama dibatalkan)", summary_prefix, typed.name),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
        },
    )?;

    Ok(json!({
        "ok": true,
        "user": sanitized,
        "issuedKey": issued_key,
        "idempotentReplay": false,
    }))
}
