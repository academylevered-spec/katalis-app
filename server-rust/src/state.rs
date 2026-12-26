//! State aplikasi: cache store bersama (mtime-reload), bus SSE, rate limit, HTTP client.

use std::collections::HashMap;
use std::sync::{Mutex, RwLock};

use serde_json::Value;
use tokio::sync::broadcast;

use crate::config::Config;

#[derive(Debug, Default)]
pub struct StoreCache {
    pub value: Option<Value>,
    pub mtime: Option<std::time::SystemTime>,
}

pub struct AppState {
    pub config: Config,
    pub store_cache: RwLock<StoreCache>,
    /// Mutex serialisasi mutasi store (hindari lost-update antar request).
    pub store_write: Mutex<()>,
    pub bus: broadcast::Sender<Value>,
    pub rate: Mutex<HashMap<String, Vec<i64>>>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let (bus, _rx) = broadcast::channel(256);
        let http = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("http client");
        Self {
            config,
            store_cache: RwLock::new(StoreCache::default()),
            store_write: Mutex::new(()),
            bus,
            rate: Mutex::new(HashMap::new()),
            http,
        }
    }
}

/// Port checkSlidingWindowRateLimit().
pub fn check_rate_limit(app: &AppState, bucket_key: &str, max_requests: usize, window_ms: i64) -> (bool, usize) {
    let now = chrono::Utc::now().timestamp_millis();
    let cutoff = now - window_ms;
    let mut buckets = app.rate.lock().unwrap();
    let existing = buckets.entry(bucket_key.to_string()).or_default();
    existing.retain(|&ts| ts > cutoff);
    if existing.len() >= max_requests {
        return (false, 0);
    }
    existing.push(now);
    let allowed = true;
    let remaining = max_requests.saturating_sub(existing.len());
    if buckets.len() > 2000 {
        buckets.retain(|_, list| {
            list.retain(|&ts| ts > cutoff);
            !list.is_empty()
        });
    }
    (allowed, remaining)
}

/// Port getRequestClientIp().
/// Entri paling kanan pada x-forwarded-for adalah yang ditambahkan hop terpercaya
/// terdekat (gateway ini); entri kiri sepenuhnya dikendalikan klien dan bisa
/// dipalsukan untuk melewati rate limit.
pub fn get_client_ip(headers: &axum::http::HeaderMap) -> String {
    if let Some(fwd) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(last) = fwd
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .last()
        {
            return last.chars().take(64).collect();
        }
    }
    if let Some(real) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        let t = real.trim();
        if !t.is_empty() {
            return t.chars().take(64).collect();
        }
    }
    "local-client".to_string()
}
