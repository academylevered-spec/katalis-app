//! SSE realtime — port app/api/sync/stream/route.ts.
//! Event: connected, catalog_updated, admin_updated, request_updated, session_invalidated.

use std::convert::Infallible;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::Stream;
use serde_json::{json, Value};
use std::time::Duration;

use tokio_stream::StreamExt;

use crate::auth;
use crate::core_auth::{authenticate, Authed};
use crate::error::ApiError;
use crate::state::AppState;
use crate::store;
use tokio::sync::broadcast;

fn sse_json(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string())
}

pub async fn sync_stream(
    State(app): State<std::sync::Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let auth: Authed = authenticate(&app, &headers)?;

    let secret = auth::secret_for(&app)?;
    let token_version = auth.payload.tv;
    let user_id = auth.session.id.clone();
    let role = auth.session.role.clone();

    let snap = store::load_store(&app)?;
    let snapshot = store::get_workspace_snapshot_value(&snap);
    let mut last_observed = snapshot
        .get("syncVersion")
        .and_then(|x| x.as_i64())
        .unwrap_or(1);

    let connected = Event::default()
        .event("connected")
        .data(sse_json(&json!({
            "syncVersion": last_observed,
            "updatedAt": snapshot.get("updatedAt").cloned().unwrap_or(Value::Null),
        })));

    let mut rx = app.bus.subscribe();
    let app_for_stream = app.clone();

    let stream = futures::stream::once(async move { Ok::<_, Infallible>(connected) }).chain(
        futures::stream::unfold(
            (rx, app_for_stream, last_observed, secret, user_id, role, token_version),
            |(mut rx, app, mut last_observed, secret, user_id, role, token_version)| async move {
                let mut tick = tokio::time::interval(Duration::from_millis(2_500));
                tick.tick().await; // poll pertama langsung
                loop {
                    tokio::select! {
                        biased;
                        ev = rx.recv() => {
                            let payload = match ev {
                                Ok(v) => v,
                                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(broadcast::error::RecvError::Closed) => return None,
                            };
                            let kind = crate::jsonutil::get_str_or(&payload, "type", "");
                            let ev_sync_version = payload.get("syncVersion").and_then(|x| x.as_i64()).unwrap_or(0);
                            if ev_sync_version > last_observed {
                                last_observed = ev_sync_version;
                            }
                            if kind == "session_invalidated" && role == "member" {
                                let ev_user = crate::jsonutil::get_str_or(&payload, "userId", "");
                                if ev_user == user_id.as_str() {
                                    let out = Event::default().event("session_invalidated").data(sse_json(&json!({
                                        "reason": "Akses akun Anda telah diubah atau Secret Key diganti oleh Admin."
                                    })));
                                    return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                                }
                                continue;
                            }
                            if kind == "admin_updated" && role != "admin" {
                                continue;
                            }
                            if kind == "request_updated" {
                                let ev_user = crate::jsonutil::get_str_or(&payload, "userId", "");
                                if role != "admin" && !ev_user.is_empty() && ev_user != user_id.as_str() {
                                    continue;
                                }
                                let out = Event::default().event("request_updated").data(sse_json(&json!({
                                    "type": "request_updated",
                                    "scope": "requests",
                                    "syncVersion": ev_sync_version,
                                    "ids": payload.get("ids").cloned().unwrap_or(json!([])),
                                    "timestamp": crate::jsonutil::get_str_or(&payload, "timestamp", ""),
                                })));
                                return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                            }
                            if kind == "catalog_updated" || kind == "admin_updated" {
                                let scope = crate::jsonutil::get_str_or(&payload, "scope", "")
                                    .to_string();
                                let scope = if scope.is_empty() {
                                    let section = crate::jsonutil::get_str_or(&payload, "section", "");
                                    if section == "categories" { "categories".to_string() } else { "all".to_string() }
                                } else { scope };
                                let out = Event::default().event(kind).data(sse_json(&json!({
                                    "type": kind,
                                    "scope": scope,
                                    "syncVersion": ev_sync_version,
                                    "ids": payload.get("ids").cloned().unwrap_or(json!([])),
                                    "timestamp": crate::jsonutil::get_str_or(&payload, "timestamp", ""),
                                })));
                                return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                            }
                            // event lain: kirim apa adanya dengan scope all
                            let out = Event::default().event(kind).data(sse_json(&json!({
                                "type": kind,
                                "scope": "all",
                                "syncVersion": ev_sync_version,
                                "timestamp": crate::jsonutil::get_str_or(&payload, "timestamp", ""),
                            })));
                            return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                        }
                        _ = tokio::time::sleep(Duration::from_millis(2_500)) => {
                            // Cek sinkron lintas proses: validitas sesi + syncVersion dari disk.
                            let state = match store::load_store(&app) {
                                Ok(v) => v,
                                Err(_) => continue,
                            };
                            if role == "member" {
                                if store::validate_active_member_session(&state, &user_id, Some(token_version)).is_err() {
                                    let out = Event::default().event("session_invalidated").data(sse_json(&json!({
                                        "reason": "Sesi Anda tidak lagi valid."
                                    })));
                                    return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                                }
                            } else if role == "admin" {
                                if store::validate_active_admin_session(&state, Some(token_version)).is_err() {
                                    let out = Event::default().event("session_invalidated").data(sse_json(&json!({
                                        "reason": "Sesi Administrator telah berakhir."
                                    })));
                                    return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                                }
                            }
                            let latest = state.get("syncVersion").and_then(|x| x.as_i64()).unwrap_or(1);
                            if latest > last_observed {
                                last_observed = latest;
                                let out = Event::default().event("catalog_updated").data(sse_json(&json!({
                                    "type": "catalog_updated",
                                    "scope": "all",
                                    "syncVersion": latest,
                                    "timestamp": crate::jsonutil::get_str_or(&state, "updatedAt", ""),
                                })));
                                return Some((Ok(out), (rx, app, last_observed, secret, user_id, role, token_version)));
                            }
                        }
                    }
                }
            },
        )
        .map(|item| item.map_err(|e: Infallible| match e {})),
    );

    let _ = secret;
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(25))
            .text("keepalive"),
    ))
}

#[allow(dead_code)]
fn unused(_: &AppState) {}
