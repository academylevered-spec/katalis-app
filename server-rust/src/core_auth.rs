//! Middleware auth untuk handler Rust — port lib/api-auth.ts.

use axum::http::HeaderMap;
use serde_json::json;

use crate::auth;
use crate::error::ApiError;
use crate::state::AppState;
use crate::store;
use crate::types::{SessionTokenPayload, SessionUser};

pub struct Authed {
    pub session: SessionUser,
    pub payload: SessionTokenPayload,
}

fn unauthorized(body: serde_json::Value) -> ApiError {
    ApiError::with_body(axum::http::StatusCode::UNAUTHORIZED, body)
}

/// Port authenticateRequest().
pub fn authenticate(app: &AppState, headers: &HeaderMap) -> Result<Authed, ApiError> {
    let Some(token) = auth::extract_bearer_token(headers) else {
        return Err(unauthorized(json!({
            "ok": false,
            "error": "Sesi login diperlukan. Silakan masuk terlebih dahulu."
        })));
    };

    let secret = auth::secret_for(app)?;
    let Some(decoded) = auth::verify_session_token(&secret, &token) else {
        return Err(unauthorized(json!({
            "ok": false,
            "error": "Token sesi tidak valid atau sudah kedaluwarsa."
        })));
    };

    let state = store::load_store(app)?;

    if decoded.role == "admin" {
        if let Err(reason) = store::validate_active_admin_session(&state, Some(decoded.tv)) {
            return Err(unauthorized(json!({
                "ok": false,
                "error": reason,
                "code": "ADMIN_SESSION_REVOKED"
            })));
        }
        return Ok(Authed {
            session: SessionUser {
                id: "admin".into(),
                role: "admin".into(),
                name: "Administrator".into(),
                identifier: "Admin Secret Key".into(),
                expires_at: None,
                remaining_days: None,
            },
            payload: decoded,
        });
    }

    match store::validate_active_member_session(&state, &decoded.sub, Some(decoded.tv)) {
        Ok(user) => Ok(Authed {
            session: SessionUser {
                id: user.id.clone(),
                role: "member".into(),
                name: user.name.clone(),
                identifier: if !user.email.is_empty() {
                    user.email.clone()
                } else if !user.phone.is_empty() {
                    user.phone.clone()
                } else {
                    user.secret_key_masked.clone().unwrap_or_else(|| user.name.clone())
                },
                expires_at: Some(user.expires_at.clone()),
                remaining_days: Some(user.remaining_days),
            },
            payload: decoded,
        }),
        Err((reason, code)) => {
            let status = if code == "TOKEN_VERSION_MISMATCH" {
                axum::http::StatusCode::UNAUTHORIZED
            } else {
                axum::http::StatusCode::FORBIDDEN
            };
            Err(ApiError::with_body(
                status,
                json!({
                    "ok": false,
                    "error": reason,
                    "code": if code == "TOKEN_VERSION_MISMATCH" { code } else { "ACCESS_EXPIRED_OR_REVOKED".to_string() }
                }),
            ))
        }
    }
}

/// Port requireAdminRequest().
pub fn require_admin(app: &AppState, headers: &HeaderMap) -> Result<Authed, ApiError> {
    let authed = authenticate(app, headers)?;
    if authed.session.role != "admin" {
        return Err(ApiError::forbidden("Akses khusus Administrator diperlukan."));
    }
    Ok(authed)
}
