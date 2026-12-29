//! Router product view — [MILIK AGEN R2].
//! POST /api/product-view, GET /api/product-view/download-image.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::Router;
use serde_json::Value;

use crate::core_auth::authenticate;
use crate::error::ApiError;
use crate::product_view;
use crate::routes::core::SharedState;

pub async fn product_view(
    State(app): State<SharedState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, ApiError> {
    let authed = authenticate(&app, &headers)?;
    let payload: Value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            ApiError::with_code(
                axum::http::StatusCode::BAD_REQUEST,
                "Payload JSON tidak valid.",
                "INVALID_INPUT",
            )
        })?
    };
    product_view::handle_product_view(app, &authed.session, &payload).await
}

pub async fn download_image(
    State(app): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<axum::response::Response, ApiError> {
    let _authed = authenticate(&app, &headers)?;
    let url = params.get("url").cloned().unwrap_or_default();
    let filename = params.get("filename").cloned();
    let format = params.get("format").cloned().unwrap_or_else(|| "jpeg".into());
    product_view::handle_download_image(Arc::clone(&app), &url, filename.as_deref(), &format).await
}

pub fn product_view_router() -> Router<SharedState> {
    Router::new()
        .route("/api/product-view", post(product_view))
        .route(
            "/api/product-view/download-image",
            axum::routing::get(download_image),
        )
}
