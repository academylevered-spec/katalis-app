//! Router admin — [MILIK AGEN R4]. Port kontrak 1:1 dari app/api/admin/**:
//! catalog (POST/DELETE), categories (+merge), requests (+[id]), users (+[id],
//! rotate-key), security. /api/admin/imports/** TIDAK di sini (tetap proxy Next).

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::admin_ops;
use crate::core_auth::require_admin;
use crate::error::ApiError;
use crate::state::{get_client_ip, AppState};
use crate::store;
use crate::users;
use crate::routes::core::SharedState;

async fn read_json(body: axum::body::Bytes) -> Result<Value, ApiError> {
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Payload JSON tidak valid."))
}

fn no_store(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    resp
}

fn no_store_only(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    resp
}

fn ok_json(v: Value) -> Response {
    (StatusCode::OK, Json(v)).into_response()
}

fn status_json(status: StatusCode, v: Value) -> Response {
    (status, Json(v)).into_response()
}

/// Port checkSlidingWindowRateLimit() — versi lokal dengan retryAfterSeconds.
fn check_rate_limit(app: &AppState, bucket_key: &str, max_requests: usize, window_ms: i64) -> (bool, i64) {
    let now = chrono::Utc::now().timestamp_millis();
    let cutoff = now - window_ms;
    let mut buckets = app.rate.lock().unwrap();
    let existing = buckets.entry(bucket_key.to_string()).or_default();
    existing.retain(|&ts| ts > cutoff);
    if existing.len() >= max_requests {
        let oldest = existing.first().copied().unwrap_or(now);
        let retry_after_ms = (oldest + window_ms - now).max(1000);
        return (false, (retry_after_ms as f64 / 1000.0).ceil() as i64);
    }
    existing.push(now);
    if buckets.len() > 2000 {
        for (_, list) in buckets.iter_mut() {
            list.retain(|&ts| ts > cutoff);
        }
        buckets.retain(|_, list| !list.is_empty());
    }
    (true, 0)
}

fn rate_limited_response(message: String, retry_after: i64) -> Response {
    let mut resp = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "ok": false, "error": message })),
    )
        .into_response();
    let headers = resp.headers_mut();
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    if let (Ok(k), Ok(v)) = (
        axum::http::HeaderName::from_bytes(b"retry-after"),
        axum::http::HeaderValue::from_str(&retry_after.to_string()),
    ) {
        headers.insert(k, v);
    }
    resp
}

fn no_store_json(status: StatusCode, v: Value) -> Response {
    no_store(status_json(status, v))
}

fn no_store_json_plain(status: StatusCode, v: Value) -> Response {
    no_store_only(status_json(status, v))
}

const VALID_SECTIONS: &[&str] = &["content", "products", "keywords", "product-view"];

fn js_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        _ => false,
    }
}

// ============ CATALOG ============

pub async fn admin_catalog_post(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;

    let payload = read_json(body).await?;
    let section = payload.get("section").and_then(|x| x.as_str()).unwrap_or("");
    if !VALID_SECTIONS.contains(&section) {
        return Err(ApiError::bad_request("Section katalog tidak valid."));
    }

    let raw_json: String = if payload.get("rawJson").map(|x| x.is_string()).unwrap_or(false) {
        payload
            .get("rawJson")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    } else if payload.get("item").is_some() {
        serde_json::to_string(payload.get("item").unwrap_or(&Value::Null)).unwrap_or_default()
    } else {
        String::new()
    };

    if raw_json.trim().is_empty() {
        return Err(ApiError::bad_request("Data JSON, URL, atau item input kosong."));
    }
    if raw_json.len() > 2_000_000 {
        return Err(ApiError::bad_request("Ukuran input melebihi batas 2MB."));
    }

    let enrich = js_bool(payload.get("enrich"));
    let dry_run = js_bool(payload.get("dryRun"));

    let validation = admin_ops::validate_with_python(&app, section, &raw_json, enrich).await?;
    if !validation.ok || validation.items.is_empty() {
        return Err(ApiError::with_body(
            StatusCode::BAD_REQUEST,
            json!({
                "ok": false,
                "error": validation.errors.first().cloned().unwrap_or_else(|| "Input gagal melewati validasi skema katalog.".to_string()),
                "errors": validation.errors,
                "engine": validation.engine,
            }),
        ));
    }

    if dry_run {
        return Ok(no_store_json(
            StatusCode::OK,
            json!({
                "ok": true,
                "dryRun": true,
                "count": validation.items.len(),
                "engine": validation.engine,
                "stats": validation.stats,
                "warnings": validation.errors,
                "items": validation.items,
            }),
        ));
    }

    let action = if payload.get("rawJson").map(|x| x.is_string()).unwrap_or(false) {
        "json-import"
    } else {
        "create"
    };
    let saved = admin_ops::upsert_catalog_items(
        &app,
        section,
        validation.items.clone(),
        &validation.engine,
        action,
    )?;

    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "dryRun": false,
            "syncVersion": saved.get("syncVersion").cloned().unwrap_or(Value::from(1)),
            "count": saved.get("count").cloned().unwrap_or(Value::from(0)),
            "engine": validation.engine,
            "stats": validation.stats,
            "warnings": validation.errors,
            "items": validation.items,
        }),
    ))
}

pub async fn admin_catalog_delete(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;

    let payload = read_json(body).await?;
    let section = payload.get("section").and_then(|x| x.as_str()).unwrap_or("");
    let id = payload
        .get("id")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    if !VALID_SECTIONS.contains(&section) || id.is_empty() {
        return Err(ApiError::bad_request("Section dan ID item wajib diisi."));
    }

    let removed = admin_ops::delete_catalog_item(&app, section, &id)?;
    if !removed {
        return Err(ApiError::not_found("Item tidak ditemukan di katalog."));
    }
    Ok(no_store_json(StatusCode::OK, json!({ "ok": true })))
}

// ============ CATEGORIES ============

fn list_categories_payload(app: &AppState) -> Result<Value, ApiError> {
    let state = store::load_store(app)?;
    Ok(admin_ops::list_admin_categories(&state))
}

pub async fn admin_categories_get(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;
    let latest = list_categories_payload(&app)?;
    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "nodes": latest.get("nodes").cloned().unwrap_or(json!([])),
            "tree": latest.get("tree").cloned().unwrap_or(json!([])),
            "syncVersion": latest.get("syncVersion").cloned().unwrap_or(Value::from(1)),
        }),
    ))
}

fn category_rate_limit(app: &AppState, actor: &str, headers: &HeaderMap, bucket: &str, max: usize, msg: &str) -> Result<(), Response> {
    let ip = get_client_ip(headers);
    let (allowed, retry_after) = check_rate_limit(app, &format!("{}:{}:{}", bucket, actor, ip), max, 60_000);
    if !allowed {
        return Err(rate_limited_response(msg.to_string(), retry_after));
    }
    Ok(())
}

pub async fn admin_categories_post(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };
    if let Err(resp_err) = category_rate_limit(
        &app,
        &actor,
        &headers,
        "admin-categories",
        120,
        "Terlalu banyak permintaan pengelolaan kategori. Coba lagi sebentar.",
    ) {
        return Ok(resp_err);
    }

    let payload = read_json(body).await?;

    let raw_status = payload.get("status").and_then(|x| x.as_str());
    let status = match raw_status {
        Some("active") | Some("hidden") | Some("pending_review") => Some(Value::String(raw_status.unwrap().to_string())),
        _ => None,
    };

    let input = json!({
        "name": payload.get("name").and_then(|x| x.as_str()).unwrap_or(""),
        "parentId": payload.get("parentId").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "sortOrder": payload.get("sortOrder").and_then(|x| x.as_f64()).map(|f| Value::from(f as i64)).unwrap_or(Value::Null),
        "status": status.unwrap_or(Value::Null),
        "isAutoCreated": js_bool(payload.get("isAutoCreated")),
        "aliases": payload.get("aliases").and_then(|x| x.as_array()).map(|a| {
            Value::Array(a.iter().map(|v| Value::String(v.as_str().unwrap_or("").trim().to_string())).filter(|s| !s.as_str().unwrap_or("").is_empty()).collect())
        }).unwrap_or(Value::Null),
        "visualKey": payload.get("visualKey").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "actor": actor,
    });

    let res = admin_ops::create_category_node(&app, &input, &actor)?;
    let latest = list_categories_payload(&app)?;
    Ok(no_store_json(
        StatusCode::CREATED,
        json!({
            "ok": true,
            "category": res.get("category").cloned().unwrap_or(Value::Null),
            "syncVersion": res.get("syncVersion").cloned().unwrap_or(Value::from(1)),
            "nodes": latest.get("nodes").cloned().unwrap_or(json!([])),
            "tree": latest.get("tree").cloned().unwrap_or(json!([])),
        }),
    ))
}

pub async fn admin_categories_patch(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };
    if let Err(resp_err) = category_rate_limit(
        &app,
        &actor,
        &headers,
        "admin-categories",
        120,
        "Terlalu banyak permintaan pengelolaan kategori. Coba lagi sebentar.",
    ) {
        return Ok(resp_err);
    }

    let payload = read_json(body).await?;
    let id = payload
        .get("id")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if id.is_empty() {
        return Err(ApiError::bad_request("ID kategori wajib diisi."));
    }

    let raw_status = payload.get("status").and_then(|x| x.as_str());
    let status = match raw_status {
        Some("active") | Some("hidden") | Some("pending_review") => Some(Value::String(raw_status.unwrap().to_string())),
        _ => None,
    };
    let move_direction = match payload.get("moveDirection").and_then(|x| x.as_str()) {
        Some("up") | Some("down") => Some(Value::String(payload.get("moveDirection").unwrap().as_str().unwrap().to_string())),
        _ => None,
    };

    let patch = json!({
        "name": payload.get("name").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "sortOrder": payload.get("sortOrder").and_then(|x| x.as_f64()).map(|f| Value::from(f as i64)).unwrap_or(Value::Null),
        "isActive": payload.get("isActive").and_then(|x| x.as_bool()).map(Value::Bool).unwrap_or(Value::Null),
        "status": status.unwrap_or(Value::Null),
        "moveDirection": move_direction.unwrap_or(Value::Null),
        "actor": actor,
    });

    let res = admin_ops::update_category_node(&app, &id, &patch, &actor)?;
    let latest = list_categories_payload(&app)?;
    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "category": res.get("category").cloned().unwrap_or(Value::Null),
            "syncVersion": res.get("syncVersion").cloned().unwrap_or(Value::from(1)),
            "nodes": latest.get("nodes").cloned().unwrap_or(json!([])),
            "tree": latest.get("tree").cloned().unwrap_or(json!([])),
        }),
    ))
}

pub async fn admin_categories_delete(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };
    if let Err(resp_err) = category_rate_limit(
        &app,
        &actor,
        &headers,
        "admin-categories",
        120,
        "Terlalu banyak permintaan pengelolaan kategori. Coba lagi sebentar.",
    ) {
        return Ok(resp_err);
    }

    let payload = read_json(body).await?;
    let id = payload
        .get("id")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if id.is_empty() {
        return Err(ApiError::bad_request("ID kategori wajib diisi."));
    }

    let options = json!({
        "reassignToReview": js_bool(payload.get("reassignToReview")),
        "actor": actor,
    });
    let res = admin_ops::delete_category_node(&app, &id, &options, &actor)?;
    let latest = list_categories_payload(&app)?;
    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "reassignedCount": res.get("reassignedCount").cloned().unwrap_or(Value::from(0)),
            "syncVersion": res.get("syncVersion").cloned().unwrap_or(Value::from(1)),
            "nodes": latest.get("nodes").cloned().unwrap_or(json!([])),
            "tree": latest.get("tree").cloned().unwrap_or(json!([])),
        }),
    ))
}

pub async fn admin_categories_merge(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };
    let ip = get_client_ip(&headers);
    let (allowed, retry_after) = check_rate_limit(
        &app,
        &format!("admin-categories-merge:{}:{}", actor, ip),
        60,
        60_000,
    );
    if !allowed {
        return Ok(rate_limited_response(
            "Terlalu banyak permintaan penggabungan kategori.".to_string(),
            retry_after,
        ));
    }

    let payload = read_json(body).await?;
    let source_id = payload
        .get("sourceId")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let target_id = payload
        .get("targetId")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if source_id.is_empty() || target_id.is_empty() {
        return Err(ApiError::bad_request("sourceId dan targetId wajib diisi."));
    }

    let input = json!({
        "sourceId": source_id,
        "targetId": target_id,
        "actor": actor,
    });
    let res = admin_ops::merge_category_nodes(&app, &input, &actor)?;
    let latest = list_categories_payload(&app)?;
    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "movedCount": res.get("movedCount").cloned().unwrap_or(Value::from(0)),
            "target": res.get("target").cloned().unwrap_or(Value::Null),
            "syncVersion": res.get("syncVersion").cloned().unwrap_or(Value::from(1)),
            "nodes": latest.get("nodes").cloned().unwrap_or(json!([])),
            "tree": latest.get("tree").cloned().unwrap_or(json!([])),
        }),
    ))
}

// ============ PRODUCT REQUESTS (admin) ============

pub async fn admin_requests_get(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;

    let status = params.get("status").cloned().unwrap_or_else(|| "all".into());
    let sort = params.get("sort").cloned().unwrap_or_else(|| "newest".into());

    let listed = admin_ops::list_admin_product_requests(&app)?;
    let mut requests: Vec<Value> = listed
        .get("requests")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    if status != "all" {
        requests.retain(|r| r.get("status").and_then(|x| x.as_str()) == Some(status.as_str()));
    }
    if sort == "requesters" {
        requests.sort_by(|a, b| {
            let ca = a.get("requesterCount").and_then(|x| x.as_i64()).unwrap_or(0);
            let cb = b.get("requesterCount").and_then(|x| x.as_i64()).unwrap_or(0);
            let ta = crate::jsonutil::parse_iso_ms(a.get("createdAt").and_then(|x| x.as_str()).unwrap_or("")).unwrap_or(0);
            let tb = crate::jsonutil::parse_iso_ms(b.get("createdAt").and_then(|x| x.as_str()).unwrap_or("")).unwrap_or(0);
            cb.cmp(&ca).then_with(|| tb.cmp(&ta))
        });
    }

    let count_status = |s: &str| -> i64 {
        requests
            .iter()
            .filter(|r| r.get("status").and_then(|x| x.as_str()) == Some(s))
            .count() as i64
    };

    Ok(no_store_json_plain(
        StatusCode::OK,
        json!({
            "ok": true,
            "requests": requests,
            "counts": {
                "pending": count_status("pending"),
                "processing": count_status("processing"),
                "available": count_status("available"),
                "rejected": count_status("rejected"),
            },
        }),
    ))
}

pub async fn admin_requests_patch(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;

    let payload = read_json(body).await?;
    let raw_status = payload.get("status").and_then(|x| x.as_str());
    let status = match raw_status {
        Some("processing") | Some("available") | Some("rejected") => raw_status.unwrap(),
        _ => {
            return Err(ApiError::bad_request(
                "Status tidak valid (processing/available/rejected).",
            ))
        }
    };

    let patch = json!({
        "status": status,
        "adminNote": payload.get("adminNote").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "publicNote": payload.get("publicNote").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "fulfilledByBatchId": payload.get("fulfilledByBatchId").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
    });

    let result = admin_ops::update_product_request_status(&app, &id, &patch, "admin")?;
    Ok(no_store_json_plain(
        StatusCode::OK,
        json!({
            "ok": true,
            "request": result.get("request").cloned().unwrap_or(Value::Null),
        }),
    ))
}

// ============ USERS ============

pub async fn admin_users_post(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };

    let payload = read_json(body).await?;

    let key_mode: Option<Value> = match payload.get("keyMode") {
        None => None,
        Some(v) => Some(match v {
            Value::String(s) => Value::String(s.clone()),
            other => Value::String(other.to_string()),
        }),
    };

    // Server tidak percaya flag client untuk verifikasi alternatif auth.
    let server_verified_alt_auth = std::env::var("VERIFIED_MEMBER_ALT_AUTH_PROVIDER")
        .ok()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let duration_days = payload
        .get("durationDays")
        .and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok())))
        .unwrap_or(30.0);

    let idempotency_key = payload
        .get("idempotencyKey")
        .and_then(|x| x.as_str())
        .map(|s| Value::String(s.to_string()))
        .or_else(|| {
            headers
                .get("x-idempotency-key")
                .and_then(|v| v.to_str().ok())
                .map(|s| Value::String(s.to_string()))
        })
        .unwrap_or(Value::Null);

    let input = json!({
        "name": payload.get("name").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::String("".into())),
        "email": payload.get("email").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "phone": payload.get("phone").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "secretKey": payload.get("secretKey").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "keyMode": key_mode.unwrap_or(Value::Null),
        "generateKey": payload.get("generateKey").and_then(|x| x.as_bool()).map(Value::Bool).unwrap_or(Value::Null),
        "hasVerifiedAuthMethod": server_verified_alt_auth,
        "durationDays": duration_days,
        "note": payload.get("note").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "idempotencyKey": idempotency_key,
        "actor": actor,
    });

    let (user, issued_key, idempotent_replay, status) =
        users::register_user(&app, &input, &actor)?;
    Ok(no_store_json(
        StatusCode::from_u16(status).unwrap_or(StatusCode::CREATED),
        json!({
            "ok": true,
            "user": user,
            "issuedKey": issued_key.map(Value::String).unwrap_or(Value::Null),
            "idempotentReplay": idempotent_replay,
        }),
    ))
}

pub async fn admin_users_patch(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };

    let payload = read_json(body).await?;

    let number_or_null = |key: &str| -> Value {
        payload
            .get(key)
            .and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok())))
            .map(Value::from)
            .unwrap_or(Value::Null)
    };

    let patch = json!({
        "name": payload.get("name").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "email": payload.get("email").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "phone": payload.get("phone").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "secretKey": payload.get("secretKey").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "durationDays": number_or_null("durationDays"),
        "extendDays": number_or_null("extendDays"),
        "status": payload.get("status").and_then(|x| x.as_str()).filter(|s| *s == "active" || *s == "revoked").map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "note": payload.get("note").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "expectedVersion": payload.get("expectedVersion").and_then(|x| x.as_i64()).map(Value::from).unwrap_or(Value::Null),
        "actor": actor,
    });

    let (user, issued_key) = users::update_user(&app, &id, &patch, &actor)?;
    let mut body = json!({ "ok": true, "user": user });
    if let Some(key) = issued_key {
        if let Some(o) = body.as_object_mut() {
            o.insert("issuedKey".into(), Value::String(key));
        }
    }
    Ok(no_store_json(StatusCode::OK, body))
}

pub async fn admin_users_delete(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };

    users::delete_user(&app, &id, &actor)?;
    Ok(no_store_json(StatusCode::OK, json!({ "ok": true })))
}

pub async fn admin_users_rotate_key(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };

    let client_ip = get_client_ip(&headers);
    let (allowed, retry_after) = check_rate_limit(&app, &format!("rotate-user:{}", client_ip), 30, 60_000);
    if !allowed {
        return Ok(rate_limited_response(
            format!("Terlalu banyak permintaan rotasi key. Coba lagi dalam {} detik.", retry_after),
            retry_after,
        ));
    }

    // Body lenien: JSON tidak valid / kosong => {} (paritas req.json().catch(() => ({})))
    let payload: Value = if body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&body).unwrap_or(json!({}))
    };

    let mode = match payload.get("mode").and_then(|x| x.as_str()) {
        Some("auto") | Some("custom") => Some(Value::String(payload.get("mode").unwrap().as_str().unwrap().to_string())),
        _ => None,
    };

    let idempotency_key = payload
        .get("idempotencyKey")
        .and_then(|x| x.as_str())
        .map(|s| Value::String(s.to_string()))
        .or_else(|| {
            headers
                .get("x-idempotency-key")
                .and_then(|v| v.to_str().ok())
                .map(|s| Value::String(s.to_string()))
        })
        .unwrap_or(Value::Null);

    let input = json!({
        "mode": mode.unwrap_or(Value::Null),
        "generateKey": payload.get("generateKey").and_then(|x| x.as_bool()).map(Value::Bool).unwrap_or(Value::Null),
        "secretKey": payload.get("secretKey").and_then(|x| x.as_str()).map(|s| Value::String(s.to_string())).unwrap_or(Value::Null),
        "expectedVersion": payload.get("expectedVersion").and_then(|x| x.as_i64()).map(Value::from).unwrap_or(Value::Null),
        "idempotencyKey": idempotency_key,
        "actor": actor,
    });

    let result = users::rotate_user_secret_key(&app, &id, &input, &actor)?;
    Ok(no_store_json(StatusCode::OK, result))
}

// ============ SECURITY ============

pub async fn admin_security_get(
    State(app): State<SharedState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_admin(&app, &headers)?;

    let info = users::get_admin_security_info(&app)?;
    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "adminEmails": crate::auth::get_admin_emails(),
            "defaultAdminEmail": info.get("defaultAdminEmail").cloned().unwrap_or(Value::Null),
            "hasStoredAdminSecret": info.get("hasStoredAdminSecret").cloned().unwrap_or(Value::Bool(false)),
            "envAdminSecretConfigured": info.get("envAdminSecretConfigured").cloned().unwrap_or(Value::Bool(false)),
        }),
    ))
}

pub async fn admin_security_post(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let authed = require_admin(&app, &headers)?;
    let actor = if authed.session.identifier.is_empty() { "admin".to_string() } else { authed.session.identifier.clone() };

    let client_ip = get_client_ip(&headers);
    let (allowed, retry_after) = check_rate_limit(&app, &format!("admin-rotate:{}", client_ip), 10, 60_000);
    if !allowed {
        return Ok(rate_limited_response(
            format!("Terlalu banyak permintaan rotasi admin key. Coba lagi dalam {} detik.", retry_after),
            retry_after,
        ));
    }

    // body boleh gagal parse => null (paritas req.json().catch(() => null))
    let payload: Option<Value> = if body.is_empty() {
        None
    } else {
        serde_json::from_slice(&body).ok()
    };

    let custom_secret: Option<String> = payload
        .as_ref()
        .and_then(|b| b.get("customSecret"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let (key, masked) = users::rotate_admin_secret_key(&app, custom_secret.as_deref(), &actor)?;
    Ok(no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "generatedKey": key,
            "masked": masked,
        }),
    ))
}

// ============ ROUTER ============

pub fn admin_router() -> Router<SharedState> {
    Router::new()
        .route("/api/admin/catalog", post(admin_catalog_post).delete(admin_catalog_delete))
        .route("/api/admin/categories", get(admin_categories_get).post(admin_categories_post).patch(admin_categories_patch).delete(admin_categories_delete))
        .route("/api/admin/categories/merge", post(admin_categories_merge))
        .route("/api/admin/requests", get(admin_requests_get))
        .route("/api/admin/requests/{id}", patch(admin_requests_patch))
        .route("/api/admin/users", post(admin_users_post))
        .route("/api/admin/users/{id}", patch(admin_users_patch).delete(admin_users_delete))
        .route("/api/admin/users/{id}/rotate-key", post(admin_users_rotate_key))
        .route("/api/admin/security", get(admin_security_get).post(admin_security_post))
}

