//! [MILIK AGEN R2] Product View — port 1:1 dari lib/product-view-service.ts,
//! lib/product-fetcher.ts, app/api/product-view/route.ts,
//! app/api/product-view/download-image/route.ts, dan bagian product-view dari
//! lib/server-store.ts (getProductViewEntry / buildFallbackProductViewData /
//! saveProductViewEntryFromLive).
//!
//! Akar penyebab bug "produk view belum berfungsi" (contoh:
//! https://shop-id.tokopedia.com/pdp/1738843871477400700):
//! Tokopedia membalas fetch server-side dengan HTTP 200 berisi stub SSR
//! challenge (~700 byte, `<meta name="ssr-challenge-config">` + script
//! `unisec/ssr`) — proof-of-work yang hanya bisa diselesaikan browser JS.
//! Parser `/pdp/<id>` sendiri benar. Oleh karena itu implementasi ini:
//!   1. mendeteksi challenge stub dan mengembalikan ACCESS_RESTRICTED (502)
//!      dengan pesan persis TS, lalu
//!   2. jatuh ke fallback katalog tersimpan (buildFallbackProductViewData)
//!      sehingga Product View tetap menampilkan data produk.
//! (Fase render headless-browser versi TS tidak diporting: tidak tersedia
//! playwright di server Rust; jalur error informatif tetap dipertahankan.)

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use url::Url;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::error::ApiError;
use crate::state::AppState;
use crate::types::SessionUser;
use crate::{jsonutil, store};

// ---------------------------------------------------------------------------
// Konstanta kebijakan (port ALLOWED_MARKETPLACE_HOSTS dkk.)
// ---------------------------------------------------------------------------

const ALLOWED_MARKETPLACE_HOSTS: [&str; 11] = [
    "shop-id.tokopedia.com",
    "www.tokopedia.com",
    "tokopedia.com",
    "tokopedia.link",
    "vt.tokopedia.com",
    "shop.tiktok.com",
    "shop-id.tiktok.com",
    "www.tiktok.com",
    "m.tiktok.com",
    "vt.tiktok.com",
    "vm.tiktok.com",
];

const SHORTLINK_HOSTS: [&str; 4] = [
    "vt.tiktok.com",
    "vm.tiktok.com",
    "tokopedia.link",
    "vt.tokopedia.com",
];

const ALLOWED_IMAGE_SUFFIXES: [&str; 10] = [
    ".ibyteimg.com",
    ".tiktokcdn.com",
    ".tiktokcdn-us.com",
    ".tiktokcdn-eu.com",
    ".byteimg.com",
    ".byteoversea.com",
    ".tokopedia.net",
    ".tokopedia.com",
    ".tiktokv.com",
    ".muscdn.com",
];

const MAX_REDIRECT_HOPS: usize = 6;
const SHORTLINK_TIMEOUT_MS: u64 = 8_000;
const PRODUCT_FETCH_TIMEOUT_MS: u64 = 10_000;
// Anggaran waktu total fase fetch langsung (port DIRECT_PHASE_BUDGET_MS).
const DIRECT_PHASE_BUDGET_MS: u64 = 20_000;
const MAX_IMAGE_BYTES: usize = 25 * 1024 * 1024;
const IMAGE_FETCH_TIMEOUT_MS: u64 = 15_000;

const FETCH_USER_AGENTS: [&str; 3] = [
    "Discordbot/2.0",
    "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
];

const CHROME_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Benar untuk UA yang meniru browser (bukan UA bot jujur seperti Discordbot).
fn is_browser_like_ua(ua: &str) -> bool {
    ua.contains("Chrome") || ua.contains("Chromium") || ua.contains("Mozilla")
}

static RE_TPLV: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)~tplv-([a-z0-9]+)-[^/?]+").unwrap());
static RE_TITLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static RE_SCRIPT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)<script[^>]*>(.*?)</script>").unwrap());
static RE_LD_JSON: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?is)<script[^>]*type=["']application/ld\+json["'][^>]*>(.*?)</script>"#).unwrap());
static RE_WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static RE_DIGITS_10_24: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d{10,24}$").unwrap());
static RE_DIGITS_14_24_WORD: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(\d{14,24})\b").unwrap());
static RE_URL_IN_TEXT: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(?i)https?://[^\s"'<>]+"#).unwrap());
static RE_TRAILING_PUNCT: Lazy<Regex> = Lazy::new(|| Regex::new(r"[),.;!?]+$").unwrap());

static RE_PATH_PDP_PRODUCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/pdp/product/(\d{10,24})(?:[/?#]|$)").unwrap());
static RE_PATH_PDP_ANY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/pdp/[^/]+/(\d{10,24})(?:[/?#]|$)").unwrap());
static RE_PATH_PDP_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/pdp/(\d{10,24})(?:[/?#]|$)").unwrap());
static RE_PATH_VIEW_PRODUCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/view/product/(\d{10,24})(?:[/?#]|$)").unwrap());
static RE_PATH_PRODUCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/product/(\d{10,24})(?:[/?#]|$)").unwrap());
static RE_PATH_BARE_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"/(\d{14,24})(?:[/?#]|$)").unwrap());

// ---------------------------------------------------------------------------
// Kebijakan URL (port isAllowedMarketplaceUrl / isShortlinkHost / isAllowedImageUrl)
// ---------------------------------------------------------------------------

pub fn is_allowed_marketplace_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    match parsed.host_str() {
        Some(host) => ALLOWED_MARKETPLACE_HOSTS.contains(&host.to_lowercase().as_str()),
        None => false,
    }
}

pub fn is_shortlink_host(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    match parsed.host_str() {
        Some(host) => SHORTLINK_HOSTS.contains(&host.to_lowercase().as_str()),
        None => false,
    }
}

pub fn is_allowed_image_url(raw_url: &str) -> bool {
    if raw_url.is_empty() {
        return false;
    }
    if raw_url.starts_with("/images/") {
        return true;
    }
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    match parsed.host_str() {
        Some(host) => {
            let host = host.to_lowercase();
            ALLOWED_IMAGE_SUFFIXES.iter().any(|s| host.ends_with(s))
        }
        None => false,
    }
}

/// Port upgradeToOriginalImageUrl() — naikkan URL CDN yang di-resize ke
/// resolusi original (~tplv-<ns>-origin-jpeg.jpeg / origin-png.png).
pub fn upgrade_to_original_image_url(raw_url: &str, format: &str) -> String {
    if raw_url.is_empty() || raw_url.starts_with("/images/") {
        return raw_url.to_string();
    }
    let Ok(mut parsed) = Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    let path = parsed.path().to_string();
    if let Some(caps) = RE_TPLV.captures(&path) {
        let ns = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
        if !ns.is_empty() {
            let replacement = if format == "png" {
                format!("~tplv-{ns}-origin-png.png")
            } else {
                format!("~tplv-{ns}-origin-jpeg.jpeg")
            };
            let new_path = RE_TPLV.replace(&path, replacement.as_str()).to_string();
            parsed.set_path(&new_path);
            return parsed.to_string();
        }
    }
    raw_url.to_string()
}

// ---------------------------------------------------------------------------
// parseProductInput / extractProductIdFromUrl / buildCandidateUrls
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedKind {
    Id,
    Url,
    Shortlink,
    Invalid,
}

#[derive(Debug, Clone)]
pub struct ParsedProductInput {
    pub kind: ParsedKind,
    pub product_id: Option<String>,
    pub extracted_url: Option<String>,
    pub error: Option<&'static str>,
}

/// Port extractProductIdFromUrl() — mendukung query param (product_id/item_id/
/// pdp_id), /pdp/product/<id>, /pdp/<slug>/<id>, /pdp/<id>, /view/product/<id>,
/// /product/<id>, dan segmen 14-24 digit.
pub fn extract_product_id_from_url(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;

    for key in ["product_id", "item_id", "pdp_id"] {
        if let Some((_, val)) = parsed
            .query_pairs()
            .find(|(k, _)| k == key)
            .map(|(k, v)| (k.to_string(), v.to_string()))
        {
            let trimmed = val.trim();
            if RE_DIGITS_10_24.is_match(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }

    let path = parsed.path();
    let patterns: [&Lazy<Regex>; 6] = [
        &RE_PATH_PDP_PRODUCT,
        &RE_PATH_PDP_ANY,
        &RE_PATH_PDP_ID,
        &RE_PATH_VIEW_PRODUCT,
        &RE_PATH_PRODUCT,
        &RE_PATH_BARE_ID,
    ];
    for re in patterns {
        if let Some(caps) = re.captures(path) {
            if let Some(m) = caps.get(1) {
                return Some(m.as_str().to_string());
            }
        }
    }
    None
}

/// Port parseProductInput() — terima ID langsung, URL (termasuk /pdp/<id>),
/// shortlink, share-text berisi URL; tolak domain lain.
pub fn parse_product_input(raw_input: &str) -> ParsedProductInput {
    let cleaned = RE_WS.replace_all(raw_input, " ").trim().to_string();
    if cleaned.is_empty() {
        return ParsedProductInput {
            kind: ParsedKind::Invalid,
            product_id: None,
            extracted_url: None,
            error: Some("Masukkan Product ID atau URL produk TikTok Shop / Tokopedia Shop."),
        };
    }

    // 1. Direct numeric Product ID (strictly handled as string)
    if RE_DIGITS_10_24.is_match(&cleaned) {
        return ParsedProductInput {
            kind: ParsedKind::Id,
            product_id: Some(cleaned),
            extracted_url: None,
            error: None,
        };
    }

    // 2. Extract URL from share text or direct URL input
    if let Some(url_match) = RE_URL_IN_TEXT.find(&cleaned) {
        let candidate_url = RE_TRAILING_PUNCT
            .replace(url_match.as_str(), "")
            .to_string();
        if !is_allowed_marketplace_url(&candidate_url) {
            return ParsedProductInput {
                kind: ParsedKind::Invalid,
                product_id: None,
                extracted_url: Some(candidate_url),
                error: Some(
                    "Domain URL tidak didukung. Gunakan tautan TikTok Shop atau Tokopedia Shop yang valid.",
                ),
            };
        }

        let extracted_id = extract_product_id_from_url(&candidate_url);
        if is_shortlink_host(&candidate_url) && extracted_id.is_none() {
            return ParsedProductInput {
                kind: ParsedKind::Shortlink,
                product_id: None,
                extracted_url: Some(candidate_url),
                error: None,
            };
        }

        if let Some(id) = extracted_id {
            return ParsedProductInput {
                kind: ParsedKind::Url,
                product_id: Some(id),
                extracted_url: Some(candidate_url),
                error: None,
            };
        }

        return ParsedProductInput {
            kind: ParsedKind::Url,
            product_id: None,
            extracted_url: Some(candidate_url),
            error: None,
        };
    }

    // 3. Fallback: embedded numeric ID inside non-URL text
    if let Some(caps) = RE_DIGITS_14_24_WORD.captures(&cleaned) {
        if let Some(m) = caps.get(1) {
            return ParsedProductInput {
                kind: ParsedKind::Id,
                product_id: Some(m.as_str().to_string()),
                extracted_url: None,
                error: None,
            };
        }
    }

    ParsedProductInput {
        kind: ParsedKind::Invalid,
        product_id: None,
        extracted_url: None,
        error: Some(
            "Product ID atau URL produk tidak valid. Contoh ID: 1738327764336346660 atau URL shop-id.tokopedia.com.",
        ),
    }
}

/// Port buildCandidateUrls() — kandidat prioritas Tokopedia semantic ->
/// standard -> TikTok Shop -> URL asli pengguna (dedup, jaga urutan).
pub fn build_candidate_urls(product_id: Option<&str>, original_url: Option<&str>) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(id) = product_id {
        candidates.push(format!("https://shop-id.tokopedia.com/pdp/product/{id}"));
        candidates.push(format!("https://shop-id.tokopedia.com/pdp/{id}"));
        candidates.push(format!("https://shop.tiktok.com/view/product/{id}"));
    }
    if let Some(u) = original_url {
        if is_allowed_marketplace_url(u) && !candidates.iter().any(|c| c == u) {
            candidates.push(u.to_string());
        }
    }
    candidates
}

// ---------------------------------------------------------------------------
// Deteksi challenge & product-not-found
// ---------------------------------------------------------------------------

/// Port isMarketplaceChallengeHtml() — termasuk stub SSR Tokopedia/TikTok:
/// halaman 200 sangat kecil berisi ssr-challenge-config (proof-of-work).
pub fn is_marketplace_challenge_html(html: &str) -> bool {
    if html.is_empty() {
        return true;
    }
    let title = RE_TITLE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_lowercase())
        .unwrap_or_default();
    if title == "security check"
        || title.contains("captcha")
        || title.contains("access denied")
        || title.contains("verify to continue")
    {
        return true;
    }
    if html.contains("ssr-challenge-config")
        || html.contains("ssr_challenge")
        || html.contains("__PROMISE_LUCIFER")
        || html.contains("unisec/ssr")
    {
        return true;
    }
    if html.len() < 12000
        && (html.contains("captcha-verify")
            || html.contains("tt-captcha")
            || html.contains("Security Check"))
    {
        return true;
    }
    false
}

/// Port isProductNotFoundHtml().
pub fn is_product_not_found_html(html: &str, status: u16) -> bool {
    if status == 404 || status == 410 {
        return true;
    }
    let lower = html.to_lowercase();
    if lower.contains("product not found")
        || lower.contains("produk tidak ditemukan")
        || lower.contains("produk sudah tidak tersedia")
        || lower.contains("product is no longer available")
    {
        if !html.contains("\"product_info\"") {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Helper nilai (port decodeHtmlEntities / toSafeNumber / toSafeDecimalFloat)
// ---------------------------------------------------------------------------

fn decode_html_entities(input: &str) -> String {
    let decoded = input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'");
    RE_WS.replace_all(&decoded, " ").trim().to_string()
}

fn to_safe_number(val: Option<&Value>) -> Option<f64> {
    match val {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()),
        Some(Value::String(s)) => {
            let cleaned: String = s
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            if cleaned.is_empty() {
                return None;
            }
            cleaned.parse::<f64>().ok().filter(|f| f.is_finite())
        }
        _ => None,
    }
}

fn to_safe_decimal_float(val: Option<&Value>) -> Option<f64> {
    match val {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()),
        Some(Value::String(s)) => {
            let normalized = s.replace(',', ".");
            let cleaned: String = normalized
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            if cleaned.is_empty() {
                return None;
            }
            cleaned.parse::<f64>().ok().filter(|f| f.is_finite())
        }
        _ => None,
    }
}

/// JSON number -> Value: bilangan bulat tetap integer (paritas JSON.stringify JS).
fn num_to_value(f: Option<f64>) -> Value {
    match f {
        None => Value::Null,
        Some(f) => {
            if f.fract() == 0.0 && f.abs() < 9.007_199_254_740_992e15 {
                Value::Number(serde_json::Number::from(f as i64))
            } else {
                serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
            }
        }
    }
}

/// Port String(x ?? '') — JS coercion.
fn js_string(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

/// TS truthiness (untuk `||` chains).
fn js_truthy(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(_) => true,
    }
}

/// TS `??` nullish semantics (missing/Null dianggap sama).
fn non_null(val: Option<&Value>) -> Option<&Value> {
    val.filter(|v| !v.is_null())
}

/// Format angka gaya toLocaleString('id-ID') (default maxFractionDigits=3).
pub fn format_id_id(n: f64) -> String {
    if !n.is_finite() {
        return "0".to_string();
    }
    let rounded = (n * 1000.0).round() / 1000.0;
    let neg = rounded < 0.0;
    let abs = rounded.abs();
    let int_part = abs.trunc();
    let frac = abs - int_part;
    let int_digits = format!("{}", int_part as i128);
    let mut grouped = String::new();
    let bytes = int_digits.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(*b as char);
    }
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&grouped);
    if frac > 0.0 {
        let frac_str = format!("{:.3}", frac);
        if let Some(f) = frac_str.strip_prefix("0.") {
            let f = f.trim_end_matches('0');
            if !f.is_empty() {
                out.push(',');
                out.push_str(f);
            }
        }
    }
    out
}

fn parse_price_text_to_idr(text: Option<&str>) -> i64 {
    let Some(text) = text else { return 0 };
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return 0;
    }
    digits.parse::<i64>().unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Parser loaderData (port parseLoaderDataFromHtml + extractBalancedJsonObject)
// ---------------------------------------------------------------------------

fn extract_balanced_json_object(source: &str, start_brace_idx: usize) -> Option<String> {
    let bytes = source.as_bytes();
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escaped = false;
    for i in start_brace_idx..bytes.len() {
        let ch = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'"' {
                in_string = false;
            }
        } else {
            match ch {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(source[start_brace_idx..=i].to_string());
                    }
                }
                _ => {}
            }
        }
    }
    None
}

pub fn parse_loader_data_from_html(html: &str) -> Option<Value> {
    for caps in RE_SCRIPT.captures_iter(html) {
        let content = caps.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        if content.is_empty() || !content.contains("loaderData") {
            continue;
        }

        // Case 1: Pure JSON script tag (mis. __MODERN_ROUTER_DATA__ / __NEXT_DATA__)
        if content.starts_with('{') {
            if let Ok(parsed) = serde_json::from_str::<Value>(content) {
                if let Some(ld) = non_null(parsed.get("loaderData")) {
                    if ld.is_object() {
                        return Some(ld.clone());
                    }
                }
                if let Some(pp) = non_null(parsed.get("props")).and_then(|p| p.get("pageProps")) {
                    if pp.is_object() {
                        if let Some(ld) = non_null(pp.get("loaderData")) {
                            if ld.is_object() {
                                return Some(ld.clone());
                            }
                        }
                    }
                }
            }
            // lanjut ke balanced extraction (paritas TS: catch -> fallback)
        }

        // Case 2: Assignment seperti window.__ROUTER_DATA__ = {...}
        let search_idx = match content.find("\"loaderData\"") {
            Some(i) => i,
            None => match content.find("loaderData") {
                Some(i) => i,
                None => continue,
            },
        };
        let open_idx = match content[..=search_idx].rfind('{') {
            Some(i) => i,
            None => continue,
        };
        let Some(json_candidate) = extract_balanced_json_object(content, open_idx) else {
            continue;
        };
        if let Ok(parsed) = serde_json::from_str::<Value>(&json_candidate) {
            if let Some(ld) = non_null(parsed.get("loaderData")) {
                if ld.is_object() {
                    return Some(ld.clone());
                }
            }
        }
    }
    None
}

struct PdpBundle {
    product_info: Option<Value>,
    categories: Vec<Value>,
    shop_info: Option<Value>,
    review_info: Option<Value>,
}

/// Port findPdpComponentBundle().
fn find_pdp_component_bundle(loader_data: &Value) -> PdpBundle {
    let empty = || PdpBundle {
        product_info: None,
        categories: Vec::new(),
        shop_info: None,
        review_info: None,
    };

    let Some(obj) = loader_data.as_object() else {
        return empty();
    };
    let Some(pdp_key) = obj.keys().find(|k| k.to_lowercase().contains("pdp")) else {
        return empty();
    };
    let pdp_node = obj.get(pdp_key);
    let Some(page_config) = pdp_node
        .and_then(|n| non_null(n.get("page_config")).or_else(|| non_null(n.get("pageConfig"))))
        .filter(|v| v.is_object())
    else {
        return empty();
    };

    let mut component_data: Option<&Value> = None;
    match page_config.get("components_map") {
        Some(Value::Array(arr)) => {
            for c in arr {
                if c.get("component_type").and_then(|t| t.as_str()) == Some("product_info") {
                    if c.get("component_data").map(|d| d.is_object()).unwrap_or(false) {
                        component_data = c.get("component_data");
                        break;
                    }
                }
            }
        }
        Some(Value::Object(map)) => {
            for v in map.values() {
                if v.get("component_type").and_then(|t| t.as_str()) == Some("product_info")
                    && v.get("component_data").map(|d| d.is_object()).unwrap_or(false)
                {
                    component_data = v.get("component_data");
                    break;
                }
            }
        }
        _ => {}
    }

    let global_data = page_config.get("global_data").filter(|v| v.is_object());
    let product_info = non_null(component_data.and_then(|cd| cd.get("product_info")))
        .or_else(|| non_null(global_data.and_then(|g| g.get("product_info"))))
        .cloned();

    let categories = component_data
        .and_then(|cd| cd.get("categories"))
        .and_then(|c| c.as_array())
        .map(|a| a.clone())
        .unwrap_or_default();
    let shop_info = non_null(component_data.and_then(|cd| cd.get("shop_info"))).cloned();
    let review_info = non_null(component_data.and_then(|cd| cd.get("review_info"))).cloned();

    PdpBundle {
        product_info,
        categories,
        shop_info,
        review_info,
    }
}

/// Port formatSkuPriceString().
fn format_sku_price_string(price_obj: Option<&Value>) -> Value {
    let mut m = Map::new();
    let Some(p) = price_obj.filter(|v| v.is_object()) else {
        m.insert("realPrice".into(), json!("—"));
        m.insert("currency".into(), json!("IDR"));
        return Value::Object(m);
    };

    let symbol = p.get("currency_symbol").and_then(|v| v.as_str()).unwrap_or("Rp");
    let currency = p
        .get("currency_name")
        .and_then(|v| v.as_str())
        .or_else(|| p.get("currency").and_then(|v| v.as_str()))
        .unwrap_or("IDR");

    let raw_real = if let Some(s) = p.get("real_price").and_then(|v| v.as_str()) {
        s.to_string()
    } else if let Some(s) = p.get("sale_price_format").and_then(|v| v.as_str()) {
        format!("{symbol}{s}")
    } else if let Some(s) = p.get("sale_price_decimal").and_then(|v| v.as_str()) {
        let n = s.parse::<f64>().ok();
        format!("{symbol}{}", n.map(format_id_id).unwrap_or_default())
    } else {
        "—".to_string()
    };

    let raw_orig = if let Some(s) = p.get("original_price").and_then(|v| v.as_str()) {
        Some(s.to_string())
    } else {
        p.get("origin_price_format")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| format!("{symbol}{s}"))
    };

    let discount = p.get("discount").and_then(|v| v.as_str()).map(String::from).or_else(|| {
        p.get("discount_format")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| format!("-{s}"))
    });

    m.insert("realPrice".into(), json!(raw_real));
    if let Some(orig) = raw_orig {
        if orig != raw_real {
            m.insert("originalPrice".into(), json!(orig));
        }
    }
    if let Some(d) = discount {
        m.insert("discount".into(), json!(d));
    }
    m.insert("currency".into(), json!(currency));
    if let Some(s) = p.get("sale_price_decimal").and_then(|v| v.as_str()) {
        m.insert("salePriceDecimal".into(), json!(s));
    }
    if let Some(s) = p.get("origin_price_decimal").and_then(|v| v.as_str()) {
        m.insert("originPriceDecimal".into(), json!(s));
    }
    Value::Object(m)
}

fn image_value_allowed(v: &Value) -> bool {
    v.as_str().map(is_allowed_image_url).unwrap_or(false)
}

fn first_allowed_str<'a>(list: Option<&'a Vec<Value>>) -> Option<&'a str> {
    list.and_then(|l| l.iter().find(|v| image_value_allowed(v)).and_then(|v| v.as_str()))
}

/// Port buildFromLoaderData() — menghasilkan ProductViewData JSON utuh.
fn build_from_loader_data(
    loader_data: &Value,
    fallback_product_id: &str,
    source_url: &str,
) -> Option<Value> {
    let bundle = find_pdp_component_bundle(loader_data);
    let pi = bundle.product_info.as_ref().filter(|v| v.is_object())?;
    if !js_truthy(Some(pi)) {
        return None;
    }

    let raw_id = match pi.get("product_id") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => fallback_product_id.to_string(),
    };
    let title = pi
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if raw_id.is_empty() || title.is_empty() {
        return None;
    }

    let mut images: Vec<String> = Vec::new();
    let mut thumbnails: Vec<String> = Vec::new();
    if let Some(Value::Array(imgs)) = pi.get("images") {
        for img in imgs {
            let url_list = img.get("url_list").and_then(|v| v.as_array());
            let thumb_list = img.get("thumb_url_list").and_then(|v| v.as_array());
            let full = first_allowed_str(url_list);
            let thumb = first_allowed_str(thumb_list).or(full);
            if let Some(f) = full {
                images.push(upgrade_to_original_image_url(f, "jpeg"));
            }
            if let Some(t) = thumb {
                thumbnails.push(t.to_string());
            }
        }
    }

    let raw_price = pi.get("price").and_then(|v| v.as_object());
    let currency = raw_price
        .and_then(|p| p.get("currency"))
        .and_then(|v| v.as_str())
        .unwrap_or("IDR");
    let symbol = raw_price
        .and_then(|p| p.get("currency_symbol"))
        .and_then(|v| v.as_str())
        .unwrap_or("Rp");
    let raw_real = raw_price.and_then(|p| p.get("real_price")).and_then(|v| v.as_str());

    let mut price = Map::new();
    price.insert(
        "realPrice".into(),
        json!(raw_real.filter(|s| !s.is_empty()).unwrap_or("—")),
    );
    let original_price = raw_price
        .and_then(|p| p.get("original_price"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && Some(*s) != raw_real);
    if let Some(o) = original_price {
        price.insert("originalPrice".into(), json!(o));
    }
    let discount = raw_price
        .and_then(|p| p.get("discount"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    if let Some(d) = discount {
        price.insert("discount".into(), json!(d));
    }
    price.insert("currency".into(), json!(currency));
    let min_sku = raw_price
        .and_then(|p| p.get("min_sku_price"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    if let Some(m) = min_sku {
        price.insert("minSkuPrice".into(), json!(format!("{symbol}{m}")));
    }
    let max_sku = raw_price
        .and_then(|p| p.get("max_sku_price"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    if let Some(m) = max_sku {
        price.insert("maxSkuPrice".into(), json!(format!("{symbol}{m}")));
    }

    // sale_props
    let mut sale_props: Vec<Value> = Vec::new();
    if let Some(Value::Array(props)) = pi.get("sale_props") {
        for prop in props {
            let mut values: Vec<Value> = Vec::new();
            if let Some(Value::Array(raw_values)) = prop.get("sale_prop_values") {
                for v in raw_values {
                    let prop_value_id = js_string(v.get("prop_value_id"));
                    if prop_value_id.is_empty() {
                        continue;
                    }
                    let img = v.get("image");
                    let img_url_list = img.and_then(|i| i.get("url_list")).and_then(|u| u.as_array());
                    let thumb_url_list = img
                        .and_then(|i| i.get("thumb_url_list"))
                        .and_then(|u| u.as_array());
                    let img_full = first_allowed_str(img_url_list);
                    let img_thumb = first_allowed_str(thumb_url_list).or(img_full);
                    let mut vo = Map::new();
                    vo.insert("propValueId".into(), json!(prop_value_id));
                    vo.insert(
                        "propValue".into(),
                        json!(js_string(v.get("prop_value"))),
                    );
                    if let Some(f) = img_full {
                        vo.insert(
                            "image".into(),
                            json!(upgrade_to_original_image_url(f, "jpeg")),
                        );
                    }
                    if let Some(t) = img_thumb {
                        vo.insert("thumbnail".into(), json!(t));
                    }
                    values.push(Value::Object(vo));
                }
            }
            let prop_name = prop.get("prop_name").and_then(|v| v.as_str());
            if let Some(name) = prop_name {
                if !values.is_empty() {
                    sale_props.push(json!({
                        "propId": js_string(prop.get("prop_id")),
                        "propName": name,
                        "hasImage": prop.get("has_image").and_then(|v| v.as_bool()).unwrap_or(false),
                        "values": values,
                    }));
                }
            }
        }
    }

    // skus
    let mut skus: Vec<Value> = Vec::new();
    let mut has_any_stock = false;
    let mut stock_sum = 0.0f64;
    if let Some(Value::Array(raw_skus)) = pi.get("skus") {
        for raw in raw_skus {
            let stock_val = to_safe_number(raw.get("stock"));
            if let Some(s) = stock_val {
                if s >= 0.0 {
                    has_any_stock = true;
                    stock_sum += s;
                }
            }

            let sku_sale_props: Vec<Value> = raw
                .get("sku_sale_props")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|sp| {
                            let prop_value_id = js_string(sp.get("prop_value_id"));
                            if prop_value_id.is_empty() {
                                return None;
                            }
                            Some(json!({
                                "propId": js_string(sp.get("prop_id")),
                                "propName": js_string(sp.get("prop_name")),
                                "propValueId": prop_value_id,
                                "propValue": js_string(sp.get("prop_value")),
                            }))
                        })
                        .collect()
                })
                .unwrap_or_default();

            skus.push(json!({
                "skuId": js_string(raw.get("sku_id")),
                "status": num_to_value(to_safe_number(raw.get("status"))),
                "stock": num_to_value(stock_val),
                "purchaseLimit": num_to_value(to_safe_number(raw.get("purchase_limit"))),
                "salePropValueIds": js_string(raw.get("sale_prop_value_ids")),
                "skuSaleProps": sku_sale_props,
                "price": format_sku_price_string(raw.get("price")),
            }));
        }
    }

    // specifications
    let mut specifications: Vec<Value> = Vec::new();
    if let Some(Value::Array(specs)) = pi.get("specifications") {
        for spec in specs {
            if let (Some(name), Some(value)) = (
                spec.get("name").and_then(|v| v.as_str()),
                spec.get("value").and_then(|v| v.as_str()),
            ) {
                specifications.push(json!({"name": name, "value": value}));
            }
        }
    }

    // desc_blocks
    let mut description_blocks: Vec<Value> = Vec::new();
    let mut text_parts: Vec<String> = Vec::new();
    if let Some(Value::Array(blocks)) = pi.get("desc_blocks") {
        for block in blocks {
            let btype = block.get("type").and_then(|v| v.as_str());
            match btype {
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                        let cleaned = t.trim();
                        if !cleaned.is_empty() {
                            description_blocks.push(json!({"type": "text", "text": cleaned}));
                            text_parts.push(cleaned.to_string());
                        }
                    }
                }
                Some("image") => {
                    let img_obj = non_null(block.get("image"));
                    let url_list = img_obj
                        .and_then(|i| i.get("url_list"))
                        .and_then(|u| u.as_array());
                    if let Some(img_url) = first_allowed_str(url_list) {
                        let mut ib = Map::new();
                        ib.insert("type".into(), json!("image"));
                        ib.insert(
                            "imageUrl".into(),
                            json!(upgrade_to_original_image_url(img_url, "jpeg")),
                        );
                        let width = to_safe_number(img_obj.and_then(|i| i.get("width")));
                        let height = to_safe_number(img_obj.and_then(|i| i.get("height")));
                        if width.is_some() {
                            ib.insert("width".into(), num_to_value(width));
                        }
                        if height.is_some() {
                            ib.insert("height".into(), num_to_value(height));
                        }
                        description_blocks.push(Value::Object(ib));
                    }
                }
                _ => {}
            }
        }
    }

    let category_names: Vec<String> = bundle
        .categories
        .iter()
        .filter_map(|c| c.get("category_name").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();

    // seller
    let raw_seller = bundle.shop_info.as_ref().or_else(|| non_null(pi.get("seller")));
    let mut seller: Option<Value> = None;
    if let Some(rs) = raw_seller.filter(|v| v.is_object()) {
        let avatar_obj = non_null(rs.get("shop_logo")).or_else(|| non_null(rs.get("avatar")));
        let avatar_list = avatar_obj
            .and_then(|a| a.get("url_list"))
            .and_then(|u| u.as_array());
        let avatar = first_allowed_str(avatar_list);
        let seller_name = rs
            .get("shop_name")
            .and_then(|v| v.as_str())
            .or_else(|| rs.get("name").and_then(|v| v.as_str()))
            .unwrap_or("");

        if !seller_name.is_empty() {
            let mut sm = Map::new();
            let seller_id = non_null(rs.get("seller_id"));
            if seller_id.map(|v| js_truthy(Some(v))).unwrap_or(false) {
                sm.insert("sellerId".into(), json!(js_string(seller_id)));
            }
            sm.insert("name".into(), json!(seller_name));
            if let Some(a) = avatar {
                sm.insert("avatar".into(), json!(a));
            }
            let rating = to_safe_decimal_float(
                non_null(rs.get("shop_rating"))
                    .or_else(|| non_null(rs.get("rating_value")))
                    .or_else(|| non_null(rs.get("rating"))),
            );
            sm.insert("rating".into(), num_to_value(rating));
            let product_count = to_safe_number(
                non_null(rs.get("on_sell_product_count"))
                    .or_else(|| non_null(rs.get("product_count"))),
            );
            sm.insert("productCount".into(), num_to_value(product_count));
            if let Some(s) = rs.get("format_sold_count").and_then(|v| v.as_str()) {
                sm.insert("soldCountText".into(), json!(s));
            }
            if let Some(s) = rs.get("format_followers_count").and_then(|v| v.as_str()) {
                sm.insert("followersText".into(), json!(s));
            }
            if let Some(shop_link) = rs.get("shop_link").and_then(|v| v.as_str()) {
                if shop_link.starts_with("https://") {
                    sm.insert("shopLink".into(), json!(shop_link));
                }
            }
            if let Some(desc) = rs.get("desc").and_then(|v| v.as_str()) {
                sm.insert("description".into(), json!(desc));
            }
            seller = Some(Value::Object(sm));
        }
    }

    // logistic
    let mut logistic: Option<Value> = None;
    if let Some(rl) = non_null(pi.get("logistic")) {
        let mut lm = Map::new();
        if let Some(v) = rl.get("delivery_name").and_then(|x| x.as_str()) {
            lm.insert("deliveryName".into(), json!(v));
        }
        if let Some(v) = rl.get("lead_time").and_then(|x| x.as_str()) {
            lm.insert("leadTime".into(), json!(v));
        }
        let fee = rl.get("shipping_fee");
        if let Some(v) = fee.and_then(|f| f.get("price_str")).and_then(|x| x.as_str()) {
            lm.insert("shippingFeeStr".into(), json!(v));
        }
        if let Some(b) = rl.get("free_shipping").and_then(|x| x.as_bool()) {
            lm.insert("freeShipping".into(), json!(b));
        }
        let tracking = rl.get("event_tracking");
        if let Some(v) = tracking.and_then(|t| t.get("ship_from")).and_then(|x| x.as_str()) {
            lm.insert("shipFrom".into(), json!(v));
        }
        logistic = Some(Value::Object(lm));
    }

    // rating & review
    let pi_review = non_null(pi.get("review"));
    let rating_ratings = bundle
        .review_info
        .as_ref()
        .and_then(|r| non_null(r.get("review_ratings")));
    let rating = to_safe_decimal_float(
        non_null(pi_review.and_then(|r| r.get("product_rating")))
            .or_else(|| rating_ratings.and_then(|r| r.get("overall_score"))),
    );
    let review_count = to_safe_number(
        non_null(pi_review.and_then(|r| r.get("review_count")))
            .or_else(|| bundle.review_info.as_ref().and_then(|r| non_null(r.get("total_reviews"))))
            .or_else(|| rating_ratings.and_then(|r| r.get("review_count"))),
    );

    // reviews
    let mut reviews: Vec<Value> = Vec::new();
    if let Some(product_reviews) = bundle
        .review_info
        .as_ref()
        .and_then(|r| r.get("product_reviews"))
        .and_then(|v| v.as_array())
    {
        for ro in product_reviews.iter().take(8) {
            let review_images: Vec<String> = ro
                .get("review_images")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter(|v| image_value_allowed(v))
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let review_id = match non_null(ro.get("review_id")) {
                Some(v) => js_string(Some(v)),
                None => {
                    // port String(ro.review_id ?? Math.random())
                    let r: f64 = rand::random();
                    format!("{r}")
                }
            };
            let mut rm = Map::new();
            rm.insert("reviewId".into(), json!(review_id));
            let rating_value = num_to_value(to_safe_number(ro.get("review_rating")));
            rm.insert(
                "rating".into(),
                if rating_value.is_null() { json!(5) } else { rating_value },
            );
            rm.insert(
                "reviewerName".into(),
                json!(ro.get("reviewer_name").and_then(|v| v.as_str()).unwrap_or("Pembeli")),
            );
            if image_value_allowed(ro.get("reviewer_avatar_url").unwrap_or(&Value::Null)) {
                rm.insert(
                    "reviewerAvatar".into(),
                    json!(ro.get("reviewer_avatar_url").and_then(|v| v.as_str()).unwrap_or_default()),
                );
            }
            rm.insert(
                "reviewText".into(),
                json!(ro.get("review_text").and_then(|v| v.as_str()).unwrap_or("")),
            );
            if let Some(s) = ro.get("sku_specification").and_then(|v| v.as_str()) {
                rm.insert("skuSpecification".into(), json!(s));
            }
            if let Some(s) = ro.get("review_time").and_then(|v| v.as_str()) {
                rm.insert("reviewTime".into(), json!(s));
            }
            rm.insert("images".into(), json!(review_images));
            if let Some(b) = ro.get("is_verified_purchase").and_then(|v| v.as_bool()) {
                rm.insert("isVerifiedPurchase".into(), json!(b));
            }
            reviews.push(Value::Object(rm));
        }
    }

    // video — metadata saja (url https / cover yang diizinkan / durasi)
    let mut video: Option<Value> = None;
    if let Some(rv) = non_null(pi.get("video")).filter(|v| v.is_object()) {
        let video_url = rv
            .get("play_addr")
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| rv.get("url").and_then(|v| v.as_str()).map(String::from));
        let cover_url = rv.get("cover").and_then(|v| v.as_str());
        if video_url.is_some() || cover_url.is_some() {
            let mut vm = Map::new();
            if let Some(u) = &video_url {
                if u.starts_with("https://") {
                    vm.insert("url".into(), json!(u));
                }
            }
            if let Some(c) = cover_url {
                if is_allowed_image_url(c) {
                    vm.insert("coverUrl".into(), json!(c));
                }
            }
            vm.insert("durationSeconds".into(), num_to_value(to_safe_number(rv.get("duration"))));
            video = Some(Value::Object(vm));
        }
    }

    let sold_count = to_safe_number(
        non_null(pi.get("sold_count"))
            .or_else(|| non_null(pi.get("sale_count")))
            .or_else(|| non_null(pi.get("sales"))),
    );

    let platform = if source_url.contains("tiktok.com") {
        "tiktok_shop"
    } else {
        "tokopedia_shop"
    };

    let mut out = Map::new();
    out.insert("productId".into(), json!(raw_id));
    out.insert("platform".into(), json!(platform));
    out.insert(
        "canonicalUrl".into(),
        json!(format!("https://shop.tiktok.com/view/product/{raw_id}")),
    );
    out.insert(
        "semanticUrl".into(),
        json!(format!("https://shop-id.tokopedia.com/pdp/product/{raw_id}")),
    );
    out.insert("extractionSource".into(), json!("loaderData"));
    out.insert("title".into(), json!(title));
    out.insert("descriptionText".into(), json!(text_parts.join("\n\n")));
    out.insert("descriptionBlocks".into(), Value::Array(description_blocks));
    out.insert("images".into(), json!(images));
    out.insert("thumbnails".into(), json!(thumbnails));
    if let Some(v) = video {
        out.insert("video".into(), v);
    }
    out.insert("price".into(), Value::Object(price));
    out.insert("soldCount".into(), num_to_value(sold_count));
    out.insert(
        "totalStock".into(),
        if has_any_stock {
            num_to_value(Some(stock_sum))
        } else {
            Value::Null
        },
    );
    out.insert("rating".into(), num_to_value(rating));
    out.insert("reviewCount".into(), num_to_value(review_count));
    out.insert("categories".into(), json!(category_names));
    out.insert("saleProps".into(), Value::Array(sale_props));
    out.insert("skus".into(), Value::Array(skus));
    out.insert("specifications".into(), Value::Array(specifications));
    if let Some(s) = seller {
        out.insert("seller".into(), s);
    }
    if let Some(l) = logistic {
        out.insert("logistic".into(), l);
    }
    out.insert("reviews".into(), Value::Array(reviews));
    out.insert("fetchedAt".into(), json!(jsonutil::now_iso()));
    Some(Value::Object(out))
}

// ---------------------------------------------------------------------------
// Fallback metadata: JSON-LD + OpenGraph (port buildFromFallbackMetadata)
// ---------------------------------------------------------------------------

fn flatten_json_ld_nodes(parsed: &Value, out: &mut Vec<Value>) {
    match parsed {
        Value::Array(arr) => {
            for item in arr {
                flatten_json_ld_nodes(item, out);
            }
        }
        Value::Object(_) => {
            if let Some(graph) = parsed.get("@graph").and_then(|g| g.as_array()) {
                for item in graph {
                    flatten_json_ld_nodes(item, out);
                }
            } else {
                out.push(parsed.clone());
            }
        }
        _ => {}
    }
}

fn ld_type_is(node: &Value, t: &str) -> bool {
    node.get("@type").and_then(|v| v.as_str()) == Some(t)
}

fn get_meta(html: &str, attr: &str, name: &str) -> String {
    let esc_name = regex::escape(name);
    let re1 = Regex::new(&format!(
        r#"(?i)<meta[^>]*{attr}=["']{esc_name}["'][^>]*content=["']([^"']*)["'][^>]*>"#
    ))
    .ok();
    let re2 = Regex::new(&format!(
        r#"(?i)<meta[^>]*content=["']([^"']*)["'][^>]*{attr}=["']{esc_name}["'][^>]*>"#
    ))
    .ok();
    let found = re1
        .and_then(|r| r.captures(html))
        .or_else(|| re2.and_then(|r| r.captures(html)));
    let raw = found
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or("");
    decode_html_entities(raw)
}

fn build_from_fallback_metadata(
    html: &str,
    fallback_product_id: &str,
    source_url: &str,
) -> Option<Value> {
    // 1. JSON-LD extraction (ProductGroup -> Product -> BreadcrumbList)
    let mut ld_nodes: Vec<Value> = Vec::new();
    for caps in RE_LD_JSON.captures_iter(html) {
        let content = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        if let Ok(parsed) = serde_json::from_str::<Value>(content) {
            flatten_json_ld_nodes(&parsed, &mut ld_nodes);
        }
    }

    let product_node = ld_nodes
        .iter()
        .find(|n| ld_type_is(n, "ProductGroup"))
        .or_else(|| ld_nodes.iter().find(|n| ld_type_is(n, "Product")));

    let breadcrumb_node = ld_nodes.iter().find(|n| ld_type_is(n, "BreadcrumbList"));
    let mut categories: Vec<String> = Vec::new();
    if let Some(bc) = breadcrumb_node {
        if let Some(items) = bc.get("itemListElement").and_then(|v| v.as_array()) {
            for item in items {
                if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    let name = name.trim();
                    if !name.is_empty() {
                        categories.push(name.to_string());
                    }
                }
            }
        }
    }

    if let Some(pn) = product_node {
        if let Some(name) = pn.get("name").and_then(|v| v.as_str()) {
            if !name.trim().is_empty() {
                let product_id = js_string(
                    non_null(pn.get("productGroupID"))
                        .or_else(|| non_null(pn.get("sku")))
                        .or(Some(&json!(fallback_product_id))),
                );
                let raw_images: Vec<String> = match pn.get("image") {
                    Some(Value::Array(arr)) => arr
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect(),
                    Some(Value::String(s)) => vec![s.clone()],
                    _ => Vec::new(),
                };
                let thumb_images: Vec<String> = raw_images
                    .iter()
                    .filter(|u| is_allowed_image_url(u))
                    .cloned()
                    .collect();
                let images: Vec<String> = thumb_images
                    .iter()
                    .map(|u| upgrade_to_original_image_url(u, "jpeg"))
                    .collect();

                let offers_raw = non_null(pn.get("offers")).or_else(|| {
                    pn.get("hasVariant")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                        .and_then(|hv| non_null(hv.get("offers")))
                });
                let offer_obj = offers_raw
                    .and_then(|o| if o.is_array() { o.get(0) } else { Some(o) });

                let currency = offer_obj
                    .and_then(|o| o.get("priceCurrency"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("IDR");
                let raw_price_val = to_safe_number(
                    non_null(offer_obj.and_then(|o| o.get("price")))
                        .or_else(|| non_null(offer_obj.and_then(|o| o.get("lowPrice")))),
                );
                let real_price = raw_price_val
                    .map(format_id_id)
                    .map(|v| format!("Rp{v}"))
                    .unwrap_or_else(|| "—".to_string());

                let agg = non_null(pn.get("aggregateRating"));
                let rating = to_safe_decimal_float(agg.and_then(|a| a.get("ratingValue")));
                let review_count = to_safe_number(
                    non_null(agg.and_then(|a| a.get("reviewCount")))
                        .or_else(|| non_null(agg.and_then(|a| a.get("ratingCount")))),
                );

                let brand = non_null(pn.get("brand"));
                let brand_name = match brand {
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(b) if b.is_object() => {
                        b.get("name").and_then(|v| v.as_str()).map(String::from)
                    }
                    _ => None,
                };

                let description = pn.get("description").and_then(|v| v.as_str());
                let description_text = description.map(decode_html_entities).unwrap_or_default();
                let mut out = Map::new();
                out.insert("productId".into(), json!(product_id));
                out.insert(
                    "platform".into(),
                    json!(if source_url.contains("tiktok.com") { "tiktok_shop" } else { "tokopedia_shop" }),
                );
                out.insert(
                    "canonicalUrl".into(),
                    json!(format!("https://shop.tiktok.com/view/product/{product_id}")),
                );
                out.insert(
                    "semanticUrl".into(),
                    json!(format!("https://shop-id.tokopedia.com/pdp/product/{product_id}")),
                );
                out.insert("extractionSource".into(), json!("json_ld"));
                out.insert("title".into(), json!(decode_html_entities(name)));
                out.insert("descriptionText".into(), json!(description_text));
                out.insert(
                    "descriptionBlocks".into(),
                    json!(if description_text.trim().is_empty() {
                        Vec::<Value>::new()
                    } else {
                        vec![json!({"type": "text", "text": description_text})]
                    }),
                );
                out.insert("images".into(), json!(images));
                out.insert("thumbnails".into(), json!(thumb_images));
                out.insert(
                    "price".into(),
                    json!({"realPrice": real_price, "currency": currency}),
                );
                out.insert("soldCount".into(), Value::Null);
                out.insert("totalStock".into(), Value::Null);
                out.insert("rating".into(), num_to_value(rating));
                out.insert("reviewCount".into(), num_to_value(review_count));
                out.insert("categories".into(), json!(categories));
                out.insert("saleProps".into(), json!([]));
                out.insert("skus".into(), json!([]));
                out.insert("specifications".into(), json!([]));
                if let Some(b) = brand_name {
                    out.insert("seller".into(), json!({"name": b}));
                }
                out.insert("reviews".into(), json!([]));
                out.insert("fetchedAt".into(), json!(jsonutil::now_iso()));
                return Some(Value::Object(out));
            }
        }
    }

    // 2. OpenGraph / HTML Metadata fallback
    let og_title = get_meta(html, "property", "og:title");
    let og_desc = get_meta(html, "property", "og:description");
    let og_image = get_meta(html, "property", "og:image");
    let html_title = RE_TITLE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| decode_html_entities(m.as_str()))
        .unwrap_or_default();
    let meta_desc = get_meta(html, "name", "description");

    let resolved_title = if og_title.is_empty() { html_title } else { og_title.clone() };
    // Halaman non-produk (mis. halaman toko "Shop | Tokopedia", interstitial
    // keamanan) tidak boleh dianggap data produk: blok judul shell berdasarkan
    // substring/suffix, bukan hanya exact match (paritas TS).
    let normalized_title = resolved_title.trim().to_lowercase();
    let blocked_title_parts = [
        "security check",
        "access denied",
        "just a moment",
        "captcha",
        "verifikasi",
    ];
    let blocked_title_suffixes = [
        "| tokopedia",
        "| tiktok",
        "di tokopedia",
        "tokopedia shop",
        "tiktok shop",
    ];
    let is_shell_title = resolved_title.trim().is_empty()
        || matches!(normalized_title.as_str(), "tokopedia" | "tiktok" | "shop")
        || blocked_title_parts.iter().any(|p| normalized_title.contains(p))
        || blocked_title_suffixes.iter().any(|p| normalized_title.ends_with(p));
    if is_shell_title {
        return None;
    }

    let images: Vec<String> = if is_allowed_image_url(&og_image) {
        vec![upgrade_to_original_image_url(&og_image, "jpeg")]
    } else {
        Vec::new()
    };
    let thumbnails: Vec<String> = if is_allowed_image_url(&og_image) {
        vec![og_image.clone()]
    } else {
        Vec::new()
    };
    let description_text = if og_desc.is_empty() { meta_desc } else { og_desc };

    let mut out = Map::new();
    out.insert("productId".into(), json!(fallback_product_id));
    out.insert(
        "platform".into(),
        json!(if source_url.contains("tiktok.com") { "tiktok_shop" } else { "tokopedia_shop" }),
    );
    out.insert(
        "canonicalUrl".into(),
        json!(format!("https://shop.tiktok.com/view/product/{fallback_product_id}")),
    );
    out.insert(
        "semanticUrl".into(),
        json!(format!("https://shop-id.tokopedia.com/pdp/product/{fallback_product_id}")),
    );
    out.insert(
        "extractionSource".into(),
        json!(if og_title.is_empty() { "html_meta" } else { "opengraph" }),
    );
    out.insert("title".into(), json!(resolved_title));
    out.insert("descriptionText".into(), json!(description_text));
    out.insert(
        "descriptionBlocks".into(),
        json!(if description_text.is_empty() {
            Vec::<Value>::new()
        } else {
            vec![json!({"type": "text", "text": description_text})]
        }),
    );
    out.insert("images".into(), json!(images));
    out.insert("thumbnails".into(), json!(thumbnails));
    out.insert("price".into(), json!({"realPrice": "—", "currency": "IDR"}));
    out.insert("soldCount".into(), Value::Null);
    out.insert("totalStock".into(), Value::Null);
    out.insert("rating".into(), Value::Null);
    out.insert("reviewCount".into(), Value::Null);
    out.insert("categories".into(), json!(categories));
    out.insert("saleProps".into(), json!([]));
    out.insert("skus".into(), json!([]));
    out.insert("specifications".into(), json!([]));
    out.insert("reviews".into(), json!([]));
    out.insert("fetchedAt".into(), json!(jsonutil::now_iso()));
    Some(Value::Object(out))
}

/// Port extractProductViewFromHtml().
pub fn extract_product_view_from_html(
    html: &str,
    fallback_product_id: &str,
    source_url: &str,
) -> Option<Value> {
    if html.is_empty() || is_marketplace_challenge_html(html) {
        return None;
    }

    if let Some(loader_data) = parse_loader_data_from_html(html) {
        if let Some(primary) = build_from_loader_data(&loader_data, fallback_product_id, source_url) {
            return Some(primary);
        }
    }

    build_from_fallback_metadata(html, fallback_product_id, source_url)
}

// ---------------------------------------------------------------------------
// Port findMatchingSku() + getSelectedVariantImage()
// ---------------------------------------------------------------------------

fn sku_sale_props_of(sku: &Value) -> Vec<Value> {
    sku.get("skuSaleProps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}

fn sku_id_tokens(sku: &Value) -> Vec<String> {
    sku.get("salePropValueIds")
        .and_then(|v| v.as_str())
        .map(|s| s.split('_').filter(|t| !t.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

pub fn find_matching_sku(skus: &Value, selected_prop_values: &Value) -> Option<Value> {
    let arr = skus.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let entries: Vec<(String, String)> = selected_prop_values
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(_, v)| js_truthy(Some(v)))
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default();
    if entries.is_empty() {
        return Some(arr[0].clone());
    }

    let exact = arr.iter().find(|sku| {
        let props = sku_sale_props_of(sku);
        if !props.is_empty() {
            entries.iter().all(|(prop_id, val_id)| {
                props.iter().any(|sp| {
                    jsonutil::get_str_or(sp, "propId", "") == prop_id
                        && jsonutil::get_str_or(sp, "propValueId", "") == val_id
                })
            })
        } else {
            let tokens = sku_id_tokens(sku);
            entries.iter().all(|(_, val_id)| tokens.contains(val_id))
        }
    });
    if let Some(sku) = exact {
        return Some(sku.clone());
    }

    let partial = arr.iter().find(|sku| {
        let props = sku_sale_props_of(sku);
        let tokens = sku_id_tokens(sku);
        entries.iter().any(|(prop_id, val_id)| {
            props.iter().any(|sp| {
                jsonutil::get_str_or(sp, "propId", "") == prop_id
                    && jsonutil::get_str_or(sp, "propValueId", "") == val_id
            }) || tokens.contains(val_id)
        })
    });
    partial.cloned()
}

pub fn get_selected_variant_image(sale_props: &Value, selected_prop_values: &Value) -> Option<String> {
    let props = sale_props.as_array()?;
    for prop in props {
        let prop_id = jsonutil::get_str(prop, "propId").unwrap_or("");
        let selected_val_id = selected_prop_values.get(prop_id).and_then(|v| v.as_str());
        let Some(selected_val_id) = selected_val_id.filter(|s| !s.is_empty()) else {
            continue;
        };
        let values = prop.get("values").and_then(|v| v.as_array())?;
        for v in values {
            if jsonutil::get_str_or(v, "propValueId", "") == selected_val_id {
                if let Some(img) = jsonutil::get_str(v, "image") {
                    if is_allowed_image_url(img) {
                        return Some(img.to_string());
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// HTTP fetcher (port lib/product-fetcher.ts)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetchErr {
    Timeout,
    DisallowedDomain,
    FetchFailed,
    TooManyRedirects,
    Network,
}

#[derive(Debug, Clone)]
pub struct FetchFailure {
    pub status: u16,
    pub code: &'static str,
    pub error: String,
}

struct FetchedPage {
    status: u16,
    final_url: String,
    body: String,
}

/// Port isPrivateOrBlockedIp() — IPv4 + IPv6 (+ IPv4-mapped).
fn is_private_or_blocked_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let (a, b) = (o[0], o[1]);
            a == 0
                || a == 10
                || a == 127
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 100 && (64..=127).contains(&b))
                || a >= 224
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_private_or_blocked_ip(&IpAddr::V4(mapped));
            }
            let normalized = v6.to_string().to_lowercase();
            normalized == "::"
                || normalized == "::1"
                || normalized.starts_with("fe80:")
                || normalized.starts_with("fc")
                || normalized.starts_with("fd")
                || normalized.starts_with("::ffff:127.")
                || normalized.starts_with("::ffff:10.")
                || normalized.starts_with("::ffff:169.254.")
                || normalized.starts_with("::ffff:192.168.")
        }
    }
}

/// Port assertSafeOutboundUrl() + DNS pinning: resolve semua record via
/// lookup_host, tolak IP privat/literal, kembalikan pin SocketAddr agar
/// reqwest tidak melakukan DNS kedua (anti DNS-rebinding).
async fn assert_safe_outbound_url(raw_url: &str) -> Result<(Url, Vec<(String, SocketAddr)>), FetchErr> {
    if !is_allowed_marketplace_url(raw_url) {
        return Err(FetchErr::DisallowedDomain);
    }
    let parsed = Url::parse(raw_url).map_err(|_| FetchErr::DisallowedDomain)?;
    let host = parsed.host_str().unwrap_or("").to_string();
    if host.is_empty() {
        return Err(FetchErr::DisallowedDomain);
    }
    let bare_host = host.trim_start_matches('[').trim_end_matches(']').to_string();
    if bare_host.parse::<IpAddr>().is_ok() {
        return Err(FetchErr::DisallowedDomain);
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((bare_host.as_str(), port))
        .await
        .map_err(|_| FetchErr::FetchFailed)?
        .collect();
    if addrs.is_empty() {
        return Err(FetchErr::FetchFailed);
    }
    for a in &addrs {
        if is_private_or_blocked_ip(&a.ip()) {
            return Err(FetchErr::DisallowedDomain);
        }
    }
    let pins: Vec<(String, SocketAddr)> = addrs
        .into_iter()
        .map(|a| (bare_host.clone(), a))
        .collect();
    Ok((parsed, pins))
}

fn build_pinned_client(pins: &[(String, SocketAddr)]) -> Result<reqwest::Client, FetchErr> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .gzip(true);
    for (host, addr) in pins {
        builder = builder.resolve(host.as_str(), *addr);
    }
    builder.build().map_err(|_| FetchErr::FetchFailed)
}

/// Port safeFetchWithRedirects() — redirect manual <= 6 hop, semua hop
/// melewati assertSafeOutboundUrl, total dibungkus timeout.
async fn safe_fetch_with_redirects(
    start_url: &str,
    user_agent: &str,
    timeout_ms: u64,
    extra_cookie: Option<&str>,
) -> Result<FetchedPage, FetchErr> {
    let fut = async {
        let mut current_url = start_url.to_string();
        let mut pins: Vec<(String, SocketAddr)> = Vec::new();
        for _hop in 0..=MAX_REDIRECT_HOPS {
            let (_parsed, hop_pins) = assert_safe_outbound_url(&current_url).await?;
            for p in hop_pins {
                if !pins.iter().any(|(h, a)| h == &p.0 && a == &p.1) {
                    pins.push(p);
                }
            }
            let client = build_pinned_client(&pins)?;

            let mut req = client
                .get(&current_url)
                .header("User-Agent", user_agent)
                .header("Accept-Language", "id-ID,id;q=0.9,en-US;q=0.8")
                .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .header("Cache-Control", "no-cache");
            // Header navigasi dokumen Chrome (port BROWSER_NAVIGATION_HEADERS):
            // fetch tanpa header sec-fetch/sec-ch-ua sangat mudah dikenali WAF.
            if is_browser_like_ua(user_agent) {
                req = req
                    .header("sec-ch-ua", "\"Chromium\";v=\"131\", \"Not_A Brand\";v=\"24\"")
                    .header("sec-ch-ua-mobile", "?0")
                    .header("sec-ch-ua-platform", "\"Windows\"")
                    .header("Upgrade-Insecure-Requests", "1")
                    .header("Sec-Fetch-Dest", "document")
                    .header("Sec-Fetch-Mode", "navigate")
                    .header("Sec-Fetch-Site", "none")
                    .header("Sec-Fetch-User", "?1");
            }
            if let Some(cookie) = extra_cookie {
                req = req.header("Cookie", cookie);
            }
            let resp = req
                .send()
                .await
                .map_err(|_| FetchErr::Network)?;

            let status = resp.status().as_u16();
            if (300..400).contains(&status) {
                if let Some(loc) = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                {
                    let base = Url::parse(&current_url).map_err(|_| FetchErr::Network)?;
                    let next = base.join(loc).map_err(|_| FetchErr::Network)?.to_string();
                    if !is_allowed_marketplace_url(&next) {
                        return Err(FetchErr::DisallowedDomain);
                    }
                    current_url = next;
                    continue;
                }
            }

            let body = resp.text().await.map_err(|_| FetchErr::Network)?;
            return Ok(FetchedPage {
                status,
                final_url: current_url,
                body,
            });
        }
        Err(FetchErr::TooManyRedirects)
    };
    match tokio::time::timeout(Duration::from_millis(timeout_ms), fut).await {
        Ok(inner) => inner,
        Err(_) => Err(FetchErr::Timeout),
    }
}

async fn resolve_shortlink_url(short_url: &str) -> Result<FetchedPage, FetchErr> {
    safe_fetch_with_redirects(short_url, FETCH_USER_AGENTS[2], SHORTLINK_TIMEOUT_MS, None).await
}

/// Port fetchProductViewLive(). Sukses -> ProductViewData JSON. Gagal ->
/// FetchFailure {status, code, error} persis TS.
pub async fn fetch_product_view_live(
    _app: &AppState,
    raw_query: &str,
) -> Result<Value, FetchFailure> {
    let fail = |status: u16, code: &'static str, error: &str| FetchFailure {
        status,
        code,
        error: error.to_string(),
    };

    let parsed = parse_product_input(raw_query);
    if parsed.kind == ParsedKind::Invalid {
        let is_domain_error = parsed
            .extracted_url
            .as_deref()
            .map(|u| !is_allowed_marketplace_url(u))
            .unwrap_or(false);
        return Err(fail(
            400,
            if is_domain_error { "DISALLOWED_DOMAIN" } else { "INVALID_INPUT" },
            parsed.error.unwrap_or("Input Product ID atau URL tidak valid."),
        ));
    }

    let mut product_id = parsed.product_id.clone();
    let mut original_url = parsed.extracted_url.clone();
    let mut shortlink_html: Option<String> = None;

    if parsed.kind == ParsedKind::Shortlink {
        if let Some(short_url) = original_url.clone() {
            match resolve_shortlink_url(&short_url).await {
                Ok(res) => {
                    if let Some(pid) = extract_product_id_from_url(&res.final_url) {
                        product_id = Some(pid);
                    }
                    original_url = Some(res.final_url);
                    shortlink_html = Some(res.body);
                }
                Err(FetchErr::Timeout) => {
                    return Err(fail(
                        504,
                        "TIMEOUT",
                        "Shortlink timeout setelah 8 detik saat menyelesaikan redirect.",
                    ));
                }
                Err(FetchErr::DisallowedDomain) => {
                    return Err(fail(
                        400,
                        "DISALLOWED_DOMAIN",
                        "Redirect menuju domain yang tidak diizinkan oleh kebijakan keamanan.",
                    ));
                }
                // Error lain lanjut ke fase kandidat (shortlink juga bisa kena
                // challenge keamanan marketplace).
                Err(_) => {}
            }
        }
    }

    if product_id.is_none() && original_url.is_none() {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "Tidak dapat menemukan Product ID dari input yang diberikan.",
        ));
    }

    let candidates = build_candidate_urls(product_id.as_deref(), original_url.as_deref());
    if candidates.is_empty() {
        return Err(fail(400, "INVALID_INPUT", "URL produk tidak valid."));
    }

    // Coba ekstraksi dari HTML shortlink yang sudah di-resolve.
    if let Some(html) = shortlink_html.clone() {
        let fb_id = product_id.clone().unwrap_or_else(|| "unknown".into());
        let src = original_url.clone().unwrap_or_default();
        if let Some(data) = extract_product_view_from_html(&html, &fb_id, &src) {
            return Ok(data);
        }
    }

    let mut saw_challenge = false;
    let mut saw_not_found = false;
    let mut saw_timeout = false;
    let mut saw_html_without_data = false;
    let mut last_disallowed = false;
    let direct_deadline = Instant::now() + Duration::from_millis(DIRECT_PHASE_BUDGET_MS);

    'outer: for candidate_url in &candidates {
        // Jalur cepat: bila cookie sesi challenge masih tersimpan, fetch
        // langsung membawa cookie tersebut dan biasanya tidak kena challenge.
        let cookie_header = challenge_cookie_header(candidate_url);
        for ua in FETCH_USER_AGENTS {
            if Instant::now() > direct_deadline {
                break 'outer;
            }
            // port: min(PRODUCT_FETCH_TIMEOUT_MS, max(1_000, directDeadline - now))
            let remaining_ms = PRODUCT_FETCH_TIMEOUT_MS.min(
                Duration::from_millis(1_000)
                    .max(direct_deadline.saturating_duration_since(Instant::now()))
                    .as_millis() as u64,
            );
            match safe_fetch_with_redirects(candidate_url, ua, remaining_ms, cookie_header.as_deref())
                .await
            {
                Ok(res) => {
                    let resolved_id = product_id
                        .clone()
                        .or_else(|| extract_product_id_from_url(&res.final_url))
                        .unwrap_or_else(|| "unknown".into());

                    if is_product_not_found_html(&res.body, res.status) {
                        saw_not_found = true;
                        break; // tidak perlu coba UA lain untuk 404 definitif
                    }

                    if res.status == 403
                        || res.status == 429
                        || is_marketplace_challenge_html(&res.body)
                    {
                        saw_challenge = true;
                        // Sesi cookie basi/dicabut WAF — buang agar solve
                        // berikutnya mulai baru.
                        invalidate_challenge_cookies(candidate_url);
                        // Berhenti langsung: burst fetch justru memperburuk
                        // reputasi IP di Akamai. Seluruh penyelesaian challenge
                        // (stub PoW via bridge + ladder gigih) ditangani fase
                        // khusus setelah spray ini selesai (paritas TS).
                        break 'outer;
                    }

                    if let Some(extracted) =
                        extract_product_view_from_html(&res.body, &resolved_id, &res.final_url)
                    {
                        return Ok(extracted);
                    }
                    saw_html_without_data = true;
                }
                Err(FetchErr::Timeout) => saw_timeout = true,
                Err(FetchErr::DisallowedDomain) => {
                    last_disallowed = true;
                    break;
                }
                Err(_) => {}
            }
        }
    }

    if last_disallowed {
        return Err(fail(
            400,
            "DISALLOWED_DOMAIN",
            "Domain tujuan tidak diizinkan untuk pengambilan data produk.",
        ));
    }

    if saw_not_found && !saw_challenge {
        return Err(fail(
            404,
            "NOT_FOUND",
            "Produk tidak ditemukan, nonaktif, atau tidak bersifat publik di TikTok Shop / Tokopedia Shop.",
        ));
    }

    // -------------------------------------------------------------------------
    // Fase ladder PoW gigih TANPA browser (port lib/product-fetcher.ts).
    // Stub SSR challenge diselesaikan solver resmi unisec via bridge Node —
    // realtime 1-4 detik per attempt, bekerja juga di cloud tanpa Chromium.
    // WAF kadang mengangkat tantangan ke Security Check tier-2 (captcha)
    // selama beberapa detik; ladder mencoba ulang dengan jeda bertingkat
    // (1.5s → 3s → 6s) sehingga selalu ada attempt di luar jendela hukuman.
    // Bila bridge Node tidak tersedia, ladder dilewati dan fase browser
    // mengambil alih (jika ada).
    // -------------------------------------------------------------------------
    if saw_challenge && pow_bridge_available() {
        // Stub PoW hanya diterbitkan domain Tokopedia shop-id; pastikan
        // ladder membidik kandidat yang benar-benar bisa di-solve.
        let pow_target = candidates
            .iter()
            .find(|c| c.to_ascii_lowercase().contains("shop-id.tokopedia.com"))
            .cloned()
            .or_else(|| original_url.clone())
            .unwrap_or_else(|| candidates[0].clone());

        let ladder_deadline = Instant::now() + Duration::from_millis(POW_LADDER_BUDGET_MS);
        for attempt in 0..POW_LADDER_MAX_ATTEMPTS {
            let remaining_ms = ladder_deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u64;
            if remaining_ms < 6_000 {
                break;
            }
            let budget = remaining_ms.min(18_000).max(6_000);
            match render_with_pow_bridge(&pow_target, budget).await {
                Ok(page) => {
                    // Cookie ssr_pass hasil solve diingat untuk fetch langsung
                    // berikutnya (jalur cepat tanpa solve ulang).
                    remember_challenge_cookies(&page.final_url, &page.cookies);
                    if is_product_not_found_html(&page.html, 200) {
                        saw_not_found = true;
                        break;
                    }
                    let resolved_id_pow = product_id
                        .clone()
                        .or_else(|| extract_product_id_from_url(&page.final_url))
                        .unwrap_or_else(|| "unknown".into());
                    if let Some(extracted) =
                        extract_product_view_from_html(&page.html, &resolved_id_pow, &page.final_url)
                    {
                        return Ok(extracted);
                    }
                    if !is_marketplace_challenge_html(&page.html) {
                        saw_html_without_data = true;
                    }
                }
                Err(BrowserRenderErr::Unavailable) => {
                    // Bridge Node tidak tersedia — lanjut fase browser.
                    break;
                }
                Err(_) => {
                    // Solve gagal di attempt ini — jeda lalu coba challenge segar.
                }
            }
            if attempt + 1 >= POW_LADDER_MAX_ATTEMPTS {
                break;
            }
            let backoff_ms = (1_500u64).saturating_mul(1 << attempt.min(6));
            let wait_ms = backoff_ms.min(
                ladder_deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64,
            );
            if wait_ms > 0 {
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            }
        }
    }

    if saw_not_found && saw_challenge {
        // Ladder menemukan 404 setelah challenge terlewati — produk
        // benar-benar tidak ada, bukan sekadar dibatasi WAF.
        return Err(fail(
            404,
            "NOT_FOUND",
            "Produk tidak ditemukan, nonaktif, atau tidak bersifat publik di TikTok Shop / Tokopedia Shop.",
        ));
    }

    // -------------------------------------------------------------------------
    // Fase render browser: dipakai saat marketplace memicu security check atau
    // mengirim HTML tanpa structured data. Headless Chromium (playwright-core
    // via bridge scripts/product_browser_render.mjs) menyelesaikan challenge
    // proof-of-work secara otomatis. Bila Chromium/playwright-core tidak
    // tersedia, fase ini dilewati dengan cepat dan error informatif tetap
    // dikembalikan (paritas lib/product-fetcher.ts).
    // -------------------------------------------------------------------------
    if saw_challenge || saw_html_without_data || saw_timeout {
        if browser_render_available() {
            // URL asli pengguna paling akurat (bisa berisi sku_id/slug). Tambahkan
            // maksimal satu kandidat kanonik agar total request ke marketplace
            // tetap rendah — burst hanya memicu challenge tambahan.
            let primary = original_url.clone().unwrap_or_else(|| candidates[0].clone());
            let fallback = candidates.iter().find(|c| **c != primary).cloned();
            let browser_candidates: Vec<String> = [Some(primary), fallback]
                .into_iter()
                .flatten()
                .filter(|u| is_allowed_marketplace_url(u))
                .collect();
            let browser_deadline =
                Instant::now() + Duration::from_millis(BROWSER_RENDER_BUDGET_MS);

            let mut browser_saw_challenge = false;
            for candidate_url in browser_candidates {
                let remaining_ms = browser_deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64;
                if remaining_ms < 8_000 {
                    break;
                }
                match render_with_browser(&candidate_url, remaining_ms.min(30_000)).await {
                    Ok(page) => {
                        // Cookie sesi hasil penyelesaian PoW diingat untuk
                        // jalur fetch langsung berikutnya (tanpa browser).
                        remember_challenge_cookies(&page.final_url, &page.cookies);
                        let resolved_id = product_id
                            .clone()
                            .or_else(|| extract_product_id_from_url(&page.final_url))
                            .unwrap_or_else(|| "unknown".into());
                        if let Some(extracted) =
                            extract_product_view_from_html(&page.html, &resolved_id, &page.final_url)
                        {
                            return Ok(extracted);
                        }
                        browser_saw_challenge = is_marketplace_challenge_html(&page.html);
                    }
                    Err(BrowserRenderErr::ChallengePersistent) => browser_saw_challenge = true,
                    Err(BrowserRenderErr::Unavailable) => break,
                    Err(_) => continue,
                }
            }

            if browser_saw_challenge {
                return Err(fail(
                    502,
                    "ACCESS_RESTRICTED",
                    "Marketplace masih menampilkan Security Check untuk halaman ini. Coba ulang beberapa saat lagi, atau gunakan data produk yang sudah tersimpan di katalog.",
                ));
            }
        }
    }

    if saw_challenge {
        return Err(fail(
            502,
            "ACCESS_RESTRICTED",
            "Akses ke halaman produk sedang dibatasi ketat oleh sistem keamanan marketplace meskipun sudah dicoba berkali-kali. Tunggu 1-2 menit lalu coba lagi, atau gunakan data produk yang sudah tersimpan di katalog.",
        ));
    }

    if saw_timeout && !saw_html_without_data {
        return Err(fail(
            504,
            "TIMEOUT",
            "Permintaan ke halaman produk melebihi batas waktu (termasuk fase render browser).",
        ));
    }

    if saw_html_without_data {
        return Err(fail(
            422,
            "NO_STRUCTURED_DATA",
            "Halaman berhasil dimuat, namun structured data produk (loaderData / JSON-LD) tidak ditemukan.",
        ));
    }

    Err(fail(
        502,
        "FETCH_FAILED",
        "Gagal mengambil halaman produk dari marketplace.",
    ))
}

// ---------------------------------------------------------------------------
// Fase render browser (port lib/product-browser.ts via bridge Node)
// ---------------------------------------------------------------------------

// Port BROWSER_RENDER_BUDGET_MS (60 detik, paritas TS).
const BROWSER_RENDER_BUDGET_MS: u64 = 60_000;
// Fase ladder PoW gigih (port POW_LADDER_*): jeda bertingkat 1.5s → 3s → 6s
// untuk keluar dari jendela "hukuman" Security Check tier-2 WAF.
const POW_LADDER_BUDGET_MS: u64 = 45_000;
const POW_LADDER_MAX_ATTEMPTS: usize = 4;

#[derive(Debug)]
enum BrowserRenderErr {
    Unavailable,
    Timeout,
    ChallengePersistent,
    NavError(String),
}

fn project_root_dir() -> std::path::PathBuf {
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

/// Port resolveChromiumPath(): env override → cache ms-playwright → sistem
/// → direktori agent-browser.
fn find_chromium_path() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let looks_real = |p: &PathBuf| p.exists();
    if let Ok(env_path) = std::env::var("KATALIS_CHROMIUM_PATH") {
        let trimmed = PathBuf::from(env_path.trim());
        if looks_real(&trimmed) {
            return Some(trimmed);
        }
    }
    let mut bases: Vec<PathBuf> = Vec::new();
    if let Ok(bp) = std::env::var("PLAYWRIGHT_BROWSERS_PATH") {
        if !bp.trim().is_empty() {
            bases.push(PathBuf::from(bp));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        bases.push(PathBuf::from(home).join(".cache").join("ms-playwright"));
    }
    for base in bases {
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("chromium-"))
                    .unwrap_or(false)
            })
            .collect();
        dirs.sort_by_key(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.split('-').nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        });
        dirs.reverse();
        for dir in dirs {
            for sub in ["chrome-linux64", "chrome-linux", "chrome-win64", "chrome-win", "chrome-mac"] {
                let candidate = dir.join(sub).join("chrome");
                if looks_real(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    let system = [
        "/usr/local/bin/chromium",
        "/usr/local/bin/chromium-browser",
        "/usr/local/bin/google-chrome",
        "/usr/local/bin/google-chrome-stable",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/snap/bin/chromium",
    ];
    for c in system {
        let p = PathBuf::from(c);
        if looks_real(&p) {
            return Some(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let base = std::path::PathBuf::from(home).join(".agent-browser").join("browsers");
        if let Ok(entries) = std::fs::read_dir(&base) {
            let mut dirs: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            dirs.sort();
            dirs.reverse();
            for dir in dirs {
                let candidate = dir.join("chrome");
                if looks_real(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Ketersediaan bridge PoW: node + script product_pow_render.mjs ada.
fn pow_bridge_available() -> bool {
    static AVAILABLE: Lazy<bool> = Lazy::new(|| {
        node_binary_available()
            && project_root_dir()
                .join("scripts")
                .join("product_pow_render.mjs")
                .exists()
    });
    *AVAILABLE
}

fn node_binary_available() -> bool {
    std::process::Command::new("node")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Port isBrowserRenderingAvailable() — dicek sekali (cache).
fn browser_render_available() -> bool {
    static AVAILABLE: Lazy<bool> = Lazy::new(|| {
        if std::env::var("KATALIS_DISABLE_BROWSER_RENDER").as_deref() == Ok("1") {
            return false;
        }
        let node_ok = std::process::Command::new("node")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        node_ok
            && find_chromium_path().is_some()
            && project_root_dir()
                .join("node_modules")
                .join("playwright-core")
                .exists()
            && project_root_dir()
                .join("scripts")
                .join("product_browser_render.mjs")
                .exists()
    });
    *AVAILABLE
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Cache cookie sesi hasil penyelesaian challenge PoW marketplace.
// Browser headless menyelesaikan proof-of-work sekali; cookie tangkapan
// dipakai ulang oleh fetch langsung sehingga request berikutnya tidak perlu
// render browser — jalur cepat real-time (~1 detik per produk).
// ---------------------------------------------------------------------------

/// Cookie challenge dipatok maksimum 30 menit agar tidak memakai sesi basi.
const CHALLENGE_COOKIE_TTL_MS: u64 = 30 * 60 * 1000;

#[derive(Clone, Debug)]
struct StoredChallengeCookie {
    name: String,
    value: String,
    expires_ms: u64,
}

static CHALLENGE_COOKIES: Lazy<Mutex<HashMap<String, Vec<StoredChallengeCookie>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Kunci bucket = registrable domain (dua label terakhir, mis. tokopedia.com,
/// tiktok.com) agar cookie tidak bocor antar marketplace.
fn registrable_domain(url: &str) -> Option<String> {
    let host = Url::parse(url).ok()?.host_str()?.to_lowercase();
    let host = host.split(':').next().unwrap_or("");
    let parts: Vec<&str> = host.split('.').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    // Host IP bukan registrable domain.
    if parts.iter().all(|p| p.parse::<u8>().is_ok()) {
        return None;
    }
    Some(parts[parts.len() - 2..].join("."))
}

/// Simpan cookie hasil render browser (shape playwright: name/value/domain/
/// expires-detik; -1 = session cookie).
fn remember_challenge_cookies(final_url: &str, cookies: &Value) {
    let Some(bucket) = registrable_domain(final_url) else {
        return;
    };
    let Some(arr) = cookies.as_array() else {
        return;
    };
    let now = now_ms();
    let mut stored: Vec<StoredChallengeCookie> = Vec::new();
    for c in arr.iter().filter_map(|c| c.as_object()) {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let value = c.get("value").and_then(|v| v.as_str()).unwrap_or("");
        if name.trim().is_empty() || value.is_empty() {
            continue;
        }
        let expires_ms = match c.get("expires").and_then(|v| v.as_f64()) {
            Some(s) if s > 0.0 => (s * 1000.0) as u64,
            _ => now + CHALLENGE_COOKIE_TTL_MS,
        }
        .min(now + CHALLENGE_COOKIE_TTL_MS);
        stored.push(StoredChallengeCookie {
            name: name.to_string(),
            value: value.to_string(),
            expires_ms,
        });
    }
    if stored.is_empty() {
        return;
    }
    if let Ok(mut map) = CHALLENGE_COOKIES.lock() {
        map.insert(bucket, stored);
    }
}

/// Header Cookie untuk fetch langsung ke marketplace, bila cache masih valid.
fn challenge_cookie_header(url: &str) -> Option<String> {
    let bucket = registrable_domain(url)?;
    let map = CHALLENGE_COOKIES.lock().ok()?;
    let stored = map.get(&bucket)?;
    let now = now_ms();
    let header: Vec<String> = stored
        .iter()
        .filter(|c| c.expires_ms > now)
        .map(|c| format!("{}={}", c.name, c.value))
        .collect();
    if header.is_empty() {
        None
    } else {
        Some(header.join("; "))
    }
}

/// Hapus cache cookie (dipanggil saat marketplace membalas dengan challenge
/// baru — sesi basi / dicabut WAF).
fn invalidate_challenge_cookies(url: &str) {
    if let Some(bucket) = registrable_domain(url) {
        if let Ok(mut map) = CHALLENGE_COOKIES.lock() {
            map.remove(&bucket);
        }
    }
}

/// Jalankan bridge Node `scripts/product_browser_render.mjs` — hasil JSON di stdout.
#[derive(Debug)]
struct BrowserPage {
    html: String,
    final_url: String,
    cookies: Value,
}

async fn render_with_browser(
    url: &str,
    deadline_ms: u64,
) -> Result<BrowserPage, BrowserRenderErr> {
    let script = project_root_dir().join("scripts").join("product_browser_render.mjs");
    spawn_bridge_script(&script, url, deadline_ms).await
}

/// Jalankan bridge Node `scripts/product_pow_render.mjs` — menyelesaikan stub
/// SSR challenge PoW Tokopedia TANPA browser (solver resmi di sandbox vm).
/// Protokol stdout identik dengan bridge browser.
async fn render_with_pow_bridge(
    url: &str,
    deadline_ms: u64,
) -> Result<BrowserPage, BrowserRenderErr> {
    let script = project_root_dir().join("scripts").join("product_pow_render.mjs");
    spawn_bridge_script(&script, url, deadline_ms).await
}

/// Inti bersama render_with_browser / render_with_pow_bridge.
async fn spawn_bridge_script(
    script: &std::path::Path,
    url: &str,
    deadline_ms: u64,
) -> Result<BrowserPage, BrowserRenderErr> {
    use std::process::Stdio;
    let child = tokio::process::Command::new("node")
        .arg(script)
        .arg(url)
        .arg(deadline_ms.to_string())
        .current_dir(project_root_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();

    let child = match child {
        Ok(c) => c,
        Err(_) => return Err(BrowserRenderErr::Unavailable),
    };

    let wait = child.wait_with_output();
    let output = match tokio::time::timeout(
        Duration::from_millis(deadline_ms + 20_000),
        wait,
    )
    .await
    {
        Ok(Ok(out)) => out,
        _ => return Err(BrowserRenderErr::Timeout),
    };

    let parsed: Value = match serde_json::from_slice(&output.stdout) {
        Ok(v) => v,
        Err(_) => {
            let stderr_snippet =
                String::from_utf8_lossy(&output.stderr[..output.stderr.len().min(300)]).trim().to_string();
            tracing::warn!(
                "render_with_browser: stdout bridge tidak valid ({} bytes stderr){}",
                output.stderr.len(),
                if stderr_snippet.is_empty() {
                    String::new()
                } else {
                    format!(": {stderr_snippet}")
                }
            );
            return Err(BrowserRenderErr::NavError("Output bridge tidak valid.".into()));
        }
    };
    let bridge_error = jsonutil::get_str_or(&parsed, "error", "");
    tracing::info!(
        "render_with_browser: url={} error={:?} detail={}",
        url,
        bridge_error,
        jsonutil::get_str_or(&parsed, "detail", "")
    );
    match bridge_error {
        "" => {
            let html = jsonutil::get_str_or(&parsed, "html", "").to_string();
            let final_url = jsonutil::get_str_or(&parsed, "finalUrl", url).to_string();
            let cookies = parsed.get("cookies").cloned().unwrap_or(Value::Null);
            if html.is_empty() {
                Err(BrowserRenderErr::NavError("HTML kosong dari bridge.".into()))
            } else {
                Ok(BrowserPage {
                    html,
                    final_url,
                    cookies,
                })
            }
        }
        "UNAVAILABLE" => Err(BrowserRenderErr::Unavailable),
        "CHALLENGE_PERSISTENT" => Err(BrowserRenderErr::ChallengePersistent),
        "TIMEOUT" => Err(BrowserRenderErr::Timeout),
        other => Err(BrowserRenderErr::NavError(other.to_string())),
    }
}

// ---------------------------------------------------------------------------
// Store integration (port getProductViewEntry / buildFallbackProductViewData /
// saveProductViewEntryFromLive dari lib/server-store.ts)
// ---------------------------------------------------------------------------

pub fn get_product_view_entry<'a>(state: &'a Value, product_id: &str) -> Option<&'a Value> {
    state.get("productViewRecords").and_then(|p| p.get(product_id))
}

/// Port buildFallbackProductViewData() — bangun ProductViewData dari entry
/// katalog tersimpan (cache) bila fetch live gagal.
pub fn build_fallback_product_view_data(entry: &Value, state: &Value) -> Value {
    let product_id = jsonutil::get_str_or(entry, "product_id", "");
    let campaign = entry.get("campaign").cloned().unwrap_or(Value::Null);
    let custom = entry.get("customProductView").filter(|v| v.is_object());

    let catalog_product = state
        .get("products")
        .and_then(|p| p.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|p| jsonutil::get_str(p, "id").map(|id| id == product_id).unwrap_or(false))
        });

    let custom_title = custom.and_then(|c| c.get("title"));
    let catalog_name = catalog_product.and_then(|p| p.get("name"));
    let title = if js_truthy(custom_title) {
        custom_title
            .unwrap()
            .as_str()
            .unwrap_or_default()
            .to_string()
    } else if js_truthy(catalog_name) {
        catalog_name.unwrap().as_str().unwrap_or_default().to_string()
    } else {
        let kategori = jsonutil::get_str_or(&campaign, "kategori", "");
        format!("TikTok Shop Product {product_id} ({kategori})")
    };

    let harga_idr = jsonutil::get_f64(&campaign, "harga_idr").unwrap_or(0.0);
    let formatted_price = format!("Rp{}", format_id_id(harga_idr));

    let custom_images = custom
        .and_then(|c| c.get("images"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .cloned();
    let images = custom_images.unwrap_or_else(|| {
        catalog_product
            .and_then(|p| jsonutil::get_str(p, "image"))
            .filter(|s| !s.is_empty())
            .map(|s| vec![json!(s)])
            .unwrap_or_default()
    });

    let custom_desc = custom.and_then(|c| c.get("descriptionText"));
    let catalog_description = catalog_product.and_then(|p| p.get("description"));
    let campaign_analisis = campaign.get("analisis");
    let description_text = if js_truthy(custom_desc) {
        custom_desc.unwrap().as_str().unwrap_or_default().to_string()
    } else if js_truthy(catalog_description) {
        catalog_description.unwrap().as_str().unwrap_or_default().to_string()
    } else if js_truthy(campaign_analisis) {
        campaign_analisis.unwrap().as_str().unwrap_or_default().to_string()
    } else {
        String::new()
    };

    let custom_blocks = custom
        .and_then(|c| c.get("descriptionBlocks"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .cloned();
    let description_blocks = custom_blocks.unwrap_or_else(|| {
        let text = if js_truthy(campaign_analisis) {
            campaign_analisis.unwrap().as_str().unwrap_or_default().to_string()
        } else if js_truthy(catalog_description) {
            catalog_description.unwrap().as_str().unwrap_or_default().to_string()
        } else {
            title.clone()
        };
        vec![json!({"type": "text", "text": text})]
    });

    let price = custom
        .and_then(|c| non_null(c.get("price")))
        .cloned()
        .unwrap_or_else(|| json!({"realPrice": formatted_price, "currency": "IDR"}));

    let sold_count = non_null(campaign.get("total_sales"))
        .or_else(|| catalog_product.and_then(|p| non_null(p.get("unitsSold"))))
        .cloned()
        .unwrap_or(Value::Null);
    let total_stock = custom
        .and_then(|c| non_null(c.get("totalStock")))
        .cloned()
        .unwrap_or(Value::Null);
    let rating = non_null(custom.and_then(|c| c.get("rating")))
        .or_else(|| catalog_product.and_then(|p| non_null(p.get("rating"))))
        .cloned()
        .unwrap_or(Value::Null);
    let review_count = custom
        .and_then(|c| non_null(c.get("reviewCount")))
        .cloned()
        .unwrap_or(Value::Null);

    let custom_categories = custom
        .and_then(|c| c.get("categories"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .cloned();
    let categories = custom_categories
        .unwrap_or_else(|| vec![json!(jsonutil::get_str_or(&campaign, "kategori", ""))]);

    let custom_seller = custom.and_then(|c| non_null(c.get("seller")));
    let seller: Value = custom_seller.cloned().unwrap_or_else(|| {
        let name = catalog_product
            .and_then(|p| non_null(p.get("shopName")))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| "Toko Terkurasi Admin".to_string());
        let p_rating = catalog_product
            .and_then(|p| non_null(p.get("rating")))
            .cloned()
            .unwrap_or(Value::Null);
        json!({"name": name, "rating": p_rating})
    });

    let custom_or_empty = |key: &str| -> Value {
        custom
            .and_then(|c| non_null(c.get(key)))
            .cloned()
            .unwrap_or_else(|| json!([]))
    };

    let mut out = Map::new();
    out.insert("productId".into(), json!(product_id));
    out.insert("platform".into(), json!("tiktok_shop"));
    out.insert(
        "canonicalUrl".into(),
        json!(format!("https://shop-id.tiktok.com/view/product/{product_id}")),
    );
    out.insert(
        "semanticUrl".into(),
        json!(format!("https://shop-id.tokopedia.com/pdp/product/{product_id}")),
    );
    out.insert("extractionSource".into(), json!("loaderData"));
    out.insert("title".into(), json!(title));
    out.insert("descriptionText".into(), json!(description_text));
    out.insert("descriptionBlocks".into(), Value::Array(description_blocks));
    out.insert("images".into(), Value::Array(images.clone()));
    out.insert("thumbnails".into(), Value::Array(images));
    out.insert("price".into(), price);
    out.insert("soldCount".into(), sold_count);
    out.insert("totalStock".into(), total_stock);
    out.insert("rating".into(), rating);
    out.insert("reviewCount".into(), review_count);
    out.insert("categories".into(), Value::Array(categories));
    out.insert("saleProps".into(), custom_or_empty("saleProps"));
    out.insert("skus".into(), custom_or_empty("skus"));
    out.insert("specifications".into(), custom_or_empty("specifications"));
    out.insert("seller".into(), seller);
    out.insert("reviews".into(), custom_or_empty("reviews"));
    out.insert(
        "fetchedAt".into(),
        json!(jsonutil::get_str_or(entry, "updatedAt", "")),
    );
    Value::Object(out)
}

/// Port saveProductViewEntryFromLive() — simpan hasil fetch live ke
/// store.productViewRecords via mutate_store (bump syncVersion + event).
/// Tidak fatal bila gagal (read-only mode).
pub fn save_product_view_entry_from_live(app: &AppState, data: &Value) -> bool {
    let product_id = js_string(data.get("productId"));
    if product_id.is_empty() {
        return false;
    }
    let title = jsonutil::get_str(data, "title").unwrap_or("").to_string();

    let result = store::mutate_store(
        app,
        json!({
            "type": "catalog_updated",
            "section": "product-view",
            "scope": "product_view",
            "ids": [product_id],
        }),
        |state| {
            let now = jsonutil::now_iso();
            let existing = state
                .get("productViewRecords")
                .and_then(|p| p.get(&product_id))
                .cloned();
            let existing_campaign = existing
                .as_ref()
                .and_then(|e| e.get("campaign"))
                .cloned()
                .unwrap_or(Value::Null);
            let existing_extra = existing
                .as_ref()
                .and_then(|e| e.get("extra"))
                .cloned()
                .unwrap_or(Value::Null);

            let price_obj = data.get("price");
            let real = parse_price_text_to_idr(price_obj.and_then(|p| jsonutil::get_str(p, "realPrice")));
            let live_price_idr = if real > 0 {
                real
            } else {
                let min = parse_price_text_to_idr(price_obj.and_then(|p| jsonutil::get_str(p, "minSkuPrice")));
                if min > 0 {
                    min
                } else {
                    parse_price_text_to_idr(price_obj.and_then(|p| jsonutil::get_str(p, "maxSkuPrice")))
                }
            };

            // restOfData = data tanpa productId & fetchedAt
            let mut rest = data.clone();
            if let Some(o) = rest.as_object_mut() {
                o.remove("productId");
                o.remove("fetchedAt");
            }

            let description_text = jsonutil::get_str(data, "descriptionText").unwrap_or("");
            let analisis_slice: String = description_text.chars().take(400).collect();

            let mut campaign = Map::new();
            campaign.insert("product_id".into(), json!(product_id));
            campaign.insert(
                "harga_idr".into(),
                if live_price_idr > 0 {
                    json!(live_price_idr)
                } else {
                    non_null(existing_campaign.get("harga_idr"))
                        .cloned()
                        .unwrap_or(json!(0))
                },
            );
            campaign.insert(
                "komisi_persen".into(),
                non_null(existing_campaign.get("komisi_persen")).cloned().unwrap_or(json!(0)),
            );
            campaign.insert(
                "komisi_idr".into(),
                non_null(existing_campaign.get("komisi_idr")).cloned().unwrap_or(json!(0)),
            );
            campaign.insert(
                "total_sales".into(),
                non_null(data.get("soldCount"))
                    .or_else(|| non_null(existing_campaign.get("total_sales")))
                    .cloned()
                    .unwrap_or(json!(0)),
            );
            campaign.insert(
                "tren".into(),
                non_null(existing_campaign.get("tren")).cloned().unwrap_or(json!("live")),
            );
            campaign.insert(
                "pertumbuhan_persen".into(),
                non_null(existing_campaign.get("pertumbuhan_persen")).cloned().unwrap_or(json!(0)),
            );
            campaign.insert(
                "analisis".into(),
                if !analisis_slice.is_empty() {
                    json!(analisis_slice)
                } else if js_truthy(existing_campaign.get("analisis")) {
                    existing_campaign.get("analisis").cloned().unwrap_or(Value::Null)
                } else {
                    json!(title)
                },
            );
            campaign.insert(
                "tingkat_keyakinan".into(),
                non_null(existing_campaign.get("tingkat_keyakinan"))
                    .cloned()
                    .unwrap_or(json!("data-live")),
            );
            campaign.insert(
                "market".into(),
                non_null(existing_campaign.get("market")).cloned().unwrap_or(json!("ID")),
            );
            campaign.insert(
                "periode".into(),
                non_null(existing_campaign.get("periode")).cloned().unwrap_or(json!("live")),
            );
            let categories = data.get("categories").and_then(|v| v.as_array());
            campaign.insert(
                "kategori".into(),
                non_null(categories.and_then(|c| c.get(0)))
                    .or_else(|| non_null(existing_campaign.get("kategori")))
                    .cloned()
                    .unwrap_or(json!("Lainnya")),
            );
            if let Some(sub) = non_null(categories.and_then(|c| c.get(1)))
                .or_else(|| non_null(existing_campaign.get("subCategory")))
                .cloned()
            {
                campaign.insert("subCategory".into(), sub);
            }
            campaign.insert(
                "catatan".into(),
                non_null(existing_campaign.get("catatan")).cloned().unwrap_or(json!("")),
            );
            campaign.insert(
                "videos".into(),
                non_null(existing_campaign.get("videos")).cloned().unwrap_or(json!([])),
            );

            let mut extra = existing_extra
                .as_object()
                .cloned()
                .unwrap_or_else(Map::new);
            extra.insert(
                "fetchedAtLive".into(),
                jsonutil::get_str(data, "fetchedAt")
                    .map(|s| json!(s))
                    .unwrap_or_else(|| json!(now.clone())),
            );
            match jsonutil::get_str(data, "extractionSource") {
                Some(src) => {
                    extra.insert("extractionSource".into(), json!(src));
                }
                None => {
                    extra.remove("extractionSource");
                }
            }

            let mut entry = Map::new();
            entry.insert("product_id".into(), json!(product_id));
            entry.insert("campaign".into(), Value::Object(campaign));
            entry.insert("customProductView".into(), rest);
            entry.insert("extra".into(), Value::Object(extra));
            entry.insert("updatedAt".into(), json!(now));

            if let Some(records) = state
                .get_mut("productViewRecords")
                .and_then(|p| p.as_object_mut())
            {
                records.insert(product_id.clone(), Value::Object(entry));
            }

            store::add_sync_log(
                state,
                json!({
                    "section": "product-view",
                    "action": "update",
                    "summary": format!(
                        "Data live Product View tersimpan: {}",
                        title.chars().take(80).collect::<String>()
                    ),
                    "count": 1,
                    "engine": "typescript",
                    "targetId": product_id,
                    "result": "success",
                }),
            );
        },
    );
    result.is_ok()
}

// ---------------------------------------------------------------------------
// Handlers (port app/api/product-view/route.ts + download-image/route.ts)
// ---------------------------------------------------------------------------

fn no_store(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    resp
}

fn status_from_u16(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// POST /api/product-view — body {query}.
pub async fn handle_product_view(
    app: Arc<AppState>,
    _session: &SessionUser,
    body: &Value,
) -> Result<Response, ApiError> {
    let query_value = body.as_object().and_then(|o| o.get("query"));
    let query = match query_value {
        Some(Value::String(s)) => s.as_str(),
        _ => "",
    };

    if query.trim().is_empty() {
        return Err(ApiError::with_code(
            StatusCode::BAD_REQUEST,
            "Masukkan Product ID atau URL produk TikTok Shop.",
            "INVALID_INPUT",
        ));
    }

    if query.chars().count() > 1200 {
        return Err(ApiError::with_code(
            StatusCode::BAD_REQUEST,
            "Input terlalu panjang.",
            "INVALID_INPUT",
        ));
    }

    let parsed_input = parse_product_input(query);
    let direct_stored_entry = parsed_input.product_id.as_deref().and_then(|pid| {
        store::load_store(&app)
            .ok()
            .and_then(|state| get_product_view_entry(&state, pid).cloned())
    });

    match fetch_product_view_live(&app, query).await {
        Ok(data) => {
            // Simpan hasil fetch live ke katalog agar tampilan berikutnya
            // instan dan data tetap tersedia saat marketplace memicu
            // security check. Tidak fatal.
            let _ = save_product_view_entry_from_live(&app, &data);
            let product_id = jsonutil::get_str(&data, "productId").unwrap_or("").to_string();
            let campaign_insight = store::load_store(&app)
                .ok()
                .and_then(|state| get_product_view_entry(&state, &product_id).cloned())
                .and_then(|e| non_null(e.get("campaign")).cloned())
                .unwrap_or(Value::Null);
            Ok(no_store(
                Json(json!({"ok": true, "data": data, "campaignInsight": campaign_insight})).into_response(),
            ))
        }
        Err(f) => {
            if let Some(entry) = direct_stored_entry {
                let state = store::load_store(&app)?;
                let data = build_fallback_product_view_data(&entry, &state);
                let campaign = non_null(entry.get("campaign")).cloned().unwrap_or(Value::Null);
                return Ok(no_store(
                    Json(json!({"ok": true, "data": data, "campaignInsight": campaign})).into_response(),
                ));
            }
            Err(ApiError::with_body(
                status_from_u16(f.status),
                json!({"ok": false, "code": f.code, "error": f.error}),
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// GET /api/product-view/download-image (SSRF-safe image proxy)
// ---------------------------------------------------------------------------

fn sanitize_base_filename(raw: Option<&str>) -> String {
    static RE_EXT: Lazy<Regex> = Lazy::new(|| Regex::new(r"\.[^/.]+$").unwrap());
    static RE_BAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-zA-Z0-9_-]+").unwrap());
    static RE_EDGE_DASH: Lazy<Regex> = Lazy::new(|| Regex::new(r"^-+|-+$").unwrap());

    let cleaned = RE_EDGE_DASH
        .replace_all(
            &RE_BAD.replace_all(
                &RE_EXT.replace(raw.unwrap_or("product-image"), ""),
                "-",
            ),
            "",
        )
        .to_string();
    let cleaned: String = cleaned.chars().take(72).collect();
    if cleaned.is_empty() {
        "product-image".to_string()
    } else {
        cleaned
    }
}

fn ext_from_content_type(content_type: &str) -> &'static str {
    let lower = content_type.to_lowercase();
    if lower.contains("image/png") {
        "png"
    } else if lower.contains("image/webp") {
        "webp"
    } else if lower.contains("image/gif") {
        "gif"
    } else {
        "jpg"
    }
}

enum ImageFetchErr {
    Disallowed,
    TooLarge,
    Skip,
    Failed,
}

/// Port assertSafeImageHost() + fetch kandidat gambar dengan pinned DNS.
async fn fetch_image_candidate(target_url: &str) -> Result<(String, bytes::Bytes), ImageFetchErr> {
    if !is_allowed_image_url(target_url) || target_url.starts_with('/') {
        return Err(ImageFetchErr::Disallowed);
    }
    let parsed = Url::parse(target_url).map_err(|_| ImageFetchErr::Disallowed)?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ImageFetchErr::Disallowed);
    }
    let host = parsed.host_str().unwrap_or("").to_string();
    let bare_host = host.trim_start_matches('[').trim_end_matches(']').to_string();
    if bare_host.parse::<IpAddr>().is_ok() {
        return Err(ImageFetchErr::Disallowed);
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((bare_host.as_str(), port))
        .await
        .map_err(|_| ImageFetchErr::Failed)?
        .collect();
    if addrs.is_empty() {
        return Err(ImageFetchErr::Failed);
    }
    for a in &addrs {
        if is_private_or_blocked_ip(&a.ip()) {
            return Err(ImageFetchErr::Disallowed);
        }
    }

    let fut = async {
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .gzip(true);
        for a in &addrs {
            builder = builder.resolve(bare_host.as_str(), *a);
        }
        let client = builder.build().map_err(|_| ImageFetchErr::Failed)?;
        let resp = client
            .get(target_url)
            .header("User-Agent", CHROME_UA)
            .header("Accept", "image/avif,image/webp,image/png,image/jpeg,*/*;q=0.8")
            .send()
            .await
            .map_err(|_| ImageFetchErr::Failed)?;

        if !resp.status().is_success() {
            return Err(ImageFetchErr::Skip);
        }
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !content_type.to_lowercase().starts_with("image/") {
            return Err(ImageFetchErr::Skip);
        }
        if let Some(cl) = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok())
        {
            if cl > MAX_IMAGE_BYTES {
                return Err(ImageFetchErr::TooLarge);
            }
        }
        let buffer = resp.bytes().await.map_err(|_| ImageFetchErr::Failed)?;
        if buffer.is_empty() || buffer.len() > MAX_IMAGE_BYTES {
            return Err(ImageFetchErr::Skip);
        }
        Ok((content_type, buffer))
    };

    match tokio::time::timeout(Duration::from_millis(IMAGE_FETCH_TIMEOUT_MS), fut).await {
        Ok(inner) => inner,
        Err(_) => Err(ImageFetchErr::Failed),
    }
}

fn binary_image_response(status: StatusCode, content_type: &str, body: Vec<u8>, base_name: &str, ext: &str) -> Response {
    let mut resp = (status, body).into_response();
    let headers = resp.headers_mut();
    if let Ok(v) = axum::http::HeaderValue::from_str(content_type) {
        headers.insert(axum::http::header::CONTENT_TYPE, v);
    }
    if let Ok(v) = axum::http::HeaderValue::from_str(&format!("attachment; filename=\"{base_name}.{ext}\"")) {
        headers.insert(axum::http::header::CONTENT_DISPOSITION, v);
    }
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, max-age=300"),
    );
    headers.insert(
        axum::http::header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    resp
}

fn json_error(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({"ok": false, "error": error}))).into_response()
}

/// Port resolve leksikal ala Node path.resolve untuk path confinement /images/*.
fn resolve_local_image_path(base: &std::path::Path, relative_name: &str) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let rel = std::path::Path::new(relative_name);
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    if rel.is_absolute() {
        parts.push(std::ffi::OsString::from("/"));
    } else {
        for c in base.components() {
            parts.push(c.as_os_str().to_os_string());
        }
    }
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                // pop leksikal; tak bisa melewati root (paritas path.resolve)
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            Component::RootDir => {
                parts.clear();
                parts.push(std::ffi::OsString::from("/"));
            }
            c => parts.push(c.as_os_str().to_os_string()),
        }
    }
    let mut out = PathBuf::new();
    for p in parts {
        if p == "/" {
            out.push("/");
        } else {
            out.push(p);
        }
    }
    out
}

/// GET /api/product-view/download-image?url=&filename=&format=
pub async fn handle_download_image(
    app: Arc<AppState>,
    url: &str,
    filename: Option<&str>,
    format: &str,
) -> Result<Response, ApiError> {
    let raw_url = url.trim();
    let base_name = sanitize_base_filename(filename);
    let format_param = if format == "png" { "png" } else { "jpeg" };

    if raw_url.is_empty() {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            "Parameter URL gambar wajib diisi.",
        ));
    }

    // Handle curated local /images/* files safely with path confinement
    if raw_url.starts_with("/images/") {
        let relative_name = &raw_url["/images/".len()..];
        let base = app.config.public_images_dir();
        let resolved_path = resolve_local_image_path(&base, relative_name);
        if resolved_path == base || !resolved_path.starts_with(&base) {
            return Ok(json_error(StatusCode::BAD_REQUEST, "Path gambar tidak valid."));
        }

        match std::fs::read(&resolved_path) {
            Ok(file_buf) => {
                let is_png = resolved_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("png"))
                    .unwrap_or(false);
                let ext = if is_png { "png" } else { "jpg" };
                let content_type = if is_png { "image/png" } else { "image/jpeg" };
                return Ok(binary_image_response(
                    StatusCode::OK,
                    content_type,
                    file_buf,
                    &base_name,
                    ext,
                ));
            }
            Err(_) => {
                return Ok(json_error(
                    StatusCode::NOT_FOUND,
                    "File gambar tidak ditemukan.",
                ));
            }
        }
    }

    if !is_allowed_image_url(raw_url) {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            "Domain gambar tidak diizinkan untuk diunduh.",
        ));
    }

    let upgraded_url = upgrade_to_original_image_url(raw_url, format_param);
    let candidate_urls: Vec<String> = if upgraded_url != raw_url {
        vec![upgraded_url, raw_url.to_string()]
    } else {
        vec![raw_url.to_string()]
    };

    for target_url in &candidate_urls {
        match fetch_image_candidate(target_url).await {
            Ok((content_type, buffer)) => {
                let ext = ext_from_content_type(&content_type);
                return Ok(binary_image_response(
                    StatusCode::OK,
                    &content_type,
                    buffer.to_vec(),
                    &base_name,
                    ext,
                ));
            }
            Err(ImageFetchErr::Disallowed) => {
                return Ok(json_error(
                    StatusCode::BAD_REQUEST,
                    "URL gambar tidak diizinkan.",
                ));
            }
            Err(ImageFetchErr::TooLarge) => {
                return Ok(json_error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Ukuran gambar melebihi batas maksimum.",
                ));
            }
            Err(_) => {
                // coba kandidat berikutnya
            }
        }
    }

    Ok(json_error(
        StatusCode::BAD_GATEWAY,
        "Gagal mengunduh gambar original dari CDN marketplace.",
    ))
}

// ---------------------------------------------------------------------------
// Unit tests (port lib/product-view-service.test.ts + product-view-live.test.ts)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FIXTURE: &str = include_str!("../../tests/fixtures/pdp-real-sample.html");

    #[test]
    fn registrable_domain_variants() {
        assert_eq!(
            registrable_domain("https://shop-id.tokopedia.com/pdp/1738843871477400700"),
            Some("tokopedia.com".into())
        );
        assert_eq!(
            registrable_domain("https://www.tiktok.com/@shop/product/123"),
            Some("tiktok.com".into())
        );
        assert_eq!(
            registrable_domain("https://tokopedia.link/abc"),
            Some("tokopedia.link".into())
        );
        // Host IP bukan registrable domain.
        assert_eq!(registrable_domain("http://127.0.0.1:3000/x"), None);
        assert_eq!(registrable_domain("bukan-url"), None);
    }

    #[test]
    fn challenge_cookie_cache_roundtrip() {
        let url = "https://shop-id.cookie-roundtrip.test/pdp/123";
        invalidate_challenge_cookies(url);
        assert_eq!(challenge_cookie_header(url), None);

        // Cookie playwright shape: expires detik; -1 = session.
        let cookies = json!([
            { "name": "ssr_p", "value": "abc123", "domain": ".cookie-roundtrip.test", "expires": -1.0 },
            { "name": "kosong", "value": "", "expires": -1.0 },
            { "name": "valid_saja_sampai_30_menit", "value": "v2", "expires": (now_ms() as f64 / 1000.0) + 3600.0 }
        ]);
        remember_challenge_cookies(url, &cookies);
        let header = challenge_cookie_header(url).expect("header harus ada");
        assert!(header.contains("ssr_p=abc123"));
        assert!(header.contains("valid_saja_sampai_30_menit=v2"));
        assert!(!header.contains("kosong"));
        // TTL dipatok maksimum 30 menit meski cookie asli satu jam.
        assert!(header.contains("ssr_p"));

        invalidate_challenge_cookies(url);
        assert_eq!(challenge_cookie_header(url), None);
    }

    #[test]
    fn challenge_cookie_expiry_filtered() {
        let url = "https://shop-id.cookie-expiry.test/pdp/123";
        invalidate_challenge_cookies(url);
        let cookies = json!([
            { "name": "hidup", "value": "yes", "expires": -1.0 },
            { "name": "mati", "value": "no", "expires": (now_ms() as f64 / 1000.0) - 10.0 }
        ]);
        remember_challenge_cookies(url, &cookies);
        let header = challenge_cookie_header(url).expect("header harus ada");
        assert!(header.contains("hidup=yes"));
        assert!(!header.contains("mati"));
        invalidate_challenge_cookies(url);
    }

    #[test]
    fn challenge_cookie_isolated_per_marketplace() {
        let toko = "https://shop-id.cookie-iso-a.test/pdp/1";
        let tiktok = "https://shop.tiktok.cookie-iso-b.test/view/item?item_id=1";
        remember_challenge_cookies(
            toko,
            &json!([{ "name": "toko_c", "value": "1", "expires": -1.0 }]),
        );
        remember_challenge_cookies(
            tiktok,
            &json!([{ "name": "tiktok_c", "value": "2", "expires": -1.0 }]),
        );
        let h_toko = challenge_cookie_header(toko).unwrap();
        let h_tiktok = challenge_cookie_header(tiktok).unwrap();
        assert!(h_toko.contains("toko_c=1"));
        assert!(!h_toko.contains("tiktok_c"));
        assert!(h_tiktok.contains("tiktok_c=2"));
        assert!(!h_tiktok.contains("toko_c"));
        invalidate_challenge_cookies(toko);
        invalidate_challenge_cookies(tiktok);
        assert_eq!(challenge_cookie_header(toko), None);
        assert_eq!(challenge_cookie_header(tiktok), None);
    }

    #[test]
    fn parse_product_input_variants() {
        // ID langsung (19 digit, string)
        let id_res = parse_product_input("  1738327764336346660  ");
        assert_eq!(id_res.kind, ParsedKind::Id);
        assert_eq!(id_res.product_id.as_deref(), Some("1738327764336346660"));

        // Share text dengan URL semantic Tokopedia Shop
        let share_res = parse_product_input(
            "Promo hari ini! Cek https://shop-id.tokopedia.com/pdp/product/1730809384388953990?source=share buruan!",
        );
        assert_eq!(share_res.kind, ParsedKind::Url);
        assert_eq!(share_res.product_id.as_deref(), Some("1730809384388953990"));

        // URL /pdp/<id> — kasus bug yang dilaporkan user
        let pdp_res = parse_product_input("https://shop-id.tokopedia.com/pdp/1738843871477400700");
        assert_eq!(pdp_res.kind, ParsedKind::Url);
        assert_eq!(pdp_res.product_id.as_deref(), Some("1738843871477400700"));
        assert_eq!(
            pdp_res.extracted_url.as_deref(),
            Some("https://shop-id.tokopedia.com/pdp/1738843871477400700")
        );

        // /pdp/<slug>/<id>
        let slug_res = parse_product_input(
            "https://shop-id.tokopedia.com/pdp/implora-micellar-water/1738843871477400700",
        );
        assert_eq!(slug_res.kind, ParsedKind::Url);
        assert_eq!(slug_res.product_id.as_deref(), Some("1738843871477400700"));

        // Query param extraction
        let qp_res = parse_product_input(
            "https://shop.tiktok.com/view/item?item_id=1738327764336346660&region=ID",
        );
        assert_eq!(qp_res.kind, ParsedKind::Url);
        assert_eq!(qp_res.product_id.as_deref(), Some("1738327764336346660"));

        // TikTok shop URL /view/product/<id> dan /product/<id>
        let tt1 = parse_product_input("https://shop.tiktok.com/view/product/1738327764336346660");
        assert_eq!(tt1.product_id.as_deref(), Some("1738327764336346660"));
        let tt2 = parse_product_input("https://shop.tiktok.com/product/1738327764336346660");
        assert_eq!(tt2.product_id.as_deref(), Some("1738327764336346660"));

        // Shortlink detection
        let short_res = parse_product_input("https://vt.tiktok.com/ZSY123abc/");
        assert_eq!(short_res.kind, ParsedKind::Shortlink);
        assert_eq!(
            short_res.extracted_url.as_deref(),
            Some("https://vt.tiktok.com/ZSY123abc/")
        );

        // SSRF / non-marketplace URL blocked
        let blocked_local = parse_product_input("http://127.0.0.1:8080/pdp/1738327764336346660");
        assert_eq!(blocked_local.kind, ParsedKind::Invalid);
        let blocked_external =
            parse_product_input("https://evil.example.com/view/product/1738327764336346660");
        assert_eq!(blocked_external.kind, ParsedKind::Invalid);
        assert_eq!(
            blocked_external.error,
            Some("Domain URL tidak didukung. Gunakan tautan TikTok Shop atau Tokopedia Shop yang valid.")
        );

        // Input sampah
        let garbage = parse_product_input("halo halo bandung");
        assert_eq!(garbage.kind, ParsedKind::Invalid);
        assert_eq!(
            garbage.error,
            Some("Product ID atau URL produk tidak valid. Contoh ID: 1738327764336346660 atau URL shop-id.tokopedia.com.")
        );
        let empty = parse_product_input("   ");
        assert_eq!(empty.kind, ParsedKind::Invalid);
        assert_eq!(
            empty.error,
            Some("Masukkan Product ID atau URL produk TikTok Shop / Tokopedia Shop.")
        );

        // ID tertanam dalam teks non-URL
        let embedded = parse_product_input("Order ID: 1738327764336346660 thanks");
        assert_eq!(embedded.kind, ParsedKind::Id);
        assert_eq!(embedded.product_id.as_deref(), Some("1738327764336346660"));
    }

    #[test]
    fn extract_product_id_from_url_patterns() {
        assert_eq!(
            extract_product_id_from_url("https://shop-id.tokopedia.com/pdp/1738843871477400700"),
            Some("1738843871477400700".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://shop-id.tokopedia.com/pdp/product/1738843871477400700"),
            Some("1738843871477400700".into())
        );
        assert_eq!(
            extract_product_id_from_url(
                "https://shop-id.tokopedia.com/pdp/nama-produk/1738843871477400700?trkid=x"
            ),
            Some("1738843871477400700".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://shop.tiktok.com/view/product/1738327764336346660"),
            Some("1738327764336346660".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://www.tiktok.com/shop/product/1738327764336346660"),
            Some("1738327764336346660".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://tokopedia.com/p/1738327764336346660"),
            Some("1738327764336346660".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://shop.tiktok.com/view/item?item_id=1738327764336346660"),
            Some("1738327764336346660".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://shop.tiktok.com/view/item?pdp_id=1738327764336346660"),
            Some("1738327764336346660".into())
        );
        assert_eq!(
            extract_product_id_from_url("https://shop-id.tokopedia.com/now/"),
            None
        );
    }

    #[test]
    fn build_candidate_urls_order() {
        let urls = build_candidate_urls(
            Some("1738327764336346660"),
            Some("https://www.tiktok.com/@shop/product/1738327764336346660"),
        );
        assert_eq!(
            urls,
            vec![
                "https://shop-id.tokopedia.com/pdp/product/1738327764336346660".to_string(),
                "https://shop-id.tokopedia.com/pdp/1738327764336346660".to_string(),
                "https://shop.tiktok.com/view/product/1738327764336346660".to_string(),
                "https://www.tiktok.com/@shop/product/1738327764336346660".to_string(),
            ]
        );

        // URL asli yang sama dengan kandidat → dedup
        let dedup = build_candidate_urls(
            Some("1738327764336346660"),
            Some("https://shop-id.tokopedia.com/pdp/1738327764336346660"),
        );
        assert_eq!(dedup.len(), 3);
    }

    #[test]
    fn challenge_detection() {
        let ssr_stub = r#"<!doctype html>
<html>
  <head>
    <meta name="robots" content="noindex, nofollow">
    <meta name="ssr-challenge-config" content="eyJ2ZXJzaW9uIjoxfQ">
    <script charset="utf-8" src="https://sf16-website-login.neutral.ttwstatic.com/obj/tiktok_web_login_static/oec/unisec/ssr/1.0.0.10/sg/index.js"></script>
  </head>
  <body></body>
</html>"#;
        assert!(is_marketplace_challenge_html(ssr_stub));
        assert!(is_marketplace_challenge_html(""));
        assert!(is_marketplace_challenge_html(
            "<html><head><title>Security Check</title></head></html>"
        ));
        assert!(is_marketplace_challenge_html(
            "<html><head><title>Access Denied</title></head></html>"
        ));
        assert!(is_marketplace_challenge_html(
            "<html><body>captcha-verify widget</body></html>"
        ));
        assert!(!is_marketplace_challenge_html(FIXTURE));
    }

    #[test]
    fn not_found_detection() {
        assert!(is_product_not_found_html("", 404));
        assert!(is_product_not_found_html("<html>Produk tidak ditemukan</html>", 200));
        assert!(is_product_not_found_html("<html>Product Not Found</html>", 200));
        // mengandung product_info valid → bukan not-found
        assert!(!is_product_not_found_html(
            "<html>produk tidak ditemukan \"product_info\":{}</html>",
            200
        ));
        assert!(!is_product_not_found_html(FIXTURE, 200));
    }

    #[test]
    fn image_url_rules() {
        assert!(is_allowed_image_url("/images/product_sunscreen_spf50.jpg"));
        assert!(is_allowed_image_url(
            "https://p16-oec-sg.ibyteimg.com/tos-alisg/main.webp"
        ));
        assert!(is_allowed_image_url("https://p16-sign-sg.tiktokcdn.com/a.jpg"));
        assert!(is_allowed_image_url("https://img.example.com/a.jpg") == false);
        assert!(is_allowed_image_url("http://p16-oec-sg.ibyteimg.com/a.jpg") == false);
        assert!(is_allowed_image_url("") == false);

        let upgraded =
            upgrade_to_original_image_url("https://p16-oec-sg.ibyteimg.com/tos-alisg-i-x-sg/55aeef0adcf74753a59d456dcb764382~tplv-aphluv4xwc-resize-webp:800:800.webp?dr=15582&t=555f072d", "jpeg");
        assert!(upgraded.contains("~tplv-aphluv4xwc-origin-jpeg.jpeg"));
        assert!(!upgraded.contains("resize-webp:800:800"));
        assert!(upgraded.ends_with("&t=555f072d") || upgraded.ends_with("t=555f072d"));

        let png = upgrade_to_original_image_url(
            "https://p16-oec-sg.ibyteimg.com/a~tplv-abc-resize-webp:100:100.webp",
            "png",
        );
        assert!(png.contains("~tplv-abc-origin-png.png"));

        let local = "/images/product_sunscreen_spf50.jpg";
        assert_eq!(upgrade_to_original_image_url(local, "jpeg"), local);
    }

    #[test]
    fn loader_data_extraction_synthetic() {
        let mock_router_json = json!({
            "loaderData": {
                "pdp/(product_name_slug$)/(product_id)/page": {
                    "page_config": {
                        "components_map": [
                            {
                                "component_type": "product_info",
                                "component_data": {
                                    "product_info": {
                                        "product_id": "1730809384388953990",
                                        "title": "Seamless Bra Push Up",
                                        "sold_count": "12450",
                                        "price": {
                                            "real_price": "Rp37.975",
                                            "original_price": "Rp118.674",
                                            "discount": "Save up to 68%",
                                            "currency": "IDR",
                                            "currency_symbol": "Rp",
                                        },
                                        "images": [
                                            {
                                                "url_list": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/main.webp"],
                                                "thumb_url_list": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/thumb.webp"],
                                            }
                                        ],
                                        "sale_props": [
                                            {
                                                "prop_id": "100000",
                                                "prop_name": "Warna",
                                                "has_image": true,
                                                "sale_prop_values": [
                                                    {
                                                        "prop_value_id": "v_black",
                                                        "prop_value": "BLACK",
                                                        "image": {
                                                            "url_list": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/black.webp"],
                                                            "thumb_url_list": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/black_t.webp"],
                                                        },
                                                    },
                                                    {
                                                        "prop_value_id": "v_pink",
                                                        "prop_value": "PINK",
                                                        "image": {
                                                            "url_list": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/pink.webp"],
                                                            "thumb_url_list": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/pink_t.webp"],
                                                        },
                                                    }
                                                ],
                                            },
                                            {
                                                "prop_id": "100007",
                                                "prop_name": "Ukuran",
                                                "has_image": false,
                                                "sale_prop_values": [
                                                    {"prop_value_id": "s_34", "prop_value": "34/75B"},
                                                    {"prop_value_id": "s_36", "prop_value": "36/80B"},
                                                ],
                                            }
                                        ],
                                        "skus": [
                                            {
                                                "sku_id": "sku_1",
                                                "status": 1,
                                                "stock": 100,
                                                "sale_prop_value_ids": "v_black_s_34",
                                                "sku_sale_props": [
                                                    {"prop_id": "100000", "prop_name": "Warna", "prop_value_id": "v_black", "prop_value": "BLACK"},
                                                    {"prop_id": "100007", "prop_name": "Ukuran", "prop_value_id": "s_34", "prop_value": "34/75B"},
                                                ],
                                                "price": {"sale_price_format": "37.975", "origin_price_format": "118.674", "discount_format": "68%", "currency_symbol": "Rp", "currency_name": "IDR"},
                                            },
                                            {
                                                "sku_id": "sku_2",
                                                "status": 1,
                                                "stock": 250,
                                                "sale_prop_value_ids": "v_pink_s_36",
                                                "sku_sale_props": [
                                                    {"prop_id": "100000", "prop_name": "Warna", "prop_value_id": "v_pink", "prop_value": "PINK"},
                                                    {"prop_id": "100007", "prop_name": "Ukuran", "prop_value_id": "s_36", "prop_value": "36/80B"},
                                                ],
                                                "price": {"sale_price_format": "42.000", "origin_price_format": "118.674", "discount_format": "65%", "currency_symbol": "Rp", "currency_name": "IDR"},
                                            }
                                        ],
                                        "specifications": [{"name": "Bahan", "value": "Nilon Spandeks"}],
                                        "desc_blocks": [{"type": "text", "text": "Nyaman dipakai harian"}],
                                    },
                                    "categories": [{"category_name": "Pakaian Dalam"}],
                                    "shop_info": {"shop_name": "Celyne Shop", "shop_rating": "4.8"},
                                    "review_info": {"total_reviews": "32742", "review_ratings": {"overall_score": 4.8}},
                                },
                            }
                        ],
                    },
                },
            },
        });

        let html = format!(
            r#"<!doctype html><html><head><title>Seamless Bra</title></head><body><script type="application/json" id="__MODERN_ROUTER_DATA__">{}</script></body></html>"#,
            mock_router_json
        );

        let extracted = extract_product_view_from_html(
            &html,
            "1730809384388953990",
            "https://shop-id.tokopedia.com/pdp/product/1730809384388953990",
        )
        .expect("harus mengekstrak loaderData");

        assert_eq!(
            jsonutil::get_str(&extracted, "extractionSource"),
            Some("loaderData")
        );
        assert_eq!(
            jsonutil::get_str(&extracted, "productId"),
            Some("1730809384388953990")
        );
        assert_eq!(jsonutil::get_f64(&extracted, "totalStock"), Some(350.0));
        assert_eq!(jsonutil::get_f64(&extracted, "soldCount"), Some(12450.0));
        assert_eq!(jsonutil::get_f64(&extracted, "rating"), Some(4.8));
        assert_eq!(jsonutil::get_f64(&extracted, "reviewCount"), Some(32742.0));
        let seller = extracted.get("seller").unwrap();
        assert_eq!(jsonutil::get_str(seller, "name"), Some("Celyne Shop"));

        let skus = extracted.get("skus").unwrap();
        let selected = json!({"100000": "v_pink", "100007": "s_36"});
        let sku2 = find_matching_sku(skus, &selected).expect("sku_2 harus cocok");
        assert_eq!(jsonutil::get_str(&sku2, "skuId"), Some("sku_2"));
        let price2 = sku2.get("price").unwrap();
        assert_eq!(jsonutil::get_str(price2, "realPrice"), Some("Rp42.000"));
        assert_eq!(jsonutil::get_f64(&sku2, "stock"), Some(250.0));

        let sale_props = extracted.get("saleProps").unwrap();
        let variant_img =
            get_selected_variant_image(sale_props, &json!({"100000": "v_pink"})).expect("gambar varian");
        assert_eq!(
            variant_img,
            "https://p16-oec-sg.ibyteimg.com/tos-alisg/pink.webp"
        );
    }

    #[test]
    fn challenge_page_yields_no_data_and_json_ld_fallback_works() {
        let waf_html = "<html><head><title>Security Check</title></head><body>captcha-verify</body></html>";
        assert!(extract_product_view_from_html(
            waf_html,
            "1738327764336346660",
            "https://shop-id.tokopedia.com/pdp/product/1738327764336346660"
        )
        .is_none());

        let json_ld = json!({
            "@context": "https://schema.org/",
            "@type": "ProductGroup",
            "productGroupID": "1738327764336346660",
            "name": "NIACELL+ 10% Niacinamide",
            "description": "Serum wajah",
            "image": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/niacell.webp"],
            "offers": {"@type": "Offer", "priceCurrency": "IDR", "price": 49340},
        });
        let json_ld_html = format!(
            r#"<html><head><title>Test Product</title><script type="application/ld+json">{}</script></head><body></body></html>"#,
            json_ld
        );
        let fallback = extract_product_view_from_html(
            &json_ld_html,
            "1738327764336346660",
            "https://shop-id.tokopedia.com/pdp/product/1738327764336346660",
        )
        .expect("json_ld fallback");
        assert_eq!(
            jsonutil::get_str(&fallback, "extractionSource"),
            Some("json_ld")
        );
        assert_eq!(
            jsonutil::get_str(&fallback, "title"),
            Some("NIACELL+ 10% Niacinamide")
        );
        assert!(fallback.get("soldCount").unwrap().is_null());
        assert!(fallback.get("totalStock").unwrap().is_null());
        assert!(fallback.get("rating").unwrap().is_null());
        assert_eq!(
            jsonutil::get_str(fallback.get("price").unwrap(), "realPrice"),
            Some("Rp49.340")
        );
    }

    #[test]
    fn opengraph_fallback() {
        let html = r#"<html><head><title>Tokopedia</title>
            <meta property="og:title" content="Sepatu Sneakers Keren">
            <meta property="og:description" content="Deskripsi produk sneakers">
            <meta property="og:image" content="https://images.tokopedia.net/img/a.jpg">
        </head><body></body></html>"#;
        let data = extract_product_view_from_html(
            html,
            "1738327764336346660",
            "https://www.tokopedia.com/product/1738327764336346660",
        )
        .expect("og fallback");
        assert_eq!(
            jsonutil::get_str(&data, "extractionSource"),
            Some("opengraph")
        );
        assert_eq!(jsonutil::get_str(&data, "title"), Some("Sepatu Sneakers Keren"));
        assert_eq!(
            jsonutil::get_str(&data, "descriptionText"),
            Some("Deskripsi produk sneakers")
        );
        assert_eq!(data.get("images").unwrap().as_array().unwrap().len(), 1);

        // title diblokir (nama marketplace saja) → null
        let blocked = r#"<html><head><title>Tokopedia</title></head><body></body></html>"#;
        assert!(extract_product_view_from_html(blocked, "1", "https://tokopedia.com").is_none());
    }

    #[test]
    fn real_fixture_extraction() {
        // Stub challenge tidak boleh menghasilkan data produk
        assert!(extract_product_view_from_html(
            r#"<html><head><meta name="ssr-challenge-config" content="x"></head><body></body></html>"#,
            "1738843871477400700",
            "https://shop-id.tokopedia.com/pdp/1738843871477400700"
        )
        .is_none());

        let data = extract_product_view_from_html(
            FIXTURE,
            "1738843871477400700",
            "https://shop-id.tokopedia.com/pdp/1738843871477400700",
        )
        .expect("halaman nyata harus menghasilkan data produk");
        assert_eq!(
            jsonutil::get_str(&data, "extractionSource"),
            Some("loaderData")
        );
        assert_eq!(jsonutil::get_str(&data, "platform"), Some("tokopedia_shop"));
        let title = jsonutil::get_str(&data, "title").unwrap();
        assert!(title.contains("Micellar Water"), "judul tak terduga: {title}");
        assert_eq!(
            jsonutil::get_str(&data, "productId"),
            Some("1738843871477400700")
        );

        let price = data.get("price").unwrap();
        let real = jsonutil::get_str(price, "realPrice").unwrap();
        assert!(
            real.starts_with("Rp") && real[2..].chars().all(|c| c.is_ascii_digit() || c == '.'),
            "realPrice tak terduga: {real}"
        );
        if let Some(orig) = jsonutil::get_str(price, "originalPrice") {
            assert!(orig.starts_with("Rp"));
        }

        let sold = jsonutil::get_f64(&data, "soldCount").unwrap();
        assert!(sold >= 0.0 && sold.fract() == 0.0);
        if let Some(r) = jsonutil::get_f64(&data, "rating") {
            assert!((0.0..=5.0).contains(&r));
        }
        assert!(jsonutil::get_array(&data, "images").unwrap().len() >= 1);
        assert!(jsonutil::get_array(&data, "thumbnails").unwrap().len() >= 1);
        let seller = data.get("seller").unwrap();
        assert!(!jsonutil::get_str(seller, "name").unwrap().is_empty());
        assert!(jsonutil::get_array(&data, "categories").unwrap().len() >= 2);
        assert!(jsonutil::get_array(&data, "skus").unwrap().len() >= 1);
        assert!(jsonutil::get_array(&data, "reviews").unwrap().len() >= 1);
        assert!(jsonutil::get_array(&data, "specifications").unwrap().len() >= 1);
        let logistic = data.get("logistic").unwrap();
        assert!(jsonutil::get_str(logistic, "deliveryName").is_some());
        assert!(data.get("video").is_none());
    }

    #[test]
    fn private_ip_checks() {
        let v4 = |s: &str| IpAddr::V4(s.parse().unwrap());
        let v6 = |s: &str| IpAddr::V6(s.parse().unwrap());
        assert!(is_private_or_blocked_ip(&v4("127.0.0.1")));
        assert!(is_private_or_blocked_ip(&v4("10.1.2.3")));
        assert!(is_private_or_blocked_ip(&v4("192.168.1.5")));
        assert!(is_private_or_blocked_ip(&v4("172.16.0.1")));
        assert!(is_private_or_blocked_ip(&v4("172.31.255.255")));
        assert!(is_private_or_blocked_ip(&v4("169.254.10.1")));
        assert!(is_private_or_blocked_ip(&v4("100.64.0.1")));
        assert!(is_private_or_blocked_ip(&v4("0.1.2.3")));
        assert!(is_private_or_blocked_ip(&v4("224.0.0.1")));
        assert!(!is_private_or_blocked_ip(&v4("8.8.8.8")));
        assert!(!is_private_or_blocked_ip(&v4("172.32.0.1")));
        assert!(!is_private_or_blocked_ip(&v4("100.128.0.1")));
        assert!(is_private_or_blocked_ip(&v6("::1")));
        assert!(is_private_or_blocked_ip(&v6("::")));
        assert!(is_private_or_blocked_ip(&v6("fe80::1")));
        assert!(is_private_or_blocked_ip(&v6("fc00::1")));
        assert!(is_private_or_blocked_ip(&v6("fd12::1")));
        assert!(is_private_or_blocked_ip(&v6("::ffff:127.0.0.1")));
        assert!(is_private_or_blocked_ip(&v6("::ffff:192.168.1.1")));
        assert!(!is_private_or_blocked_ip(&v6("2606:4700::1111")));
    }

    #[test]
    fn id_id_number_formatting() {
        assert_eq!(format_id_id(17664.0), "17.664");
        assert_eq!(format_id_id(49340.0), "49.340");
        assert_eq!(format_id_id(0.0), "0");
        assert_eq!(format_id_id(999.0), "999");
        assert_eq!(format_id_id(1000000.0), "1.000.000");
        assert_eq!(format_id_id(1234567.5), "1.234.567,5");
        assert_eq!(format_id_id(-2500.0), "-2.500");
    }

    #[tokio::test]
    async fn store_roundtrip_save_and_fallback() {
        static ENV_LOCK: Lazy<std::sync::Mutex<()>> = Lazy::new(|| std::sync::Mutex::new(()));
        let _guard = ENV_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("KATALIS_STORE_PATH", tmp.path().join("store.json"));
        let config = crate::config::Config::load();
        let app = Arc::new(AppState::new(config));

        let data = extract_product_view_from_html(
            FIXTURE,
            "1738843871477400700",
            "https://shop-id.tokopedia.com/pdp/1738843871477400700",
        )
        .unwrap();

        assert!(save_product_view_entry_from_live(&app, &data));

        let state = store::load_store(&app).unwrap();
        let entry = get_product_view_entry(&state, "1738843871477400700").unwrap();
        let campaign = entry.get("campaign").unwrap();
        let expected_harga =
            parse_price_text_to_idr(jsonutil::get_str(data.get("price").unwrap(), "realPrice"));
        assert_eq!(jsonutil::get_i64(campaign, "harga_idr"), Some(expected_harga));
        assert_eq!(
            jsonutil::get_i64(campaign, "total_sales"),
            jsonutil::get_f64(&data, "soldCount").map(|f| f as i64)
        );
        assert!(!jsonutil::get_str(campaign, "kategori").unwrap().is_empty());
        assert_eq!(
            jsonutil::get_str(campaign, "tren"),
            Some("live")
        );
        assert_eq!(
            jsonutil::get_str(campaign, "tingkat_keyakinan"),
            Some("data-live")
        );
        let custom = entry.get("customProductView").unwrap();
        let custom_title = jsonutil::get_str(custom, "title").unwrap();
        assert!(custom_title.contains("Micellar Water"));
        assert!(custom.get("productId").is_none());
        assert!(custom.get("fetchedAt").is_none());
        let extra = entry.get("extra").unwrap();
        assert_eq!(
            jsonutil::get_str(extra, "extractionSource"),
            Some("loaderData")
        );
        assert!(jsonutil::get_str(extra, "fetchedAtLive").is_some());
        assert!(jsonutil::get_str(entry, "updatedAt").is_some());

        // fallback tetap bisa dibangun
        let fallback = build_fallback_product_view_data(entry, &state);
        let f_title = jsonutil::get_str(&fallback, "title").unwrap();
        assert!(f_title.contains("Micellar Water"));
        assert_eq!(
            jsonutil::get_str(fallback.get("price").unwrap(), "realPrice"),
            Some(format!("Rp{}", format_id_id(expected_harga as f64)).as_str())
        );
        assert_eq!(
            jsonutil::get_f64(&fallback, "soldCount"),
            jsonutil::get_f64(&data, "soldCount")
        );
        assert!(jsonutil::get_array(&fallback, "images").unwrap().len() >= 1);
        assert_eq!(
            jsonutil::get_str(&fallback, "canonicalUrl"),
            Some("https://shop-id.tiktok.com/view/product/1738843871477400700")
        );
        assert_eq!(
            jsonutil::get_str(&fallback, "extractionSource"),
            Some("loaderData")
        );

        // sync log tercatat
        let logs = state.get("syncLogs").unwrap().as_array().unwrap();
        assert!(logs.iter().any(|l| {
            jsonutil::get_str(l, "section") == Some("product-view")
                && jsonutil::get_str(l, "summary")
                    .map(|s| s.starts_with("Data live Product View tersimpan:"))
                    .unwrap_or(false)
        }));

        // entry kedua tanpa harga (harga_idr dari live > 0 dipertahankan bila
        // fetch baru tanpa harga tidak menimpa)
        let state2 = store::load_store(&app).unwrap();
        let entry2 = get_product_view_entry(&state2, "1738843871477400700").unwrap();
        assert_eq!(
            jsonutil::get_i64(entry2.get("campaign").unwrap(), "harga_idr"),
            Some(expected_harga)
        );
        std::env::remove_var("KATALIS_STORE_PATH");
    }

    #[tokio::test]
    async fn handler_invalid_inputs() {
        static ENV_LOCK: Lazy<std::sync::Mutex<()>> = Lazy::new(|| std::sync::Mutex::new(()));
        let _guard = ENV_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("KATALIS_STORE_PATH", tmp.path().join("store.json"));
        let config = crate::config::Config::load();
        let app = Arc::new(AppState::new(config));
        let session = SessionUser {
            id: "admin".into(),
            role: "admin".into(),
            name: "Administrator".into(),
            identifier: "Admin Secret Key".into(),
            expires_at: None,
            remaining_days: None,
        };

        // query kosong
        let resp = handle_product_view(app.clone(), &session, &json!({}))
            .await
            .unwrap_err();
        assert_eq!(resp.status, StatusCode::BAD_REQUEST);
        assert_eq!(resp.body.get("code").unwrap(), "INVALID_INPUT");
        assert_eq!(
            resp.body.get("error").unwrap(),
            "Masukkan Product ID atau URL produk TikTok Shop."
        );

        // query bukan string
        let resp = handle_product_view(app.clone(), &session, &json!({"query": 123}))
            .await
            .unwrap_err();
        assert_eq!(resp.status, StatusCode::BAD_REQUEST);

        // query terlalu panjang
        let long_q = "a".repeat(1300);
        let resp = handle_product_view(app.clone(), &session, &json!({"query": long_q}))
            .await
            .unwrap_err();
        assert_eq!(
            resp.body.get("error").unwrap(),
            "Input terlalu panjang."
        );

        // domain dilarang → DISALLOWED_DOMAIN (tanpa network)
        let resp = handle_product_view(
            app.clone(),
            &session,
            &json!({"query": "https://evil.example.com/view/product/1738327764336346660"}),
        )
        .await
        .unwrap_err();
        assert_eq!(resp.status, StatusCode::BAD_REQUEST);
        assert_eq!(resp.body.get("code").unwrap(), "DISALLOWED_DOMAIN");

        // input sampah → INVALID_INPUT
        let resp = handle_product_view(app.clone(), &session, &json!({"query": "halo halo bandung"}))
            .await
            .unwrap_err();
        assert_eq!(resp.body.get("code").unwrap(), "INVALID_INPUT");
        std::env::remove_var("KATALIS_STORE_PATH");
    }

    #[tokio::test]
    async fn handler_falls_back_to_stored_entry_when_live_fails() {
        static ENV_LOCK: Lazy<std::sync::Mutex<()>> = Lazy::new(|| std::sync::Mutex::new(()));
        let _guard = ENV_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("KATALIS_STORE_PATH", tmp.path().join("store.json"));
        let config = crate::config::Config::load();
        let app = Arc::new(AppState::new(config));
        let session = SessionUser {
            id: "admin".into(),
            role: "admin".into(),
            name: "Administrator".into(),
            identifier: "Admin Secret Key".into(),
            expires_at: None,
            remaining_days: None,
        };

        // Seed katalog dengan entry produk palsu (ID tidak ada di marketplace →
        // fetch live pasti gagal: 404/challenge/FETCH_FAILED → fallback).
        let fake_id = "9998777766665555444";
        let mut data = extract_product_view_from_html(
            FIXTURE,
            "1738843871477400700",
            "https://shop-id.tokopedia.com/pdp/1738843871477400700",
        )
        .unwrap();
        if let Some(o) = data.as_object_mut() {
            o.insert("productId".into(), json!(fake_id));
        }
        assert!(save_product_view_entry_from_live(&app, &data));

        let resp = handle_product_view(
            app.clone(),
            &session,
            &json!({"query": format!("https://shop-id.tokopedia.com/pdp/{fake_id}")}),
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.get("ok").unwrap(), &json!(true));
        let resp_data = body.get("data").unwrap();
        assert_eq!(jsonutil::get_str(resp_data, "productId"), Some(fake_id));
        let r_title = jsonutil::get_str(resp_data, "title").unwrap();
        assert!(r_title.contains("Micellar Water"), "title fallback: {r_title}");
        assert!(body.get("campaignInsight").unwrap().is_object());
        assert!(jsonutil::get_str(body.get("campaignInsight").unwrap(), "kategori").is_some());
        std::env::remove_var("KATALIS_STORE_PATH");
    }

    #[tokio::test]
    async fn download_image_contract() {
        static ENV_LOCK: Lazy<std::sync::Mutex<()>> = Lazy::new(|| std::sync::Mutex::new(()));
        let _guard = ENV_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("KATALIS_STORE_PATH", tmp.path().join("store.json"));
        let config = crate::config::Config::load();
        let app = Arc::new(AppState::new(config));

        // URL kosong
        let resp = handle_download_image(app.clone(), "", None, "jpeg").await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body.get("error").unwrap(),
            "Parameter URL gambar wajib diisi."
        );

        // path traversal ditolak
        let resp = handle_download_image(app.clone(), "/images/../../.signing-key", None, "jpeg")
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.get("error").unwrap(), "Path gambar tidak valid.");

        // file lokal tidak ada → 404
        let resp = handle_download_image(app.clone(), "/images/tidak-ada-xyz.jpg", None, "jpeg")
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.get("error").unwrap(), "File gambar tidak ditemukan.");

        // domain tidak diizinkan
        let resp = handle_download_image(app.clone(), "https://evil.example.com/a.jpg", None, "jpeg")
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body.get("error").unwrap(),
            "Domain gambar tidak diizinkan untuk diunduh."
        );

        // host CDN diizinkan tapi path tidak ada → semua kandidat gagal → 502
        let resp = handle_download_image(
            app.clone(),
            "https://p16-oec-sg.ibyteimg.com/tos-alisg/does-not-exist-xyz.jpg",
            None,
            "jpeg",
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body.get("error").unwrap(),
            "Gagal mengunduh gambar original dari CDN marketplace."
        );
        std::env::remove_var("KATALIS_STORE_PATH");
    }
}
