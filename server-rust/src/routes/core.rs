//! Router core (auth + user + settings + overview). Port kontrak 1:1 dari app/api/**.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::admin_ops;
use crate::auth;
use crate::core_auth::{authenticate, require_admin};
use crate::error::ApiError;
use crate::state::{check_rate_limit, get_client_ip, AppState};
use crate::store;
use crate::users;

pub type SharedState = Arc<AppState>;

async fn read_json(body: axum::body::Bytes) -> Result<Value, ApiError> {
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&body)
        .map_err(|_| ApiError::bad_request("Payload JSON tidak valid."))
}

fn no_store(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    resp
}

fn ok_json(v: Value) -> Response {
    (StatusCode::OK, Json(v)).into_response()
}

// ============ AUTH ============

pub async fn login(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let client_ip = get_client_ip(&headers);
    let (allowed, retry_after) = check_rate_limit(&app, &format!("login:{}", client_ip), 15, 60_000);
    if !allowed {
        return Err(ApiError::with_body(
            StatusCode::TOO_MANY_REQUESTS,
            json!({
                "ok": false,
                "error": format!("Terlalu banyak percobaan masuk. Coba lagi dalam {} detik.", retry_after)
            }),
        ));
    }

    let payload = read_json(body).await?;
    let identifier = payload.get("identifier").and_then(|x| x.as_str()).unwrap_or("");
    let secret_key = payload.get("secretKey").and_then(|x| x.as_str());

    let result = users::authenticate_unified_identifier(
        &app,
        identifier,
        secret_key,
        chrono::Utc::now().timestamp_millis(),
    )?;

    let secret = auth::secret_for(&app)?;
    if result.role == "admin" {
        let token = auth::sign_session_token(&secret, "admin", "admin", result.admin_token_version, 1000 * 60 * 60 * 12);
        return Ok(no_store(ok_json(json!({
            "ok": true,
            "role": "admin",
            "matchedBy": result.matched_by,
            "token": token,
            "user": {
                "id": "admin",
                "role": "admin",
                "name": "Administrator",
                "identifier": result.identifier,
                "expiresAt": Value::Null,
                "remainingDays": Value::Null,
            }
        }))));
    }

    let u = result.user.ok_or_else(|| ApiError::unauthorized("Kredensial tidak valid."))?;
    let (remaining_days, _) = auth::compute_remaining_days(&u.expires_at, chrono::Utc::now().timestamp_millis());
    let exp_ms = crate::jsonutil::parse_iso_ms(&u.expires_at)
        .map(|e| (e - chrono::Utc::now().timestamp_millis()).max(60_000))
        .unwrap_or(60_000);
    let ttl = exp_ms.min(1000 * 60 * 60 * 24 * 7);
    let token = auth::sign_session_token(&secret, &u.id, "member", u.token_version.unwrap_or(1), ttl);
    let identifier_out = if !u.email.is_empty() {
        u.email.clone()
    } else if !u.phone.is_empty() {
        u.phone.clone()
    } else {
        u.secret_key_masked.clone().unwrap_or_else(|| u.name.clone())
    };
    Ok(no_store(ok_json(json!({
        "ok": true,
        "role": "member",
        "matchedBy": result.matched_by,
        "token": token,
        "user": {
            "id": u.id,
            "role": "member",
            "name": u.name,
            "identifier": identifier_out,
            "expiresAt": u.expires_at,
            "remainingDays": remaining_days,
        }
    }))))
}

pub async fn me(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let authed = authenticate(&app, &headers)?;
    Ok(ok_json(json!({ "ok": true, "user": authed.session })))
}

pub async fn session_config(State(app): State<SharedState>) -> Result<Response, ApiError> {
    let (needs, env_configured) = users::needs_admin_setup(&app)?;
    Ok(ok_json(json!({
        "ok": true,
        "needsAdminSetup": needs,
        "envAdminConfigured": env_configured
    })))
}

pub async fn admin_bootstrap(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let client_ip = get_client_ip(&headers);
    let (allowed, retry_after) = check_rate_limit(&app, &format!("admin-bootstrap:{}", client_ip), 8, 15 * 60_000);
    if !allowed {
        return Err(ApiError::with_body(
            StatusCode::TOO_MANY_REQUESTS,
            json!({
                "ok": false,
                "error": format!("Terlalu banyak percobaan setup admin. Coba lagi dalam {} detik.", retry_after)
            }),
        ));
    }

    let payload = read_json(body).await?;
    let secret_key = payload.get("secretKey").and_then(|x| x.as_str()).unwrap_or("");
    let bootstrap_token = headers
        .get("x-bootstrap-token")
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .or_else(|| payload.get("bootstrapToken").and_then(|x| x.as_str()).map(String::from));

    let admin_token_version = users::claim_initial_admin_secret(&app, secret_key, bootstrap_token.as_deref())?;

    let secret = auth::secret_for(&app)?;
    let token = auth::sign_session_token(&secret, "admin", "admin", admin_token_version, 1000 * 60 * 60 * 12);
    Ok(no_store(ok_json(json!({
        "ok": true,
        "token": token,
        "user": {
            "id": "admin",
            "role": "admin",
            "name": "Administrator",
            "identifier": "Admin Secret Key",
            "expiresAt": Value::Null,
            "remainingDays": Value::Null,
        }
    }))))
}

// ============ KATALOG PUBLIK & WORKSPACE ============

pub async fn categories(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let _authed = authenticate(&app, &headers)?;
    let state = store::load_store(&app)?;
    let payload = store::list_categories_public(&state);
    let mut body = json!({ "ok": true });
    if let Some(o) = body.as_object_mut() {
        if let Some(po) = payload.as_object() {
            for (k, v) in po {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(no_store(ok_json(body)))
}

pub async fn workspace_data(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let authed = authenticate(&app, &headers)?;
    let state = store::load_store(&app)?;
    let snapshot = store::get_workspace_snapshot_value(&state);
    let scope = params.get("scope").cloned().unwrap_or_else(|| "all".into());

    let mut payload = json!({
        "ok": true,
        "user": authed.session,
        "syncVersion": snapshot.get("syncVersion").cloned().unwrap_or(Value::from(1)),
        "updatedAt": snapshot.get("updatedAt").cloned().unwrap_or(Value::Null),
    });
    let scoped = match scope.as_str() {
        "content" => Some("videos"),
        "products" => Some("products"),
        "keywords" => Some("keywords"),
        "categories" => Some("categories"),
        "product_view" => Some("productViewRecords"),
        _ => None,
    };
    if let Some(field) = scoped {
        if let Some(o) = payload.as_object_mut() {
            o.insert(field.into(), snapshot.get(field).cloned().unwrap_or(Value::Null));
        }
    } else if let (Some(po), Some(bo)) = (snapshot.as_object(), payload.as_object_mut()) {
        for (k, v) in po {
            bo.insert(k.clone(), v.clone());
        }
    }
    Ok(no_store(ok_json(payload)))
}

// ============ PRODUCT REQUESTS (member) ============

pub async fn my_requests(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let authed = authenticate(&app, &headers)?;
    if authed.session.role != "member" {
        return Err(ApiError::forbidden("Endpoint ini khusus akun member."));
    }
    let state = store::load_store(&app)?;
    let requests = store::list_my_product_requests(&state, &authed.session.id);
    let (used, limit, reset_at) = store::count_user_requests_today(&state, &authed.session.id);
    Ok(no_store(ok_json(json!({
        "ok": true,
        "requests": requests,
        "quota": {
            "used": used,
            "limit": limit,
            "remaining": (limit - used).max(0),
            "resetAt": reset_at,
        }
    }))))
}

pub async fn create_request(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = authenticate(&app, &headers)?;
    if authed.session.role != "member" {
        return Err(ApiError::forbidden("Endpoint ini khusus akun member."));
    }
    let payload = read_json(body).await?;

    let product_id_field = payload
        .get("productId")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let product_url_field = payload.get("productUrl").and_then(|x| x.as_str()).unwrap_or("");
    let product_id = if !product_id_field.is_empty() {
        product_id_field.trim()
    } else {
        product_url_field.trim()
    };

    let outcome = store::create_product_request(
        &app,
        &authed.session.id,
        product_id,
        product_url_field,
        payload.get("requestTypes"),
        payload.get("note").and_then(|x| x.as_str()).unwrap_or(""),
    )?;

    let mut body_out = outcome.body;
    if outcome.status >= 400 {
        if let Some(o) = body_out.as_object_mut() {
            o.entry("remaining".to_string()).or_insert(Value::from(0));
        }
    }
    Ok((
        StatusCode::from_u16(outcome.status).unwrap_or(StatusCode::BAD_REQUEST),
        Json(body_out),
    )
        .into_response())
}

// ============ ADMIN: SETTINGS, GENERATE-KEY, OVERVIEW ============

pub async fn admin_settings_get(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let state = store::load_store(&app)?;
    Ok(no_store(ok_json(json!({
        "ok": true,
        "dailyProductRequestLimit": store::get_daily_request_limit(&state)
    }))))
}

pub async fn admin_settings_patch(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let payload = read_json(body).await?;
    let raw = payload.get("dailyProductRequestLimit").and_then(|x| {
        x.as_f64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))
    });
    let Some(raw) = raw else {
        return Err(ApiError::bad_request("Batas harian harus berupa angka 1-100."));
    };
    if !raw.is_finite() || raw < 1.0 || raw > 100.0 {
        return Err(ApiError::bad_request("Batas harian harus berupa angka 1-100."));
    }
    let limit = store::set_daily_request_limit(&app, raw)?;
    Ok(no_store(ok_json(json!({ "ok": true, "dailyProductRequestLimit": limit }))))
}

pub async fn admin_generate_key(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let key = auth::generate_client_secret_key();
    Ok(no_store(ok_json(json!({ "ok": true, "key": key, "algorithm": "CSPRNG-160" }))))
}

pub async fn admin_overview(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let state = store::load_store(&app)?;
    let python_available = admin_ops::is_python_sync_available(&app);
    let mut body = json!({ "ok": true });
    if let Some(o) = body.as_object_mut() {
        let overview = store::get_admin_overview_value(&state, python_available);
        if let Some(oo) = overview.as_object() {
            for (k, v) in oo {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(no_store(ok_json(body)))
}

pub fn core_router() -> Router<SharedState> {
    Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/me", get(me))
        .route("/api/auth/session-config", get(session_config))
        .route("/api/auth/admin-bootstrap", post(admin_bootstrap))
        .route("/api/categories", get(categories))
        .route("/api/workspace/data", get(workspace_data))
        .route("/api/requests", get(my_requests).post(create_request))
        .route("/api/admin/settings", get(admin_settings_get).patch(admin_settings_patch))
        .route("/api/admin/generate-key", post(admin_generate_key))
        .route("/api/admin/overview", get(admin_overview))
        .route("/api/health", get(|| async { ok_json(json!({"ok": true, "engine": "rust"})) }))
}

#[allow(unused)]
fn unused(path: Path<String>) -> Path<String> {
    path
}
