//! Reverse proxy ke Next.js internal (127.0.0.1:3102).
//! Semua path non-API + /api/admin/imports/** diteruskan apa adanya.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::state::AppState;

const MAX_PROXY_BODY: usize = 64 * 1024 * 1024;

fn is_hop_by_hop(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
    )
}

pub async fn proxy_to_next(State(app): State<std::sync::Arc<AppState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = match axum::body::to_bytes(body, MAX_PROXY_BODY).await {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"ok": false, "error": "Payload terlalu besar."})),
            )
                .into_response()
        }
    };

    let path_q = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| parts.uri.path().to_string());
    let url = format!("{}{}", app.config.internal_origin.trim_end_matches('/'), path_q);

    let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())
        .unwrap_or(reqwest::Method::GET);

    let mut out = app.http.request(method, &url);
    for (name, value) in parts.headers.iter() {
        let name_str = name.as_str();
        if is_hop_by_hop(name_str) || name_str.eq_ignore_ascii_case("host") {
            continue;
        }
        if let Ok(v) = value.to_str() {
            out = out.header(name_str, v);
        }
    }
    if !bytes.is_empty() {
        out = out.body(bytes.to_vec());
    }

    match out.send().await {
        Ok(resp) => {
            let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let mut builder = Response::builder().status(status);
            let headers_mut = builder.headers_mut().expect("headers");
            for (name, value) in resp.headers().iter() {
                let name_str = name.as_str();
                if is_hop_by_hop(name_str) || name_str.eq_ignore_ascii_case("content-length") {
                    continue;
                }
                if let (Ok(n), Ok(v)) = (
                    axum::http::HeaderName::from_bytes(name_str.as_bytes()),
                    axum::http::HeaderValue::from_bytes(value.as_bytes()),
                ) {
                    headers_mut.insert(n, v);
                }
            }
            let stream = resp.bytes_stream();
            builder
                .body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
        }
        Err(_) => (
            StatusCode::BAD_GATEWAY,
            axum::Json(json!({
                "ok": false,
                "error": "Lapisan UI belum siap (Next.js internal tidak merespons)."
            })),
        )
            .into_response(),
    }
}

#[allow(dead_code)]
fn unused_headers(_: &HeaderMap) {}
