//! Router thumbnails — [MILIK AGEN R3].
//! GET /api/thumbs/{key}, GET+POST+DELETE /api/admin/thumbnails.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::Router;
use serde_json::Value;

use crate::core_auth::require_admin;
use crate::error::ApiError;
use crate::routes::core::SharedState;
use crate::thumbs;

pub async fn get_thumb(
    State(app): State<SharedState>,
    Path(key): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    thumbs::handle_get_thumb(Arc::clone(&app), &key).await
}

pub async fn admin_thumbnails_get(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Result<axum::response::Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let filter = params.get("filter").cloned().unwrap_or_else(|| "all".to_string());
    thumbs::handle_admin_thumbnails_with_filter(Arc::clone(&app), "GET", None, &filter).await
}

pub async fn admin_thumbnails_post(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let payload: Option<Value> = if body.is_empty() {
        None
    } else {
        serde_json::from_slice(&body).ok()
    };
    thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", payload.as_ref()).await
}

pub async fn admin_thumbnails_delete(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, ApiError> {
    let _authed = require_admin(&app, &headers)?;
    let payload: Option<Value> = if body.is_empty() {
        None
    } else {
        serde_json::from_slice(&body).ok()
    };
    thumbs::handle_admin_thumbnails(Arc::clone(&app), "DELETE", payload.as_ref()).await
}

pub fn thumbs_router() -> Router<SharedState> {
    Router::new()
        .route("/api/thumbs/{key}", get(get_thumb))
        .route(
            "/api/admin/thumbnails",
            get(admin_thumbnails_get)
                .post(admin_thumbnails_post)
                .delete(admin_thumbnails_delete),
        )
}
