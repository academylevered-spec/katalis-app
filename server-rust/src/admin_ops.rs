//! [MILIK AGEN R4] Operasi admin: katalog (upsert/delete via validator Python),
//! CRUD kategori (+merge), request produk admin, sinkronisasi Python.
//! Port dari lib/server-store.ts (upsertCatalogItems, deleteCatalogItem,
//! createCategoryNode, updateCategoryNode, mergeCategoryNodes, deleteCategoryNode,
//! listAdminProductRequests, updateProductRequestStatus, fulfillProductRequestsForBatch,
//! getCatalogStateSnapshot) dan lib/python-sync.ts (validateWithPythonAsync,
//! isPythonSyncAvailable) + fallback lib/admin-schemas.ts (validateCatalogJsonFallback).

#![allow(dead_code)]

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::state::AppState;
use crate::store::{self, add_sync_log};
use crate::{jsonutil, taxonomy};

pub const REVIEW_CATEGORY_LABEL: &str = "Perlu Tinjau";
const MAX_CATEGORY_NAME_LENGTH: usize = 60;

#[derive(Debug, Default, Clone)]
pub struct ValidationResult {
    pub ok: bool,
    pub items: Vec<Value>,
    pub errors: Vec<String>,
    pub stats: Value,
    pub engine: String,
}

fn err_at(status: u16, message: &str) -> ApiError {
    ApiError::with_body(
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
        json!({ "ok": false, "error": message }),
    )
}

fn categories_array_mut(state: &mut Value) -> Option<&mut Vec<Value>> {
    state.get_mut("categories").and_then(|c| c.as_array_mut())
}

fn categories_array(state: &Value) -> Vec<Value> {
    state
        .get("categories")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default()
}

fn new_node_id(prefix: &str, bytes_len: usize) -> String {
    use rand::RngCore;
    let mut b = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut b);
    format!("{}_{}_{}", prefix, chrono::Utc::now().timestamp_millis(), hex::encode(b))
}

/// Truthiness ala JavaScript untuk Boolean(x) di TS.
fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Null | Value::Object(_) | Value::Array(_) => false,
    }
}

// ============================================================
// PYTHON SYNC — port lib/python-sync.ts
// ============================================================

/// Port isPythonSyncAvailable(): `python3 --version` harus exit 0 (timeout 2s).
pub fn is_python_sync_available(_app: &AppState) -> bool {
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let ok = std::process::Command::new("python3")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .stdin(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let _ = tx.send(ok);
    });
    rx.recv_timeout(std::time::Duration::from_millis(2000))
        .unwrap_or(false)
}

/// Path script validator: cwd/scripts/sync_validator.py; fallback parent cwd
/// (cargo test berjalan dari server-rust/, server berjalan dari root work/).
fn validator_script_path() -> std::path::PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let c1 = cwd.join("scripts").join("sync_validator.py");
    if c1.exists() {
        return c1;
    }
    if let Some(parent) = cwd.parent() {
        let c2 = parent.join("scripts").join("sync_validator.py");
        if c2.exists() {
            return c2;
        }
    }
    c1
}

fn is_live_enrich_allowed(requested: bool) -> bool {
    requested && std::env::var("KATALIS_LIVE_ENRICH").as_deref() == Ok("true")
}

/// Port validateWithPythonAsync() — panggil CLI python kontrak JSON:
/// `python3 scripts/sync_validator.py <section> [--enrich]` dengan JSON di stdin,
/// hasil JSON di stdout. Gagal apa pun (python tidak ada/crash/timeout/parse)
/// jatuh ke fallback validator TypeScript (port validateCatalogJsonFallback).
pub async fn validate_with_python(
    _app: &AppState,
    section: &str,
    raw_json: &str,
    enrich_requested: bool,
) -> Result<ValidationResult, ApiError> {
    if raw_json.len() > 2_000_000 {
        return Ok(ValidationResult {
            ok: false,
            items: vec![],
            errors: vec!["Ukuran input melebihi batas maksimal 2MB.".into()],
            stats: Value::Null,
            engine: "typescript".into(),
        });
    }

    let enrich = is_live_enrich_allowed(enrich_requested);
    let mut args = vec![validator_script_path().to_string_lossy().to_string(), section.to_string()];
    if enrich {
        args.push("--enrich".into());
    }

    // Jalankan python3 via tokio::process (stdout<=6MB, stdin=raw_json).
    let run = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        run_python(&args, raw_json),
    )
    .await;

    match run {
        Ok(Ok(stdout)) if stdout.len() <= 6 * 1024 * 1024 => {
            match serde_json::from_slice::<Value>(&stdout) {
                Ok(parsed) => {
                    let ok = parsed.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                    let items = parsed
                        .get("items")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let errors = parsed
                        .get("errors")
                        .and_then(|x| x.as_array())
                        .map(|a| {
                            a.iter()
                                .map(|e| e.as_str().unwrap_or_default().to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    let stats = parsed.get("stats").cloned().unwrap_or(Value::Null);
                    return Ok(ValidationResult {
                        ok,
                        items,
                        errors,
                        stats,
                        engine: "python".into(),
                    });
                }
                Err(_) => { /* parse gagal -> fallback */ }
            }
        }
        _ => { /* spawn gagal / timeout / exit != 0 / stdout terlalu besar -> fallback */ }
    }

    Ok(validate_catalog_json_fallback(section, raw_json))
}

async fn run_python(args: &[String], stdin_data: &str) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    let mut child = Command::new("python3")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_data.as_bytes()).await?;
        stdin.flush().await?;
        drop(stdin); // EOF
    }
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!(
            "python3 validator exit {}",
            out.status
        )));
    }
    Ok(out.stdout)
}

// ============================================================
// FALLBACK VALIDATOR (engine 'typescript') — port
// lib/admin-schemas.ts validateCatalogJsonFallback + helper
// lib/import-validator.ts untuk jalur JSON kanonik.
// ============================================================

/// Port quoteLargeJsonIntegers(): quote integer JSON >= 16 digit yang melebihi
/// Number.MAX_SAFE_INTEGER agar tidak kehilangan presisi.
fn quote_large_json_integers(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    let mut last_copied = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while i < len {
        let ch = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == b'"' {
            in_string = true;
            i += 1;
            continue;
        }
        if ch == b'-' || ch.is_ascii_digit() {
            let start = i;
            if ch == b'-' {
                i += 1;
            }
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let mut is_float = false;
            if i < len && bytes[i] == b'.' {
                is_float = true;
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                is_float = true;
                i += 1;
                if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let token = &raw[start..i.min(len)];
            // loop index: TS melakukan i-=1 lalu i+=1 pada akhir iterasi
            if !is_float && token.len() >= 16 {
                if let Ok(big) = token.parse::<i128>() {
                    if big > 9_007_199_254_740_991 || big < -9_007_199_254_740_991 {
                        out.push_str(&raw[last_copied..start]);
                        out.push('"');
                        out.push_str(token);
                        out.push('"');
                        last_copied = start + token.len();
                    }
                }
            }
            continue; // token sudah dilewati (padanan i-=1 + i+=1 TS)
        }
        i += 1;
    }
    if last_copied == 0 {
        return raw.to_string();
    }
    out.push_str(&raw[last_copied..]);
    out
}

const PARENT_INHERIT_SKIP: &[&str] = &[
    "videos",
    "items",
    "data",
    "rows",
    "products",
    "keywords",
    "results",
    "records",
    "list",
    "campaign",
    "gallery",
    "creators",
    "trend",
    "relatedKeywords",
    "related_keywords",
    "suggestedAngles",
    "suggested_angles",
    "historicalData",
    "customProductView",
];

const PV_INDICATOR_KEYS: &[&str] = &[
    "harga_idr",
    "komisi_idr",
    "analisis",
    "analysis",
    "tingkat_keyakinan",
    "confidence",
    "relevantContentIds",
    "relevant_content_ids",
    "relevan",
    "campaign",
    "customProductView",
];

fn is_product_view_record(obj: &Value) -> bool {
    PV_INDICATOR_KEYS
        .iter()
        .any(|k| obj.get(*k).map(|v| !v.is_null()).unwrap_or(false))
}

fn collect_scalar_parent_fields(obj: &Value) -> Value {
    let mut out = Map::new();
    if let Some(o) = obj.as_object() {
        for (k, v) in o {
            if PARENT_INHERIT_SKIP.contains(&k.as_str()) {
                continue;
            }
            if v.is_null() || v.is_object() || v.is_array() {
                continue;
            }
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn merge_objects(base: &Value, child: &Value) -> Value {
    let mut out = Map::new();
    if let Some(b) = base.as_object() {
        for (k, v) in b {
            out.insert(k.clone(), v.clone());
        }
    }
    if let Some(c) = child.as_object() {
        for (k, v) in c {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// Port flattenJsonPayloadToRecords() — array, wrapper object, parent+videos,
/// dan grouped dict menjadi record datar; record product-view tetap utuh.
fn flatten_json_records(payload: &Value, section: &str, depth: usize) -> Vec<Value> {
    if depth > 4 || payload.is_null() {
        return vec![];
    }

    if let Some(arr) = payload.as_array() {
        let mut out = vec![];
        for item in arr {
            if !item.is_object() {
                continue;
            }
            let rec = item;
            if rec.get("videos").map(|v| v.is_array()).unwrap_or(false)
                && section != "product-view"
                && !is_product_view_record(rec)
            {
                let inherited = collect_scalar_parent_fields(rec);
                for child in rec.get("videos").and_then(|v| v.as_array()).unwrap_or(&vec![]) {
                    if child.is_object() {
                        out.push(merge_objects(&inherited, child));
                    } else if child.is_string() || child.is_number() {
                        let vid = child.as_str().map(|s| s.to_string()).unwrap_or_else(|| child.to_string());
                        let mut m = Map::new();
                        if let Some(io) = inherited.as_object() {
                            for (k, v) in io {
                                m.insert(k.clone(), v.clone());
                            }
                        }
                        m.insert("video_id".into(), Value::String(vid));
                        out.push(Value::Object(m));
                    }
                }
                continue;
            }
            let mut unwrapped = false;
            for wk in ["items", "data", "rows", "products", "keywords", "results", "records", "list"] {
                if rec.get(wk).map(|v| v.is_array()).unwrap_or(false) {
                    let inherited = collect_scalar_parent_fields(rec);
                    for c in flatten_json_records(rec.get(wk).unwrap(), section, depth + 1) {
                        out.push(merge_objects(&inherited, &c));
                    }
                    unwrapped = true;
                    break;
                }
            }
            if !unwrapped {
                out.push(rec.clone());
            }
        }
        return out;
    }

    if payload.is_object() {
        let obj = payload;
        let is_pv_obj = section == "product-view" && is_product_view_record(obj);

        let non_null_entries: Vec<(String, Value)> = obj
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let group_entries: Vec<&(String, Value)> = non_null_entries
            .iter()
            .filter(|(_, v)| v.is_object() || v.is_array())
            .filter(|(k, _)| k != "campaign" && k != "customProductView" && k != "historicalData")
            .collect();
        if !group_entries.is_empty() && group_entries.len() == non_null_entries.len() {
            let mut grouped_out = vec![];
            for (group_key, group_val) in group_entries {
                let trim_key = group_key.trim().to_string();
                let mut group_meta = Map::new();
                if regex::Regex::new(r"^\d{8,24}$").map(|r| r.is_match(&trim_key)).unwrap_or(false) {
                    group_meta.insert("product_id".into(), Value::String(trim_key.clone()));
                } else if !trim_key.is_empty() {
                    group_meta.insert("category".into(), Value::String(trim_key.clone()));
                }
                if group_val.is_object() {
                    let nested = group_val;
                    let nested_entries: Vec<(String, Value)> = nested
                        .as_object()
                        .map(|o| {
                            o.iter()
                                .filter(|(_, v)| !v.is_null())
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !nested_entries.is_empty() && nested_entries.iter().all(|(_, v)| v.is_array()) {
                        for (sub_key, sub_val) in &nested_entries {
                            for child in flatten_json_records(sub_val, section, depth + 1) {
                                let mut m = group_meta.clone();
                                if !sub_key.trim().is_empty() {
                                    m.insert("sub_category".into(), Value::String(sub_key.trim().to_string()));
                                }
                                grouped_out.push(merge_objects(&Value::Object(m), &child));
                            }
                        }
                        continue;
                    }
                }
                for child in flatten_json_records(group_val, section, depth + 1) {
                    grouped_out.push(merge_objects(&Value::Object(group_meta.clone()), &child));
                }
            }
            if !grouped_out.is_empty() {
                return grouped_out;
            }
        }

        if !is_pv_obj {
            for wk in ["items", "data", "rows", "videos", "products", "keywords", "results", "records", "list"] {
                if wk == "videos" && is_product_view_record(obj) {
                    return vec![obj.clone()];
                }
                let child = obj.get(wk);
                if let Some(c) = child {
                    if c.is_array() {
                        let inherited = collect_scalar_parent_fields(obj);
                        let children = flatten_json_records(c, section, depth + 1);
                        let inherited_nonempty = inherited.as_object().map(|o| !o.is_empty()).unwrap_or(false);
                        return if inherited_nonempty {
                            children.into_iter().map(|c2| merge_objects(&inherited, &c2)).collect()
                        } else {
                            children
                        };
                    }
                    if c.is_object() {
                        let nested = flatten_json_records(c, section, depth + 1);
                        if !nested.is_empty() {
                            let inherited = collect_scalar_parent_fields(obj);
                            let inherited_nonempty =
                                inherited.as_object().map(|o| !o.is_empty()).unwrap_or(false);
                            return if inherited_nonempty {
                                nested.into_iter().map(|c2| merge_objects(&inherited, &c2)).collect()
                            } else {
                                nested
                            };
                        }
                    }
                }
            }
        }

        return vec![obj.clone()];
    }

    vec![]
}

/// Port extractProductIdStrict().
fn extract_product_id_strict(raw: &Value) -> (String, Option<String>) {
    if raw.is_null() {
        return (String::new(), None);
    }
    let s = match raw {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return (String::new(), None),
    };
    if s.is_empty() {
        return (String::new(), None);
    }
    let lower = s.to_lowercase();
    if lower.contains("e+") || regex::Regex::new(r"^\d+\.\d+$").map(|r| r.is_match(&s)).unwrap_or(false) {
        return (
            String::new(),
            Some(format!(
                "ID produk kehilangan presisi atau memakai notasi ilmiah (\"{}\"); kirim sebagai teks/string utuh.",
                s
            )),
        );
    }
    let re_full = regex::Regex::new(r"^\d{8,24}$").expect("re");
    if re_full.is_match(&s) {
        return (s, None);
    }
    let re_url = regex::Regex::new(
        r"(?:product_id|item_id|pdp_id)=(\d{8,24})|/(?:pdp|view)/product/(\d{8,24})|/pdp/(\d{8,24})",
    )
    .expect("re");
    if let Some(c) = re_url.captures(&s) {
        let id = c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)).map(|m| m.as_str().to_string());
        if let Some(id) = id {
            return (id, None);
        }
    }
    let re_fb = regex::Regex::new(r"\b(\d{12,24})\b").expect("re");
    let id = re_fb
        .captures(&s)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    (id, None)
}

/// Port extractVideoIdStrict().
fn extract_video_id_strict(raw: &Value) -> (String, Option<String>) {
    if raw.is_null() {
        return (String::new(), None);
    }
    let s = match raw {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return (String::new(), None),
    };
    if s.is_empty() {
        return (String::new(), None);
    }
    if s.to_lowercase().contains("e+") {
        return (
            String::new(),
            Some(format!("ID video memakai notasi ilmiah (\"{}\"); kirim sebagai teks utuh.", s)),
        );
    }
    let re_url = regex::Regex::new(r"/(?:video|photo)/(\d{8,24})").expect("re");
    if let Some(c) = re_url.captures(&s) {
        return (c[1].to_string(), None);
    }
    let re_q = regex::Regex::new(r"[?&](?:item_id|video_id|aweme_id)=(\d{8,24})").expect("re");
    if let Some(c) = re_q.captures(&s) {
        return (c[1].to_string(), None);
    }
    let re_full = regex::Regex::new(r"^\d{8,24}$").expect("re");
    if re_full.is_match(&s) {
        return (s, None);
    }
    let re_vid = regex::Regex::new(r"^vid_[a-zA-Z0-9_-]+$").expect("re");
    if re_vid.is_match(&s) {
        return (s, None);
    }
    (String::new(), None)
}

fn is_valid_https_url(raw: &str) -> bool {
    url::Url::parse(raw.trim())
        .map(|u| u.scheme() == "https" && !u.host_str().unwrap_or("").is_empty())
        .unwrap_or(false)
}

/// Port normalizeDateString() -> tanggal yyyy-mm-dd.
/// Tanggal kalender WIB (UTC+7) dari sebuah instant — paritas dengan wibIsoDate() di TS.
fn wib_iso_date_fixed(dt: chrono::DateTime<chrono::FixedOffset>) -> String {
    let wib = chrono::FixedOffset::east_opt(7 * 3600).expect("tz WIB");
    dt.with_timezone(&wib).format("%Y-%m-%d").to_string()
}

fn wib_now_date() -> String {
    let wib = chrono::FixedOffset::east_opt(7 * 3600).expect("tz WIB");
    chrono::Utc::now().with_timezone(&wib).format("%Y-%m-%d").to_string()
}

fn normalize_date_string(raw: &Value) -> Result<String, String> {
    let s = match raw {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_string(),
        other => other.to_string(),
    };
    if s.is_empty() {
        return Ok(wib_now_date());
    }
    if s.len() >= 10 && s.as_bytes().get(4) == Some(&b'-') && s.as_bytes().get(7) == Some(&b'-') {
        if chrono::NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d").is_ok() {
            return Ok(s[..10].to_string());
        }
        return Err(format!("Tanggal tidak valid (\"{}\").", s));
    }
    let re_dmy = regex::Regex::new(r"^(\d{1,2})[/-](\d{1,2})[/-](\d{4})$").expect("re");
    if let Some(c) = re_dmy.captures(&s) {
        let day: i64 = c[1].parse().unwrap_or(0);
        let month: i64 = c[2].parse().unwrap_or(0);
        let year: i64 = c[3].parse().unwrap_or(0);
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            return Ok(format!("{:04}-{:02}-{:02}", year, month, day));
        }
    }
    // Date.parse() umum: RFC3339 / "12 Dec 2024" / epoch angka.
    // RFC3339 diformat dalam kalender WIB agar tidak mundur satu hari
    // untuk data Indonesia (mis. "2024-01-05T00:00:00+07:00" tetap 2024-01-05).
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s) {
        return Ok(wib_iso_date_fixed(dt));
    }
    for fmt in ["%d %b %Y", "%d %B %Y", "%Y/%m/%d", "%d-%m-%Y"] {
        if let Ok(dt) = chrono::NaiveDate::parse_from_str(&s, fmt) {
            return Ok(dt.format("%Y-%m-%d").to_string());
        }
    }
    Err(format!("Format tanggal tidak valid (\"{}\").", s))
}

fn parse_duration_seconds(duration_str: &str) -> Option<i64> {
    let re = regex::Regex::new(r"^(\d{1,2}):(\d{2})$").expect("re");
    let c = re.captures(duration_str.trim())?;
    Some((c[1].parse::<i64>().unwrap_or(0) * 60 + c[2].parse::<i64>().unwrap_or(0)).max(1))
}

fn format_duration(sec: i64) -> String {
    let s = sec.max(1);
    format!("{:02}:{:02}", s / 60, s % 60)
}

const FOREIGN_CURRENCY_RE_STR: &str = r"(?:\$|USD|MYR|\bRM\b|SGD|EUR|€|£|GBP|¥|JPY|CNY|฿|THB|PHP|VND)";

struct NumOpts {
    allow_percent: bool,
    allow_negative: bool,
    integer: bool,
    field_label: String,
}

impl NumOpts {
    fn new(label: &str) -> Self {
        Self {
            allow_percent: false,
            allow_negative: false,
            integer: false,
            field_label: label.to_string(),
        }
    }
    fn integer(mut self) -> Self {
        self.integer = true;
        self
    }
    fn percent(mut self) -> Self {
        self.allow_percent = true;
        self
    }
    fn negative(mut self) -> Self {
        self.allow_negative = true;
        self
    }
}

type NumResult = Result<Option<f64>, String>;

/// Port parseIndonesianNumber().
fn parse_indonesian_number(raw: &Value, opts: &NumOpts) -> NumResult {
    let label = &opts.field_label;
    if raw.is_null() {
        return Ok(None);
    }
    if raw.as_bool().is_some() {
        return Err(format!("{}: nilai boolean bukan angka valid.", label));
    }
    if let Some(n) = raw.as_f64() {
        if !n.is_finite() {
            return Err(format!("{}: angka tidak terhingga / NaN.", label));
        }
        if !opts.allow_negative && n < 0.0 {
            return Err(format!("{}: nilai tidak boleh negatif ({}).", label, fmt_num(n)));
        }
        return Ok(Some(if opts.integer { n.round() } else { n }));
    }
    let Some(s) = raw.as_str() else {
        // objek/array bukan angka
        return Err(format!("{}: format angka tidak valid (\"{}\").", label, raw));
    };
    let trimmed = s.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_lowercase().as_str(),
            "-" | "—" | "n/a" | "na" | "null" | "none"
        )
    {
        return Ok(None);
    }
    let re_fx = regex::Regex::new(FOREIGN_CURRENCY_RE_STR).expect("re");
    if re_fx.is_match(trimmed) {
        return Err(format!(
            "{}: mata uang asing tidak didukung (\"{}\"); gunakan IDR / Rp.",
            label, trimmed
        ));
    }
    let re_rp = regex::Regex::new(r"(?i)^Rp\.?\s*").expect("re");
    let re_idr = regex::Regex::new(r"(?i)\s*IDR$").expect("re");
    let mut cleaned = re_idr.replace(&re_rp.replace(trimmed, ""), "").trim().to_string();
    if opts.allow_percent {
        let re_pct = regex::Regex::new(r"%$").expect("re");
        cleaned = re_pct.replace(&cleaned, "").trim().to_string();
    } else if cleaned.ends_with('%') {
        cleaned = cleaned[..cleaned.len() - 1].trim().to_string();
    }

    let re_compact =
        regex::Regex::new(r"(?i)^([+-]?\d+(?:[.,]\d+)?)\s*(jt|juta|m|rb|ribu|k|b|miliar|milyar)$").expect("re");
    if let Some(c) = re_compact.captures(&cleaned) {
        // "1.500 jt" berarti 1.500 juta: kelompok titik 3 digit = pemisah ribuan,
        // bukan desimal (paritas dengan parseIndonesianNumber di TS).
        let re_thousands = regex::Regex::new(r"^[+-]?\d{1,3}(\.\d{3})+$").expect("re");
        let compact_base = if re_thousands.is_match(&c[1]) {
            c[1].replace('.', "")
        } else {
            c[1].to_string()
        };
        let base = compact_base.replace(',', ".").parse::<f64>().unwrap_or(f64::NAN);
        if !base.is_finite() {
            return Err(format!("{}: format angka ringkas tidak valid (\"{}\").", label, trimmed));
        }
        let unit = c[2].to_lowercase();
        let mult: f64 = if unit == "k" || unit == "rb" || unit == "ribu" {
            1_000.0
        } else if unit == "m" || unit == "jt" || unit == "juta" {
            1_000_000.0
        } else if unit == "b" || unit == "miliar" || unit == "milyar" {
            1_000_000_000.0
        } else {
            1.0
        };
        let out = base * mult;
        if !opts.allow_negative && out < 0.0 {
            return Err(format!("{}: nilai tidak boleh negatif (\"{}\").", label, trimmed));
        }
        return Ok(Some(if opts.integer { out.round() } else { out }));
    }

    let mut num_str = cleaned.split_whitespace().collect::<String>();
    let re_id_thousand = regex::Regex::new(r"^[+-]?\d{1,3}(\.\d{3})+(,\d+)?$").expect("re");
    let re_us_thousand = regex::Regex::new(r"^[+-]?\d{1,3}(,\d{3})+(\.\d+)?$").expect("re");
    let re_id_decimal = regex::Regex::new(r"^[+-]?\d+,\d+$").expect("re");
    if re_id_thousand.is_match(&num_str) {
        num_str = num_str.replace('.', "").replace(',', ".");
    } else if re_us_thousand.is_match(&num_str) {
        num_str = num_str.replace(',', "");
    } else if re_id_decimal.is_match(&num_str) {
        num_str = num_str.replacen(',', ".", 1);
    }

    let re_num = regex::Regex::new(r"^[+-]?\d+(?:\.\d+)?$").expect("re");
    if !re_num.is_match(&num_str) {
        return Err(format!("{}: format angka tidak valid (\"{}\").", label, trimmed));
    }
    let parsed = num_str.parse::<f64>().unwrap_or(f64::NAN);
    if !parsed.is_finite() {
        return Err(format!("{}: angka tidak valid (\"{}\").", label, trimmed));
    }
    if !opts.allow_negative && parsed < 0.0 {
        return Err(format!("{}: nilai tidak boleh negatif (\"{}\").", label, trimmed));
    }
    Ok(Some(if opts.integer { parsed.round() } else { parsed }))
}

fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{}", n)
    }
}

/// Port validatePriceFloor() — hanya error harga terlalu kecil.
fn validate_price_floor(price: f64) -> Option<String> {
    if price < 100.0 {
        return Some(format!("Harga terlalu kecil (Rp {}); minimum Rp 100.", fmt_num(price)));
    }
    None
}

/// Port sanitizeCategoryLabel() dari lib/categories.ts.
pub fn sanitize_category_label(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    // NFKC approximation: Rust std tidak punya normalisasi unicode; cukup
    // hilangkan zero-width + kontrol + <>, rapikan spasi, batasi 60 char.
    let mut out = String::new();
    for ch in raw.chars() {
        match ch {
            '\u{200B}'..='\u{200D}' | '\u{FEFF}' => continue,
            '<' | '>' => out.push(' '),
            c if (c as u32) <= 0x1F || (c as u32) == 0x7F => out.push(' '),
            c => out.push(c),
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(MAX_CATEGORY_NAME_LENGTH).collect::<String>().trim().to_string()
}

struct CategoryDecision {
    category: String,
    category_id: Option<String>,
    sub_category: Option<String>,
    subcategory_id: Option<String>,
    visual_key: String,
    auto_categorized: bool,
    category_source: String, // 'manual' | 'auto' | 'review'
    category_reason: String,
}

const SKIP_CAT_TOKENS: &[&str] = &[
    "auto", "otomatis", "general", "all", "-", "review", "n/a", "perlu tinjau",
];

/// Resolver kategori untuk fallback: delegasi ke taxonomy (R1) — resolve kategori
/// eksplisit; bila tidak dikenali, coba deteksi dari teks; terakhir masuk antrean
/// "Perlu Tinjau" (paritas autoCategorizeStrict pada jalur gagal resolve).
fn auto_categorize(
    text: &str,
    explicit_category: Option<&str>,
    sub_category: Option<&str>,
    nodes: &[crate::types::CategoryNode],
) -> CategoryDecision {
    let explicit = explicit_category
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .filter(|c| !SKIP_CAT_TOKENS.contains(&c.to_lowercase().as_str()));

    if let Some(cat) = &explicit {
        let resolved = taxonomy::resolve_category_in_tree(cat, sub_category, nodes);
        if resolved.matched {
            let visual = resolved
                .category_id
                .as_deref()
                .and_then(|cid| nodes.iter().find(|n| n.id == cid))
                .and_then(|n| n.visual_key.clone())
                .unwrap_or_else(|| "video_skincare".into());
            return CategoryDecision {
                category: resolved
                    .category_id
                    .as_deref()
                    .and_then(|cid| nodes.iter().find(|n| n.id == cid))
                    .map(|n| n.name.clone())
                    .unwrap_or_else(|| cat.clone()),
                category_id: resolved.category_id.clone(),
                sub_category: resolved.subcategory_id.as_deref().and_then(|sid| {
                    nodes.iter().find(|n| n.id == sid).map(|n| n.name.clone())
                }),
                subcategory_id: resolved.subcategory_id.clone(),
                visual_key: visual,
                auto_categorized: false,
                category_source: "manual".into(),
                category_reason: format!("Ditetapkan manual admin: {}", cat),
            };
        }
        let mapped = taxonomy::map_legacy_item_category(cat, sub_category, Some(text));
        if mapped.migrated {
            return CategoryDecision {
                category: mapped.category.clone(),
                category_id: mapped.category_id.clone(),
                sub_category: mapped.sub_category.clone(),
                subcategory_id: None,
                visual_key: "video_skincare".into(),
                auto_categorized: true,
                category_source: "auto".into(),
                category_reason: format!("Dipetakan dari kategori legacy: {}", cat),
            };
        }
    }

    let mapped = taxonomy::map_legacy_item_category(
        explicit.as_deref().unwrap_or(""),
        sub_category,
        Some(text),
    );
    if mapped.migrated {
        return CategoryDecision {
            category: mapped.category.clone(),
            category_id: mapped.category_id.clone(),
            sub_category: mapped.sub_category.clone(),
            subcategory_id: None,
            visual_key: "video_skincare".into(),
            auto_categorized: true,
            category_source: "auto".into(),
            category_reason: "Dipetakan otomatis dari teks".into(),
        };
    }

    CategoryDecision {
        category: REVIEW_CATEGORY_LABEL.into(),
        category_id: None,
        sub_category: None,
        subcategory_id: None,
        visual_key: "video_skincare".into(),
        auto_categorized: true,
        category_source: "review".into(),
        category_reason: "Kategori tidak dikenali, masuk antrean tinjau.".into(),
    }
}

fn now_date() -> String {
    wib_now_date()
}

/// Port expandPositionalRow() — unpack kolom posisional col_N per section.
fn expand_positional_row(mapped: &Value, section: &str) -> Value {
    let Some(obj) = mapped.as_object() else { return mapped.clone() };
    let has_positional = obj.keys().any(|k| {
        regex::Regex::new(r"^col_\d+$").map(|r| r.is_match(k)).unwrap_or(false)
    });
    if !has_positional {
        return mapped.clone();
    }
    let mut out = obj.clone();
    let mut parts: Vec<(usize, String)> = obj
        .iter()
        .filter(|(k, _)| regex::Regex::new(r"^col_\d+$").map(|r| r.is_match(k)).unwrap_or(false))
        .map(|(k, v)| {
            let idx = k[4..].parse::<usize>().unwrap_or(0);
            (idx, v.as_str().unwrap_or("").trim().to_string())
        })
        .filter(|(_, v)| !v.is_empty())
        .collect();
    parts.sort_by_key(|(i, _)| *i);

    let get = |m: &Map<String, Value>, k: &str| m.get(k).cloned();
    match section {
        "content" => {
            for (_, p) in &parts {
                let p = p.clone();
                if p.to_lowercase().contains("tiktok.com") && get(&out, "tiktokUrl").is_none() {
                    out.insert("tiktokUrl".into(), Value::String(p));
                } else if p.starts_with('@') && get(&out, "creatorHandle").is_none() {
                    out.insert("creatorHandle".into(), Value::String(p));
                } else if regex::Regex::new(r"^\d{8,24}$").map(|r| r.is_match(&p)).unwrap_or(false)
                    && get(&out, "productId").is_none()
                {
                    out.insert("productId".into(), Value::String(p));
                } else if get(&out, "caption").is_none()
                    && !regex::Regex::new(r"^[\d.,kmbKMBjtRB%]+$")
                        .map(|r| r.is_match(&p))
                        .unwrap_or(false)
                {
                    out.insert("caption".into(), Value::String(p));
                } else if get(&out, "sales").is_none()
                    && regex::Regex::new(r"^[\d.,kmbKMBjtRB]+$").map(|r| r.is_match(&p)).unwrap_or(false)
                {
                    out.insert("sales".into(), Value::String(p));
                }
            }
        }
        "products" => {
            for (_, p) in &parts {
                let p = p.clone();
                let (pid, _) = extract_product_id_strict(&Value::String(p.clone()));
                if !pid.is_empty() && get(&out, "productId").is_none() && get(&out, "id").is_none() {
                    out.insert("productId".into(), Value::String(pid));
                } else if regex::Regex::new(r"(?i)tokopedia\.com|tiktok\.com")
                    .map(|r| r.is_match(&p))
                    .unwrap_or(false)
                    && get(&out, "tiktokShopUrl").is_none()
                {
                    out.insert("tiktokShopUrl".into(), Value::String(p));
                } else if get(&out, "name").is_none()
                    && !regex::Regex::new(r"(?i)^[Rp$\d.,%+\s-]+$").map(|r| r.is_match(&p)).unwrap_or(false)
                {
                    out.insert("name".into(), Value::String(p));
                } else if get(&out, "price").is_none() && p.chars().any(|c| c.is_ascii_digit()) && !p.contains('%')
                {
                    out.insert("price".into(), Value::String(p));
                } else if get(&out, "commission").is_none() && p.contains('%') {
                    out.insert("commission".into(), Value::String(p));
                } else if get(&out, "unitsSold").is_none() && p.chars().any(|c| c.is_ascii_digit()) {
                    out.insert("unitsSold".into(), Value::String(p));
                }
            }
        }
        "keywords" => {
            if let Some((_, p0)) = parts.first() {
                if get(&out, "keyword").is_none() {
                    out.insert("keyword".into(), Value::String(p0.clone()));
                }
            }
            if let Some((_, p1)) = parts.get(1) {
                let p1 = p1.clone();
                if regex::Regex::new(r"^\d{8,24}$").map(|r| r.is_match(&p1)).unwrap_or(false)
                    && get(&out, "productId").is_none()
                {
                    out.insert("productId".into(), Value::String(p1));
                } else if get(&out, "estimatedVolume").is_none() {
                    out.insert("estimatedVolume".into(), Value::String(p1));
                }
            }
            if let Some((_, p2)) = parts.get(2) {
                if get(&out, "estimatedVolume").is_none() {
                    out.insert("estimatedVolume".into(), Value::String(p2.clone()));
                }
            }
        }
        "product-view" => {
            if let Some((_, p0)) = parts.first() {
                if get(&out, "productId").is_none() {
                    out.insert("productId".into(), Value::String(p0.clone()));
                }
            }
            if let Some((_, p1)) = parts.get(1) {
                if get(&out, "price").is_none() {
                    out.insert("price".into(), Value::String(p1.clone()));
                }
            }
            if let Some((_, p2)) = parts.get(2) {
                if get(&out, "commission").is_none() {
                    out.insert("commission".into(), Value::String(p2.clone()));
                }
            }
            if let Some((_, p3)) = parts.get(3) {
                if get(&out, "sales").is_none() {
                    out.insert("sales".into(), Value::String(p3.clone()));
                }
            }
        }
        _ => {}
    }
    Value::Object(out)
}

struct NormalizeRowOk {
    item: Value,
    category: String,
    auto_categorized: bool,
    is_review: bool,
}

/// Port normalizeMappedRow() untuk jalur JSON kanonik per section.
fn normalize_mapped_row(
    state_nodes: &[crate::types::CategoryNode],
    section: &str,
    raw_row: &Value,
    row_index: usize,
) -> Result<NormalizeRowOk, Vec<String>> {
    let row = expand_positional_row(raw_row, section);
    let sub_cat_value = row
        .get("subcategory")
        .or_else(|| row.get("subCategory"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut errors: Vec<String> = Vec::new();
    let today = now_date();

    let sval = |key: &str| -> Value { row.get(key).cloned().unwrap_or(Value::Null) };
    let sstr = |key: &str| -> String {
        row.get(key)
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default()
            .trim()
            .to_string()
    };

    if section == "content" {
        let raw_url = sstr("tiktokUrl");
        let raw_url = if raw_url.is_empty() { sstr("tiktokShopUrl") } else { raw_url };
        if !raw_url.is_empty() && !is_valid_https_url(&raw_url) {
            errors.push("URL TikTok wajib menggunakan format https:// yang valid.".into());
        }
        let id_probe = sval("id");
        let id_probe = if id_probe.is_null() { Value::String(raw_url.clone()) } else { id_probe };
        let (vid_id, vid_err) = extract_video_id_strict(&id_probe);
        if let Some(e) = vid_err {
            errors.push(e);
        }
        let pid_probe = sval("productId");
        let pid_probe = if pid_probe.is_null() { Value::String(sstr("tiktokShopUrl")) } else { pid_probe };
        let (pid_id, pid_err) = extract_product_id_strict(&pid_probe);
        if let Some(e) = pid_err {
            errors.push(e);
        }
        let raw_caption = if sstr("caption").is_empty() { sstr("name") } else { sstr("caption") };
        if raw_caption.is_empty() && raw_url.is_empty() && vid_id.is_empty() {
            errors.push("Konten wajib memiliki minimal video_id, URL TikTok, atau caption.".into());
        }
        if vid_id.is_empty() && raw_url.is_empty() {
            errors.push("Konten wajib memiliki video_id atau URL TikTok untuk identitas unik.".into());
        }

        let mut creator = sstr("creatorHandle");
        if creator.to_lowercase() == "@creator.id" {
            creator = String::new();
        }
        if !creator.is_empty() && !creator.starts_with('@') {
            creator = format!("@{}", creator);
        }

        let views_res = parse_indonesian_number(&sval("views"), &NumOpts::new("Views").integer());
        let likes_res = parse_indonesian_number(&sval("likes"), &NumOpts::new("Likes").integer());
        let comments_res = parse_indonesian_number(&sval("comments"), &NumOpts::new("Comments").integer());
        let shares_res = parse_indonesian_number(&sval("shares"), &NumOpts::new("Shares").integer());
        let sales_probe = sval("sales");
        let sales_probe = if sales_probe.is_null() { sval("unitsSold") } else { sales_probe };
        let sales_res = parse_indonesian_number(&sales_probe, &NumOpts::new("Sales").integer());
        let gmv_res = parse_indonesian_number(&sval("estimatedGmv"), &NumOpts::new("Estimated GMV").integer());
        let er_res = parse_indonesian_number(&sval("engagementRate"), &NumOpts::new("Engagement Rate").percent());
        let dur_res = parse_indonesian_number(&sval("durationSeconds"), &NumOpts::new("Duration Seconds").integer());
        let price_res = parse_indonesian_number(&sval("price"), &NumOpts::new("Price").integer());
        let comm_res = parse_indonesian_number(&sval("commission"), &NumOpts::new("Komisi (%)").percent());
        for r in [&views_res, &likes_res, &comments_res, &shares_res, &sales_res, &gmv_res, &er_res, &dur_res, &price_res, &comm_res] {
            if let Err(e) = r {
                errors.push(e.clone());
            }
        }
        if let Ok(Some(cv)) = &comm_res {
            if *cv < 0.0 || *cv > 100.0 {
                errors.push(format!("Komisi (%) harus 0–100 (ditemukan {}).", fmt_num(*cv)));
            }
        }
        let pub_res = normalize_date_string(&sval("publishedAt"));
        if let Err(e) = &pub_res {
            errors.push(e.clone());
        }

        let text_for_cat = format!(
            "{} {}",
            raw_caption,
            sstr("description")
        )
        .trim()
        .to_string();
        let decision = auto_categorize(
            &text_for_cat,
            row.get("category").and_then(|x| x.as_str()),
            sub_cat_value.as_deref(),
            state_nodes,
        );
        if !errors.is_empty() {
            return Err(errors);
        }

        let views = views_res.unwrap_or(None);
        let likes = likes_res.unwrap_or(None);
        let comments = comments_res.unwrap_or(None);
        let shares = shares_res.unwrap_or(None);
        let sales = sales_res.unwrap_or(None);
        let unit_price = price_res.unwrap_or(None);
        let mut estimated_gmv = gmv_res.unwrap_or(None);
        if estimated_gmv.is_none() && sales.map(|s| s > 0.0).unwrap_or(false) {
            if let Some(up) = unit_price {
                if up > 0.0 {
                    estimated_gmv = Some(sales.unwrap_or(0.0) * up);
                }
            }
        }
        let mut engagement_rate = er_res.unwrap_or(None);
        if engagement_rate.is_none() && views.map(|v| v > 0.0).unwrap_or(false) {
            let l = likes.unwrap_or(0.0);
            let c = comments.unwrap_or(0.0);
            let sh = shares.unwrap_or(0.0);
            if l > 0.0 || c > 0.0 || sh > 0.0 {
                engagement_rate = Some((((l + c + sh) / views.unwrap_or(1.0)) * 100.0 * 100.0).round() / 100.0);
            }
        }
        let dur_raw = sstr("duration");
        let parsed_dur_text = if dur_raw.is_empty() { None } else { parse_duration_seconds(&dur_raw) };
        let duration_seconds = dur_res
            .unwrap_or(None)
            .filter(|v| *v > 0.0)
            .map(|v| v as i64)
            .or(parsed_dur_text)
            .unwrap_or(30);
        let duration = if dur_raw.is_empty() { format_duration(duration_seconds) } else { dur_raw };

        let id = vid_id;
        let num_id: String = id.chars().filter(|c| c.is_ascii_digit()).collect();
        let num_id = if num_id.is_empty() { id.clone() } else { num_id };
        let tiktok_url = if !raw_url.is_empty() {
            raw_url.clone()
        } else if !creator.is_empty() {
            format!("https://www.tiktok.com/@{}/video/{}", creator.trim_start_matches('@'), num_id)
        } else {
            format!("https://www.tiktok.com/video/{}", num_id)
        };

        let raw_type = sstr("type").to_lowercase();
        let item_type = if raw_type == "photo" || tiktok_url.to_lowercase().contains("/photo/") {
            "photo"
        } else {
            "video"
        };
        let raw_label = sstr("label").to_uppercase();
        let label = if raw_label == "AD" || raw_label == "AI" { raw_label } else { String::new() };
        let raw_is_ad = sval("isAd");
        let is_ad = raw_is_ad.as_bool() == Some(true)
            || raw_is_ad
                .as_str()
                .map(|s| s.trim().to_lowercase() == "true" || s.trim().to_lowercase() == "ya")
                .unwrap_or(false)
            || label == "AD";
        let raw_sale_status = sstr("saleStatus").to_lowercase();
        let sale_status = if raw_sale_status == "aktif" || raw_sale_status == "active" {
            "aktif"
        } else if raw_sale_status == "nonaktif" || raw_sale_status == "inactive" {
            "nonaktif"
        } else {
            "tidak_diketahui"
        };
        let posted_res = if row.get("postedAt").is_some() {
            Some(normalize_date_string(&sval("postedAt")))
        } else {
            None
        };
        let raw_source = sstr("source");
        let source = if raw_source == "Official Brand" || raw_source == "TikTok Shop Live" {
            raw_source
        } else {
            "Creator Affiliate".to_string()
        };
        let img = sstr("image");
        let is_partial = raw_caption.is_empty() || creator.is_empty() || views.is_none();
        let caption = if raw_caption.is_empty() {
            format!("Video TikTok Affiliate #{}", id)
        } else {
            raw_caption
        };
        let resolved_sub = decision.sub_category.clone().or(sub_cat_value.clone());

        let mut item = json!({
            "id": id,
            "type": item_type,
            "caption": caption,
            "creatorHandle": creator,
            "publishedAt": pub_res.clone().unwrap_or_else(|_| today.clone()),
            "duration": duration,
            "durationSeconds": duration_seconds,
            "label": if label.is_empty() { Value::Null } else { Value::String(label.clone()) },
            "isAd": is_ad,
            "saleStatus": sale_status,
            "source": source,
            "category": decision.category,
            "views": views.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "likes": likes.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "comments": comments.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "shares": shares.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "engagementRate": engagement_rate.map(Value::from).unwrap_or(Value::Null),
            "sales": sales.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "estimatedGmv": estimated_gmv.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "productId": pid_id,
            "visualKey": decision.visual_key,
            "tiktokUrl": tiktok_url,
            "autoCategorized": decision.auto_categorized,
            "categoryReason": decision.category_reason,
            "categorySource": decision.category_source,
            "shopVerified": false,
            "validationStatus": if is_partial { "partial" } else { "manual" },
            "updatedAt": jsonutil::now_iso(),
        });
        if let Some(o) = item.as_object_mut() {
            if let Some(Ok(p)) = &posted_res {
                o.insert("postedAt".into(), Value::String(p.clone()));
            }
            if let Ok(Some(cm)) = &comm_res {
                o.insert("commission".into(), Value::from(*cm));
            }
            if !img.is_empty() && (is_valid_https_url(&img) || img.starts_with("/images/")) {
                o.insert("image".into(), Value::String(img.clone()));
                o.insert("thumbnailStatus".into(), Value::String("pending".into()));
                o.insert("thumbnailSource".into(), Value::String("url".into()));
            } else {
                o.insert("thumbnailStatus".into(), Value::String("missing".into()));
            }
            if let Some(cid) = &decision.category_id {
                o.insert("categoryId".into(), Value::String(cid.clone()));
            }
            if let Some(rs) = &resolved_sub {
                o.insert("subCategory".into(), Value::String(rs.clone()));
            }
            if let Some(sid) = &decision.subcategory_id {
                o.insert("subcategoryId".into(), Value::String(sid.clone()));
            }
        }
        return Ok(NormalizeRowOk {
            item,
            category: decision.category,
            auto_categorized: decision.auto_categorized,
            is_review: decision.category_source == "review",
        });
    }

    if section == "products" {
        let pid_probe = sval("productId");
        let pid_probe = if pid_probe.is_null() { sval("id") } else { pid_probe };
        let pid_probe = if pid_probe.is_null() { Value::String(sstr("tiktokShopUrl")) } else { pid_probe };
        let (pid_id, pid_err) = extract_product_id_strict(&pid_probe);
        if let Some(e) = pid_err {
            errors.push(e);
        }
        if pid_id.is_empty() {
            errors.push("Produk wajib memiliki Product ID numerik valid (8–24 digit).".into());
        }
        let name = if sstr("name").is_empty() { sstr("caption") } else { sstr("name") };
        if name.is_empty() {
            errors.push("Nama produk wajib diisi.".into());
        }
        let shop_url = sstr("tiktokShopUrl");
        if !shop_url.is_empty() && !is_valid_https_url(&shop_url) {
            errors.push("URL TikTok Shop wajib berupa tautan https:// valid.".into());
        }

        let price_min_v = sval("priceMin");
        let price_max_v = sval("priceMax");
        let price_range_re = regex::Regex::new(r"(?:-|–|—|sampai|\bsd\b)").expect("re");
        let has_range = !price_min_v.is_null()
            || !price_max_v.is_null()
            || price_range_re.is_match(&sstr("price"));
        let range_result: Option<Result<(Option<f64>, Option<f64>), String>> = if has_range {
            let range_text = if !price_min_v.is_null() || !price_max_v.is_null() {
                format!(
                    "{} - {}",
                    price_min_v.as_str().unwrap_or(""),
                    price_max_v.as_str().unwrap_or("")
                )
            } else {
                sstr("price")
            };
            Some(parse_indonesian_price_range(&range_text))
        } else {
            None
        };

        // Saat kolom harga memuat rentang ("Rp 22.500 - Rp 73.100"), harga skalar
        // tidak diwajibkan — baris rentang tidak lagi ditolak sebagai
        // "format angka tidak valid" (paritas dengan TS).
        let price_has_range_syntax = price_range_re.is_match(sstr("price").as_str());
        let price_res = if price_has_range_syntax {
            Ok(None)
        } else {
            parse_indonesian_number(&sval("price"), &NumOpts::new("Harga").integer())
        };
        let price_min_res =
            parse_indonesian_number(&price_min_v, &NumOpts::new("Harga minimum").integer());
        let price_max_res =
            parse_indonesian_number(&price_max_v, &NumOpts::new("Harga maksimum").integer());
        let comm_res = parse_indonesian_number(&sval("commission"), &NumOpts::new("Komisi").percent());
        let views_res = parse_indonesian_number(&sval("views"), &NumOpts::new("Views").integer());
        let sold_probe = sval("unitsSold");
        let sold_probe = if sold_probe.is_null() { sval("sales") } else { sold_probe };
        let sold_res = parse_indonesian_number(&sold_probe, &NumOpts::new("Terjual").integer());
        let gmv_res = parse_indonesian_number(&sval("estimatedGmv"), &NumOpts::new("Estimated GMV").integer());
        let growth_probe = sval("salesGrowth");
        let growth_probe = if growth_probe.is_null() { sval("growth") } else { growth_probe };
        let growth_res = parse_indonesian_number(
            &growth_probe,
            &NumOpts::new("Pertumbuhan").percent().negative(),
        );
        let rating_res = parse_indonesian_number(&sval("rating"), &NumOpts::new("Rating"));
        let cvr_res =
            parse_indonesian_number(&sval("conversionRate"), &NumOpts::new("Conversion Rate").percent());
        let creators_res =
            parse_indonesian_number(&sval("affiliateCreators"), &NumOpts::new("Affiliate Creators").integer());
        let rank_res =
            parse_indonesian_number(&sval("trendingRank"), &NumOpts::new("Trending Rank").integer());
        for r in [&price_res, &price_min_res, &price_max_res, &comm_res, &views_res, &sold_res, &gmv_res, &growth_res, &rating_res, &cvr_res, &creators_res, &rank_res] {
            if let Err(e) = r {
                errors.push(e.clone());
            }
        }
        if let Some(Err(e)) = &range_result {
            errors.push(e.clone());
        }
        if let Ok(Some(r)) = &rating_res {
            if *r < 0.0 || *r > 5.0 {
                errors.push(format!("Rating harus 0–5 (ditemukan {}).", fmt_num(*r)));
            }
        }
        if let Ok(Some(cv)) = &comm_res {
            if *cv < 0.0 || *cv > 100.0 {
                errors.push(format!("Komisi (%) harus 0–100 (ditemukan {}).", fmt_num(*cv)));
            }
        }
        let added_probe = sval("addedAt");
        let added_probe = if added_probe.is_null() { sval("publishedAt") } else { added_probe };
        let added_res = normalize_date_string(&added_probe);
        if let Err(e) = &added_res {
            errors.push(e.clone());
        }

        let text_for_cat = format!("{} {} {}", name, sstr("subcategory"), sstr("description"));
        let decision = auto_categorize(
            &text_for_cat,
            row.get("category").and_then(|x| x.as_str()),
            sub_cat_value.as_deref(),
            state_nodes,
        );
        if !errors.is_empty() {
            return Err(errors);
        }

        let mut price = price_res.unwrap_or(None);
        let mut price_min = price_min_res.unwrap_or(None);
        let mut price_max = price_max_res.unwrap_or(None);
        if let Some(Ok((rmin, rmax))) = &range_result {
            if price_min.is_none() {
                price_min = *rmin;
            }
            if price_max.is_none() {
                price_max = *rmax;
            }
            if price.is_none() && price_min.is_some() && price_min == price_max {
                price = price_min;
            }
        }
        if let Some(p) = price {
            if let Some(fe) = validate_price_floor(p) {
                errors.push(fe);
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        if let (Some(pmin), Some(pmax)) = (price_min, price_max) {
            if pmin > pmax {
                errors.push("Harga minimum tidak boleh lebih besar dari harga maksimum.".into());
                return Err(errors);
            }
        }
        let units_sold = sold_res.unwrap_or(None);
        let mut estimated_gmv = gmv_res.unwrap_or(None);
        if estimated_gmv.is_none() && price.is_some() && units_sold.is_some() {
            estimated_gmv = Some(price.unwrap_or(0.0) * units_sold.unwrap_or(0.0));
        }

        let img = sstr("image");
        let safe_img = if !img.is_empty() && (is_valid_https_url(&img) || img.starts_with("/images/")) {
            Some(img.clone())
        } else {
            None
        };
        let raw_badge = sstr("badge");
        let badge = if raw_badge == "Trending" || raw_badge == "New" { raw_badge } else { String::new() };
        let resolved_sub = decision.sub_category.clone().or(sub_cat_value.clone());

        let mut item = json!({
            "id": pid_id,
            "name": name,
            "category": decision.category,
            "subcategory": resolved_sub.clone().unwrap_or_else(|| "General".into()),
            "shopName": if sstr("shopName").is_empty() { "—".to_string() } else { sstr("shopName") },
            "price": price.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "rating": rating_res.unwrap_or(None).map(Value::from).unwrap_or(Value::Null),
            "commission": comm_res.unwrap_or(None).map(Value::from).unwrap_or(Value::Null),
            "views": views_res.unwrap_or(None).map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "unitsSold": units_sold.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "estimatedGmv": estimated_gmv.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "salesGrowth": growth_res.unwrap_or(None).map(Value::from).unwrap_or(Value::Null),
            "conversionRate": cvr_res.unwrap_or(None).map(Value::from).unwrap_or(Value::Null),
            "affiliateCreators": creators_res.unwrap_or(None).map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "trendingRank": rank_res.unwrap_or(None).map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "badge": if badge.is_empty() { Value::Null } else { Value::String(badge) },
            "description": if sstr("description").is_empty() { format!("Produk affiliate {}", name) } else { sstr("description") },
            "tiktokShopUrl": if shop_url.is_empty() { format!("https://shop-id.tiktok.com/view/product/{}", pid_id) } else { shop_url },
            "visualKey": decision.visual_key,
            "gallery": [{
                "id": "g1",
                "label": "Primary",
                "visualKey": decision.visual_key,
            }],
            "addedAt": added_res.clone().unwrap_or_else(|_| today.clone()),
            "historicalData": Value::Null,
            "creators": [],
            "autoCategorized": decision.auto_categorized,
            "categoryReason": decision.category_reason,
            "categorySource": decision.category_source,
            "shopVerified": false,
            "validationStatus": "manual",
            "updatedAt": jsonutil::now_iso(),
        });
        if let Some(o) = item.as_object_mut() {
            if price_min.is_some() || price_max.is_some() {
                o.insert("priceMin".into(), Value::from((price_min.unwrap_or(price.unwrap_or(0.0))) as i64));
                o.insert("priceMax".into(), Value::from((price_max.unwrap_or(price.unwrap_or(0.0))) as i64));
            }
            if let Some(si) = &safe_img {
                o.insert("image".into(), Value::String(si.clone()));
                o.insert(
                    "thumbnailStatus".into(),
                    Value::String(if si.starts_with("https://") { "pending" } else { "missing" }.into()),
                );
                if si.starts_with("https://") {
                    o.insert("thumbnailSource".into(), Value::String("url".into()));
                }
            } else {
                o.insert("thumbnailStatus".into(), Value::String("missing".into()));
            }
            if let Some(cid) = &decision.category_id {
                o.insert("categoryId".into(), Value::String(cid.clone()));
            }
            if let Some(rs) = &resolved_sub {
                o.insert("subCategory".into(), Value::String(rs.clone()));
            }
            if let Some(sid) = &decision.subcategory_id {
                o.insert("subcategoryId".into(), Value::String(sid.clone()));
            }
        }
        return Ok(NormalizeRowOk {
            item,
            category: decision.category,
            auto_categorized: decision.auto_categorized,
            is_review: decision.category_source == "review",
        });
    }

    if section == "keywords" {
        let keyword = sstr("keyword");
        if keyword.is_empty() {
            errors.push("Kata kunci wajib diisi.".into());
        }
        let (pid_id, pid_err) = extract_product_id_strict(&sval("productId"));
        if let Some(e) = pid_err {
            errors.push(e);
        }
        let vol_res =
            parse_indonesian_number(&sval("estimatedVolume"), &NumOpts::new("Volume").integer());
        let growth_probe = sval("growth");
        let growth_probe = if growth_probe.is_null() { sval("salesGrowth") } else { growth_probe };
        let growth_res = parse_indonesian_number(&growth_probe, &NumOpts::new("Growth").percent().negative());
        let rel_score_res =
            parse_indonesian_number(&sval("relevanceScore"), &NumOpts::new("Relevance Score").integer());
        let rel_count_res =
            parse_indonesian_number(&sval("relatedContentCount"), &NumOpts::new("Content Count").integer());
        let demand_res =
            parse_indonesian_number(&sval("demandIndex"), &NumOpts::new("Demand Index").integer());
        let supply_res =
            parse_indonesian_number(&sval("supplyIndex"), &NumOpts::new("Supply Index").integer());
        let gap_res =
            parse_indonesian_number(&sval("keywordGapScore"), &NumOpts::new("Gap Score").integer());
        let opp_res =
            parse_indonesian_number(&sval("opportunityScore"), &NumOpts::new("Opportunity Score").integer());
        for r in [&vol_res, &growth_res, &rel_score_res, &rel_count_res, &demand_res, &supply_res, &gap_res, &opp_res] {
            if let Err(e) = r {
                errors.push(e.clone());
            }
        }

        let rel_norm = sstr("relevance").to_lowercase();
        let relevance = if rel_norm == "high" || rel_norm == "tinggi" {
            "High"
        } else if rel_norm == "medium" || rel_norm == "sedang" {
            "Medium"
        } else if rel_norm == "niche" {
            "Niche"
        } else {
            ""
        };
        let comp_norm = sstr("competition").to_lowercase();
        let competition = if comp_norm == "low" || comp_norm == "rendah" {
            "Low"
        } else if comp_norm == "medium" || comp_norm == "sedang" {
            "Medium"
        } else if comp_norm == "high" || comp_norm == "tinggi" {
            "High"
        } else {
            ""
        };

        let decision = auto_categorize(
            &keyword,
            row.get("category").and_then(|x| x.as_str()),
            sub_cat_value.as_deref(),
            state_nodes,
        );
        if !errors.is_empty() {
            return Err(errors);
        }

        let demand_index = demand_res
            .unwrap_or(None)
            .map(|v| v.clamp(0.0, 100.0));
        let supply_index = supply_res
            .unwrap_or(None)
            .map(|v| v.clamp(0.0, 100.0));
        let computed_gap = calculate_keyword_gap_score(demand_index, supply_index);
        let keyword_gap_score = gap_res
            .unwrap_or(None)
            .map(|v| v.clamp(0.0, 100.0))
            .or(computed_gap);
        let opportunity_score = opp_res
            .unwrap_or(None)
            .map(|v| v.clamp(0.0, 100.0))
            .or(match (&demand_index, &keyword_gap_score) {
                (Some(d), Some(g)) => Some(((d + g) / 2.0).round()),
                _ => None,
            });

        let norm_kw_slug: String = keyword
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .trim_matches('_')
            .chars()
            .take(48)
            .collect();
        let product_scope = if pid_id.is_empty() { "global".to_string() } else { pid_id.clone() };
        let stable_id = if !sstr("id").is_empty() {
            sstr("id")
        } else if !norm_kw_slug.is_empty() {
            format!("kw_{}_{}", product_scope, norm_kw_slug)
        } else {
            format!("kw_{}_{}", product_scope, row_index)
        };

        let trend = row.get("trend").and_then(|x| x.as_array()).map(|a| {
            a.iter()
                .filter_map(|n| n.as_f64())
                .filter(|n| n.is_finite())
                .collect::<Vec<f64>>()
        });
        let related_keywords = match row.get("relatedKeywords") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<String>>(),
            Some(Value::String(s)) => s
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect::<Vec<String>>(),
            _ => vec![],
        };
        let suggested_angles = match row.get("suggestedAngles") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<String>>(),
            Some(Value::String(s)) => s
                .split('|')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect::<Vec<String>>(),
            _ => vec![],
        };
        let is_long_tail = row
            .get("isLongTail")
            .and_then(|x| x.as_bool())
            .unwrap_or(keyword.split_whitespace().count() >= 3);
        let resolved_sub = decision.sub_category.clone().or(sub_cat_value.clone());

        let mut item = json!({
            "id": stable_id,
            "productId": if pid_id.is_empty() { Value::Null } else { Value::String(pid_id.clone()) },
            "keyword": keyword,
            "category": decision.category,
            "market": if sstr("market").is_empty() { "Indonesia".to_string() } else { sstr("market") },
            "relevance": if relevance.is_empty() { Value::Null } else { Value::String(relevance.into()) },
            "relevanceScore": rel_score_res.unwrap_or(None).map(|v| v.clamp(0.0, 100.0) as i64).map(Value::from).unwrap_or(Value::Null),
            "estimatedVolume": vol_res.unwrap_or(None).map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "growth": growth_res.unwrap_or(None).map(|v| (v * 10.0).round() / 10.0).map(Value::from).unwrap_or(Value::Null),
            "competition": if competition.is_empty() { Value::Null } else { Value::String(competition.into()) },
            "relatedContentCount": rel_count_res.unwrap_or(None).map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "demandIndex": demand_index.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "supplyIndex": supply_index.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "keywordGapScore": keyword_gap_score.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "opportunityScore": opportunity_score.map(|v| v as i64).map(Value::from).unwrap_or(Value::Null),
            "trend": trend.filter(|t| !t.is_empty()).map(|t| Value::Array(t.into_iter().map(Value::from).collect())).unwrap_or(Value::Null),
            "isLongTail": is_long_tail,
            "relatedKeywords": related_keywords,
            "suggestedAngles": suggested_angles,
            "autoCategorized": decision.auto_categorized,
            "categoryReason": decision.category_reason,
            "categorySource": decision.category_source,
            "updatedAt": jsonutil::now_iso(),
        });
        if let Some(o) = item.as_object_mut() {
            if let Some(cid) = &decision.category_id {
                o.insert("categoryId".into(), Value::String(cid.clone()));
            }
            if let Some(rs) = &resolved_sub {
                o.insert("subCategory".into(), Value::String(rs.clone()));
            }
            if let Some(sid) = &decision.subcategory_id {
                o.insert("subcategoryId".into(), Value::String(sid.clone()));
            }
        }
        return Ok(NormalizeRowOk {
            item,
            category: decision.category,
            auto_categorized: decision.auto_categorized,
            is_review: decision.category_source == "review",
        });
    }

    // product-view
    let campaign_raw = match row.get("campaign") {
        Some(c) if c.is_object() => c.clone(),
        _ => row.clone(),
    };
    let cval = |key: &str| -> Value { campaign_raw.get(key).cloned().unwrap_or(Value::Null) };
    let cstr = |key: &str| -> String {
        campaign_raw
            .get(key)
            .map(|v| v.as_str().unwrap_or("").to_string())
            .unwrap_or_default()
            .trim()
            .to_string()
    };

    let pid_probe = sval("productId");
    let pid_probe = if pid_probe.is_null() { sval("id") } else { pid_probe };
    let pid_probe = if pid_probe.is_null() { Value::String(sstr("tiktokShopUrl")) } else { pid_probe };
    let pid_probe = if !pid_probe.is_null() {
        pid_probe
    } else {
        let p = cval("product_id");
        if !p.is_null() {
            p
        } else {
            cval("productId")
        }
    };
    let (pid_id, pid_err) = extract_product_id_strict(&pid_probe);
    if let Some(e) = pid_err {
        errors.push(e);
    }
    if pid_id.is_empty() {
        errors.push("Product View wajib memiliki product_id numerik (8–24 digit).".into());
    }

    let price_probe = cval("harga_idr");
    let price_probe = if !price_probe.is_null() { price_probe } else { sval("price") };
    let price_res = parse_indonesian_number(&price_probe, &NumOpts::new("Harga IDR").integer());
    let comm_probe = cval("komisi_persen");
    let comm_probe = if !comm_probe.is_null() { comm_probe } else { sval("commission") };
    let comm_res = parse_indonesian_number(&comm_probe, &NumOpts::new("Komisi (%)").percent());
    let comm_idr_probe = cval("komisi_idr");
    let comm_idr_probe = if !comm_idr_probe.is_null() { comm_idr_probe } else { sval("komisi_idr") };
    let comm_idr_res = parse_indonesian_number(&comm_idr_probe, &NumOpts::new("Komisi IDR").integer());
    let sales_probe = cval("total_sales");
    let sales_probe = if !sales_probe.is_null() {
        sales_probe
    } else {
        let s = sval("sales");
        if !s.is_null() {
            s
        } else {
            sval("unitsSold")
        }
    };
    let sales_res = parse_indonesian_number(&sales_probe, &NumOpts::new("Total Sales").integer());
    let growth_probe = cval("pertumbuhan_persen");
    let growth_probe = if !growth_probe.is_null() {
        growth_probe
    } else {
        let g = sval("salesGrowth");
        if !g.is_null() {
            g
        } else {
            sval("growth")
        }
    };
    let growth_res = parse_indonesian_number(
        &growth_probe,
        &NumOpts::new("Pertumbuhan (%)").percent().negative(),
    );
    for r in [&price_res, &comm_res, &comm_idr_res, &sales_res, &growth_res] {
        if let Err(e) = r {
            errors.push(e.clone());
        }
    }

    let analisis = if cstr("analisis").is_empty() { sstr("analisis") } else { cstr("analisis") };
    let title_hint = sstr("name");
    let cat_text = format!(
        "{} {} {}",
        title_hint,
        analisis,
        if cstr("catatan").is_empty() { sstr("catatan") } else { cstr("catatan") }
    );
    let cat_probe = cval("kategori");
    let cat_probe = if !cat_probe.is_null() { cat_probe } else { sval("category") };
    let decision = auto_categorize(
        &cat_text,
        cat_probe.as_str(),
        sub_cat_value.as_deref(),
        state_nodes,
    );
    if !errors.is_empty() {
        return Err(errors);
    }

    let harga_idr = price_res.unwrap_or(None).unwrap_or(0.0);
    let komisi_persen = comm_res.unwrap_or(None).unwrap_or(0.0);
    let komisi_idr = comm_idr_res
        .unwrap_or(None)
        .unwrap_or_else(|| (harga_idr * (komisi_persen / 100.0)).round());

    let videos_in = cval("videos");
    let videos_in = if videos_in.is_array() {
        videos_in
    } else {
        let v = sval("videos");
        if v.is_array() {
            v
        } else {
            json!([])
        }
    };
    let mut videos: Vec<Value> = vec![];
    for v in videos_in.as_array().unwrap_or(&vec![]) {
        if let Some(s) = v.as_str() {
            let s = s.trim();
            if s.is_empty() {
                continue;
            }
            let (vid, _) = extract_video_id_strict(&Value::String(s.to_string()));
            videos.push(json!({
                "video_id": if vid.is_empty() { s.to_string() } else { vid },
                "sales": 0,
                "engagement_rate": Value::Null,
            }));
        } else if v.is_object() {
            let vid = v
                .get("video_id")
                .or_else(|| v.get("videoId"))
                .or_else(|| v.get("id"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if vid.is_empty() {
                continue;
            }
            let vs_probe = v.get("sales").or_else(|| v.get("terjual")).cloned().unwrap_or(Value::Null);
            let vs = parse_indonesian_number(&vs_probe, &NumOpts::new("").integer());
            let ver_probe = v.get("engagement_rate").or_else(|| v.get("er")).cloned().unwrap_or(Value::Null);
            let ver = parse_indonesian_number(&ver_probe, &NumOpts::new("").percent());
            videos.push(json!({
                "video_id": vid,
                "sales": vs.unwrap_or(None).map(|x| x as i64).unwrap_or(0),
                "engagement_rate": ver.unwrap_or(None).map(Value::from).unwrap_or(Value::Null),
            }));
        }
    }

    let rel_in = cval("relevantContentIds");
    let rel_in = if !rel_in.is_null() {
        rel_in
    } else {
        let r = cval("relevant_content_ids");
        if !r.is_null() {
            r
        } else {
            sval("relevantContentIds")
        }
    };
    let relevant_content_ids: Option<Vec<String>> = match &rel_in {
        Value::Array(a) => Some(
            a.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        ),
        Value::String(s) => Some(
            s.split(|c: char| c == ',' || c.is_whitespace())
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
        ),
        _ => None,
    };

    let sub_final = decision.sub_category.clone().or(sub_cat_value.clone());
    let mut campaign = json!({
        "product_id": pid_id,
        "harga_idr": harga_idr as i64,
        "komisi_persen": komisi_persen,
        "komisi_idr": komisi_idr as i64,
        "total_sales": sales_res.unwrap_or(None).map(|v| v as i64).unwrap_or(0),
        "tren": if cstr("tren").is_empty() { if sstr("tren").is_empty() { "naik".to_string() } else { sstr("tren") } } else { cstr("tren") },
        "pertumbuhan_persen": ((growth_res.unwrap_or(None).unwrap_or(0.0) * 100.0).round() / 100.0),
        "analisis": analisis,
        "tingkat_keyakinan": if cstr("tingkat_keyakinan").is_empty() { if sstr("tingkat_keyakinan").is_empty() { "sedang".to_string() } else { sstr("tingkat_keyakinan") } } else { cstr("tingkat_keyakinan") },
        "market": if cstr("market").is_empty() { if sstr("market").is_empty() { "Indonesia".to_string() } else { sstr("market") } } else { cstr("market") },
        "periode": if cstr("periode").is_empty() { if sstr("periode").is_empty() { today.clone() } else { sstr("periode") } } else { cstr("periode") },
        "kategori": decision.category,
        "catatan": if cstr("catatan").is_empty() { sstr("catatan") } else { cstr("catatan") },
        "videos": videos,
    });
    if let Some(co) = campaign.as_object_mut() {
        if let Some(sf) = &sub_final {
            co.insert("subCategory".into(), Value::String(sf.clone()));
        }
        if let Some(rc) = &relevant_content_ids {
            if !rc.is_empty() {
                co.insert("relevantContentIds".into(), json!(rc));
            }
        }
    }
    let mut entry = json!({
        "product_id": pid_id,
        "campaign": campaign,
        "updatedAt": jsonutil::now_iso(),
    });
    if let Some(eo) = entry.as_object_mut() {
        let cpv = row.get("customProductView").cloned();
        if let Some(c) = cpv.filter(|c| c.is_object()) {
            eo.insert("customProductView".into(), c);
        }
    }
    Ok(NormalizeRowOk {
        item: entry,
        category: decision.category,
        auto_categorized: decision.auto_categorized,
        is_review: decision.category_source == "review",
    })
}

fn calculate_keyword_gap_score(demand: Option<f64>, supply: Option<f64>) -> Option<f64> {
    let (d, s) = (demand?, supply?);
    let raw = (d - s * 0.65).max(0.0);
    Some(((raw / 100.0) * 100.0 + 18.0).round().min(99.0))
}

/// Port parseIndonesianPriceRange().
fn parse_indonesian_price_range(text: &str) -> Result<(Option<f64>, Option<f64>), String> {
    if text.trim().is_empty() {
        return Ok((None, None));
    }
    let re_fx = regex::Regex::new(FOREIGN_CURRENCY_RE_STR).expect("re");
    if re_fx.is_match(text) {
        return Err(format!(
            "Mata uang asing tidak didukung (\"{}\"); gunakan Rupiah.",
            text
        ));
    }
    let re_split = regex::Regex::new(r"(?i)\s*(?:-|–|—|s\.?d\.?|sampai|to)\s*").expect("re");
    let parts: Vec<&str> = re_split.split(text).filter(|p| !p.trim().is_empty()).collect();
    if parts.len() == 2 {
        let a = parse_indonesian_number(&Value::String(parts[0].trim().to_string()), &NumOpts::new("Harga minimum").integer())?;
        let b = parse_indonesian_number(&Value::String(parts[1].trim().to_string()), &NumOpts::new("Harga maksimum").integer())?;
        return Ok((a, b));
    }
    let single = parse_indonesian_number(&Value::String(text.trim().to_string()), &NumOpts::new("Harga").integer())?;
    Ok((single, single))
}

/// Port extractLegacyItems().
fn extract_legacy_items(section: &str, raw_input: &str) -> (Vec<Value>, Vec<String>) {
    let trimmed = raw_input.trim().trim_start_matches('\u{FEFF}').to_string();
    if trimmed.is_empty() {
        return (vec![], vec!["Input kosong.".into()]);
    }

    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let safe_json_text = quote_large_json_integers(&trimmed);
        if let Ok(payload) = serde_json::from_str::<Value>(&safe_json_text) {
            if payload.is_string() || payload.is_number() {
                let (pid, _) = extract_product_id_strict(&payload);
                if !pid.is_empty() {
                    return (vec![json!({ "product_id": pid })], vec![]);
                }
            }
            let flat = flatten_json_records(&payload, section, 0);
            if !flat.is_empty() {
                return (flat, vec![]);
            }
        }
        // JSON gagal parse -> jatuh ke NDJSON/delimited (paritas catch TS)
    }

    let lines: Vec<String> = trimmed
        .split(|c| c == '\n' || c == '\r')
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();

    if !lines.is_empty()
        && lines
            .iter()
            .all(|l| l.strip_suffix(',').unwrap_or(l).trim_start().starts_with('{'))
    {
        let mut out: Vec<Value> = vec![];
        let mut errors: Vec<String> = vec![];
        for (i, line) in lines.iter().enumerate() {
            let clean = quote_large_json_integers(line.strip_suffix(',').unwrap_or(line));
            match serde_json::from_str::<Value>(&clean) {
                Ok(obj) if obj.is_object() => {
                    out.extend(flatten_json_records(&obj, section, 0));
                }
                Ok(_) => { /* array/scalar pada JSONL diabaikan (paritas TS) */ }
                Err(_) => errors.push(format!("Baris {}: JSONL tidak valid.", i + 1)),
            }
        }
        if !out.is_empty() || !errors.is_empty() {
            return (out, errors);
        }
    }

    if section == "keywords"
        && lines.len() == 1
        && lines[0].contains(',')
        && !lines[0].contains('|')
        && !lines[0].contains('\t')
    {
        return (
            lines[0]
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|k| json!({ "keyword": k }))
                .collect(),
            vec![],
        );
    }

    let mut items: Vec<Value> = vec![];
    for line in &lines {
        let delimiter = if line.contains('|') {
            '|'
        } else if line.contains('\t') {
            '\t'
        } else if line.contains(';') {
            ';'
        } else if line.contains(',') {
            ','
        } else {
            '\0'
        };

        let url_re = regex::Regex::new(r"(?i)^https?://").expect("re");
        let digits_re = regex::Regex::new(r"^\d{8,24}$").expect("re");
        if delimiter == '\0' && !url_re.is_match(line) && !digits_re.is_match(line) {
            return (
                vec![],
                vec![format!(
                    "Input tidak terstruktur untuk section {}. Gunakan JSON, JSONL, URL, atau baris berpemisah \"|\"/tab/koma.",
                    section
                )],
            );
        }

        let parts: Vec<String> = if delimiter != '\0' {
            line.split(delimiter).map(|s| s.trim().to_string()).collect()
        } else {
            vec![line.clone()]
        };

        let kv_re = regex::Regex::new(r"^[a-zA-Z0-9_]+\s*[:=]\s*.+").expect("re");
        let http_re = regex::Regex::new(r"(?i)^https?:").expect("re");
        let tiktok_re = regex::Regex::new(r"(?i)tiktok\.com").expect("re");

        if parts.iter().any(|p| kv_re.is_match(p) && !http_re.is_match(p)) {
            let mut row = Map::new();
            for (idx, p) in parts.iter().enumerate() {
                if kv_re.is_match(p) && !http_re.is_match(p) {
                    if let Some(c) = regex::Regex::new(r"^([a-zA-Z0-9_]+)\s*[:=]\s*(.+)$")
                        .expect("re")
                        .captures(p)
                    {
                        row.insert(c[1].trim().to_string(), Value::String(c[2].trim().to_string()));
                        continue;
                    }
                }
                if tiktok_re.is_match(p) {
                    row.insert("tiktokUrl".into(), Value::String(p.clone()));
                } else {
                    row.insert(format!("col_{}", idx + 1), Value::String(p.clone()));
                }
            }
            items.push(Value::Object(row));
        } else {
            let mut row = Map::new();
            for (idx, p) in parts.iter().enumerate() {
                row.insert(format!("col_{}", idx + 1), Value::String(p.clone()));
            }
            items.push(Value::Object(row));
        }
    }

    (items, vec![])
}

/// Port validateCatalogJsonFallback() — validator TypeScript ketat.
pub fn validate_catalog_json_fallback(section: &str, raw_json: &str) -> ValidationResult {
    let (raw_items, parse_errors) = extract_legacy_items(section, raw_json);
    if raw_items.is_empty() {
        return ValidationResult {
            ok: false,
            items: vec![],
            errors: if !parse_errors.is_empty() {
                parse_errors
            } else {
                vec![format!(
                    "Input harus berupa JSON, URL, atau tabel valid untuk section {}.",
                    section
                )]
            },
            stats: Value::Null,
            engine: "typescript".into(),
        };
    }

    if raw_items.len() > 1000 {
        return ValidationResult {
            ok: false,
            items: vec![],
            errors: vec![format!(
                "Jumlah baris ({}) melebihi batas maksimal 1000 per impor.",
                raw_items.len()
            )],
            stats: Value::Null,
            engine: "typescript".into(),
        };
    }

    let state_nodes: Vec<crate::types::CategoryNode> = Vec::new();
    let mut out: Vec<Value> = vec![];
    let mut errors: Vec<String> = parse_errors.clone();
    let mut detected: Map<String, Value> = Map::new();
    let mut auto_categorized_count = 0usize;
    let mut review_categories = 0usize;

    for (idx, raw_obj) in raw_items.iter().enumerate() {
        match normalize_mapped_row(&state_nodes, section, raw_obj, idx + 1) {
            Ok(res) => {
                if res.is_review {
                    review_categories += 1;
                    errors.push(format!(
                        "Baris #{}: Kategori ditandai {} (Kategori tidak dikenali).",
                        idx + 1,
                        REVIEW_CATEGORY_LABEL
                    ));
                }
                if res.auto_categorized {
                    auto_categorized_count += 1;
                }
                let next = detected
                    .get(&res.category)
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    + 1;
                detected.insert(res.category.clone(), Value::from(next));
                out.push(res.item);
            }
            Err(row_errors) => {
                for e in row_errors {
                    errors.push(format!("Baris #{}: {}", idx + 1, e));
                }
            }
        }
    }

    let out_len = out.len();
    ValidationResult {
        ok: out_len > 0,
        items: out,
        errors,
        stats: json!({
            "total": out_len,
            "enriched": 0,
            "tiktokVerified": 0,
            "shopVerified": 0,
            "autoCategorized": auto_categorized_count,
            "reviewCategories": review_categories,
            "detectedCategories": Value::Object(detected),
        }),
        engine: "typescript".into(),
    }
}

// ============================================================
// KATALOG — port upsertCatalogItems / deleteCatalogItem
// ============================================================

fn resolve_category_ids(item: &mut Value, nodes: &[crate::types::CategoryNode]) {
    // Isi categoryId/subcategoryId bila belum ada (paritas migrasi legacy TS).
    let has_cid = item
        .get("categoryId")
        .and_then(|x| x.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if has_cid {
        return;
    }
    let category = item
        .get("category")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if category.is_empty() {
        return;
    }
    let sub = item
        .get("subCategory")
        .or_else(|| item.get("subcategory"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let resolved = taxonomy::resolve_category_in_tree(&category, sub.as_deref(), nodes);
    if resolved.matched {
        if let Some(cid) = resolved.category_id {
            jsonutil::set_str(item, "categoryId", &cid);
            if let Some(sid) = resolved.subcategory_id {
                jsonutil::set_str(item, "subcategoryId", &sid);
            }
        }
    }
}

/// Port upsertCatalogItems() -> {syncVersion, count}.
pub fn upsert_catalog_items(
    app: &AppState,
    section: &str,
    items: Vec<Value>,
    engine: &str,
    action: &str,
) -> Result<Value, ApiError> {
    let items_len = items.len();
    let section_owned = section.to_string();
    let engine_owned = engine.to_string();
    let action_owned = action.to_string();

    store::mutate_store(
        app,
        json!({ "type": "catalog_updated", "section": section_owned }),
        move |state| {
            let nodes: Vec<crate::types::CategoryNode> = state
                .get("categories")
                .and_then(|c| c.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|n| serde_json::from_value(n.clone()).ok())
                        .collect()
                })
                .unwrap_or_default();

            if section_owned == "content" {
                let auto_cat_count = items
                    .iter()
                    .filter(|i| i.get("autoCategorized").and_then(|x| x.as_bool()).unwrap_or(false))
                    .count();
                let products: Vec<Value> = state
                    .get("products")
                    .and_then(|p| p.as_array())
                    .cloned()
                    .unwrap_or_default();
                for raw_item in items {
                    let mut item = raw_item.clone();
                    let product_id = item.get("productId").and_then(|x| x.as_str()).unwrap_or("");
                    let mut ref_price: Option<f64> = None;
                    if !product_id.is_empty() {
                        if let Some(prod) = products
                            .iter()
                            .find(|p| jsonutil::get_str_or(p, "id", "") == product_id)
                        {
                            ref_price = prod.get("price").and_then(|x| x.as_f64());
                        }
                        if ref_price.is_none() {
                            ref_price = state
                                .get("productViewRecords")
                                .and_then(|r| r.get(product_id))
                                .and_then(|r| r.get("campaign"))
                                .and_then(|c| c.get("harga_idr"))
                                .and_then(|x| x.as_f64());
                        }
                    }

                    // estimatedGmv fallback (paritas TS upsert content)
                    let eg = item.get("estimatedGmv").and_then(|x| x.as_f64());
                    let sales = item.get("sales").and_then(|x| x.as_f64()).unwrap_or(0.0);
                    let new_gmv: Option<f64> = if eg.map(|v| v > 0.0).unwrap_or(false) {
                        eg
                    } else if sales > 0.0 && ref_price.map(|r| r > 0.0).unwrap_or(false) {
                        Some(sales * ref_price.unwrap_or(0.0))
                    } else {
                        item.get("estimatedGmv")
                            .and_then(|x| x.as_f64())
                            .filter(|v| v.is_finite())
                    };
                    let shop_verified = item.get("shopVerified").map(js_truthy).unwrap_or(false);
                    if let Some(o) = item.as_object_mut() {
                        o.insert(
                            "estimatedGmv".into(),
                            new_gmv.map(|v| Value::from(v as i64)).unwrap_or(Value::Null),
                        );
                        o.insert("shopVerified".into(), Value::Bool(shop_verified));
                    }
                    resolve_category_ids(&mut item, &nodes);

                    let videos = state.get_mut("videos").and_then(|v| v.as_array_mut());
                    if let Some(arr) = videos {
                        let id = jsonutil::get_str_or(&item, "id", "");
                        if let Some(pos) = arr.iter().position(|v| jsonutil::get_str_or(v, "id", "") == id) {
                            arr[pos] = item;
                        } else {
                            arr.insert(0, item);
                        }
                    }
                }
                let suffix = if auto_cat_count > 0 {
                    format!(" ({} auto-kategori)", auto_cat_count)
                } else {
                    String::new()
                };
                add_sync_log(
                    state,
                    json!({
                        "section": "content",
                        "action": action_owned,
                        "summary": format!("Sinkron {} Trending Content{}", items_len, suffix),
                        "count": items_len,
                        "engine": engine_owned,
                    }),
                );
            } else if section_owned == "products" {
                for mut item in items {
                    resolve_category_ids(&mut item, &nodes);
                    if let Some(arr) = state.get_mut("products").and_then(|v| v.as_array_mut()) {
                        let id = jsonutil::get_str_or(&item, "id", "");
                        if let Some(pos) = arr.iter().position(|p| jsonutil::get_str_or(p, "id", "") == id) {
                            arr[pos] = item;
                        } else {
                            arr.insert(0, item);
                        }
                    }
                }
                add_sync_log(
                    state,
                    json!({
                        "section": "products",
                        "action": action_owned,
                        "summary": format!("Sinkron {} Trending Products", items_len),
                        "count": items_len,
                        "engine": engine_owned,
                    }),
                );
            } else if section_owned == "keywords" {
                for mut item in items {
                    resolve_category_ids(&mut item, &nodes);
                    if let Some(arr) = state.get_mut("keywords").and_then(|v| v.as_array_mut()) {
                        let id = jsonutil::get_str_or(&item, "id", "");
                        if let Some(pos) = arr.iter().position(|k| jsonutil::get_str_or(k, "id", "") == id) {
                            arr[pos] = item;
                        } else {
                            arr.insert(0, item);
                        }
                    }
                }
                add_sync_log(
                    state,
                    json!({
                        "section": "keywords",
                        "action": action_owned,
                        "summary": format!("Sinkron {} Keyword Volume", items_len),
                        "count": items_len,
                        "engine": engine_owned,
                    }),
                );
            } else if section_owned == "product-view" {
                for entry in items {
                    let pid = entry
                        .get("product_id")
                        .or_else(|| entry.get("productId"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let mut record = entry.clone();
                    if let Some(ro) = record.as_object_mut() {
                        if !ro.contains_key("customProductView") {
                            if let Some(existing) = state
                                .get("productViewRecords")
                                .and_then(|r| r.get(&pid))
                                .and_then(|e| e.get("customProductView"))
                            {
                                ro.insert("customProductView".into(), existing.clone());
                            }
                        }
                    }
                    if let Some(o) = state.as_object_mut() {
                        let records = o
                            .entry("productViewRecords".to_string())
                            .or_insert_with(|| json!({}));
                        if let Some(rro) = records.as_object_mut() {
                            rro.insert(pid, record);
                        }
                    }
                }
                add_sync_log(
                    state,
                    json!({
                        "section": "product-view",
                        "action": action_owned,
                        "summary": format!("Sinkron {} Product View & Relevansi Konten", items_len),
                        "count": items_len,
                        "engine": engine_owned,
                    }),
                );
            }
        },
    )?;

    let state = store::load_store(app)?;
    Ok(json!({
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
        "count": items_len,
    }))
}

/// Hapus file thumbnail lokal (driver 'local') bila key tidak dipakai lagi —
/// port best-effort getThumbnailStorage().delete() di deleteCatalogItem.
fn delete_local_thumbnail_files(key: &str) {
    let driver = std::env::var("KATALIS_THUMB_DRIVER")
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    if driver == "gcs" || driver == "s3" {
        return; // driver remote tidak didukung di Rust (best-effort diabaikan)
    }
    let dir = std::env::var("KATALIS_THUMB_LOCAL_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."))
                .join(".data")
                .join("thumbs")
        });
    let base = std::path::Path::new(key)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if base.is_empty() {
        return;
    }
    let _ = std::fs::remove_file(dir.join(&base));
    let sm = format!("{}-sm.webp", base.trim_end_matches(".webp"));
    let _ = std::fs::remove_file(dir.join(sm));
}

/// Port deleteCatalogItem() -> true bila terhapus.
pub fn delete_catalog_item(app: &AppState, section: &str, id: &str) -> Result<bool, ApiError> {
    let section_owned = section.to_string();
    let id_owned = id.to_string();
    let mut thumb_to_delete: Option<String> = None;

    let removed = store::mutate_store(
        app,
        json!({ "type": "catalog_updated", "section": section_owned }),
        |state| {
            let mut removed = false;
            if section_owned == "content" {
                if let Some(arr) = state.get_mut("videos").and_then(|v| v.as_array_mut()) {
                    let before = arr.len();
                    let target = arr
                        .iter()
                        .find(|v| jsonutil::get_str_or(v, "id", "") == id_owned)
                        .cloned();
                    arr.retain(|v| jsonutil::get_str_or(v, "id", "") != id_owned);
                    removed = arr.len() < before;
                    if let Some(t) = target {
                        if let Some(key) = t.get("thumbnailKey").and_then(|x| x.as_str()) {
                            let still_used = state
                                .get("videos")
                                .and_then(|v| v.as_array())
                                .map(|a| a.iter().any(|v| jsonutil::get_str_or(v, "thumbnailKey", "") == key))
                                .unwrap_or(false)
                                || state
                                    .get("products")
                                    .and_then(|p| p.as_array())
                                    .map(|a| a.iter().any(|p| jsonutil::get_str_or(p, "thumbnailKey", "") == key))
                                    .unwrap_or(false);
                            if !still_used {
                                thumb_to_delete = Some(key.to_string());
                            }
                        }
                    }
                }
            } else if section_owned == "products" {
                if let Some(arr) = state.get_mut("products").and_then(|v| v.as_array_mut()) {
                    let before = arr.len();
                    arr.retain(|p| jsonutil::get_str_or(p, "id", "") != id_owned);
                    removed = arr.len() < before;
                }
            } else if section_owned == "keywords" {
                if let Some(arr) = state.get_mut("keywords").and_then(|v| v.as_array_mut()) {
                    let before = arr.len();
                    arr.retain(|k| jsonutil::get_str_or(k, "id", "") != id_owned);
                    removed = arr.len() < before;
                }
            } else if section_owned == "product-view" {
                if let Some(o) = state.as_object_mut() {
                    if let Some(records) = o.get_mut("productViewRecords").and_then(|r| r.as_object_mut()) {
                        if records.contains_key(&id_owned) {
                            records.remove(&id_owned);
                            removed = true;
                        }
                    }
                }
            }
            if removed {
                add_sync_log(
                    state,
                    json!({
                        "section": section_owned,
                        "action": "delete",
                        "summary": format!("Hapus item {} dari {}", id_owned, section_owned),
                        "count": 1,
                        "engine": "typescript",
                    }),
                );
            }
            removed
        },
    )?;

    if removed {
        if let Some(key) = &thumb_to_delete {
            // fire-and-forget di TS; best-effort lokal di Rust
            delete_local_thumbnail_files(key);
        }
    }
    Ok(removed)
}

// ============================================================
// KATEGORI — port createCategoryNode / updateCategoryNode /
// mergeCategoryNodes / deleteCategoryNode
// ============================================================

fn cat_parent_id(node: &Value) -> Option<&str> {
    node.get("parentId").and_then(|x| x.as_str())
}

fn cat_name(node: &Value) -> &str {
    jsonutil::get_str_or(node, "name", "")
}

/// Port createCategoryNode().
pub fn create_category_node(app: &AppState, input: &Value, actor: &str) -> Result<Value, ApiError> {
    let clean_name = sanitize_category_label(input.get("name").and_then(|x| x.as_str()).unwrap_or(""));
    if clean_name.chars().count() < 2 {
        return Err(err_at(400, "Nama kategori minimal 2 karakter."));
    }
    if clean_name.to_lowercase() == REVIEW_CATEGORY_LABEL.to_lowercase() || clean_name.to_lowercase() == "review" {
        return Err(err_at(
            400,
            "Nama kategori tersebut dicadangkan untuk antrean tinjauan.",
        ));
    }

    let parent_id = input
        .get("parentId")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let state = store::load_store(app)?;
    let categories = categories_array(&state);

    let mut parent_node: Option<&Value> = None;
    if let Some(pid) = &parent_id {
        parent_node = categories.iter().find(|c| jsonutil::get_str_or(c, "id", "") == pid);
        if parent_node.is_none() {
            return Err(err_at(404, "Kategori induk tidak ditemukan."));
        }
        if parent_node.and_then(cat_parent_id).is_some() {
            return Err(err_at(
                400,
                "Maksimal kedalaman kategori adalah 2 tingkat (Utama -> Subkategori).",
            ));
        }
    }

    let dup = categories.iter().find(|c| {
        cat_parent_id(c).map(|s| s.to_string()) == parent_id.clone()
            && cat_name(c).trim().to_lowercase() == clean_name.to_lowercase()
    });
    if let Some(d) = dup {
        return Err(err_at(
            409,
            &format!("Kategori \"{}\" sudah ada pada tingkat yang sama.", cat_name(d)),
        ));
    }

    let alias_dup = categories.iter().find(|c| {
        cat_parent_id(c).map(|s| s.to_string()) == parent_id.clone()
            && c.get("aliases")
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| a.as_str())
                        .any(|alias| alias.trim().to_lowercase() == clean_name.to_lowercase())
                })
                .unwrap_or(false)
    });
    if let Some(ad) = alias_dup {
        return Err(err_at(
            409,
            &format!(
                "\"{}\" adalah alias dari kategori \"{}\". Gunakan kategori yang sudah ada.",
                clean_name,
                cat_name(ad)
            ),
        ));
    }

    let base_slug = taxonomy::slugify_category(&clean_name);
    let mut slug = base_slug.clone();
    let mut suffix = 2usize;
    loop {
        let taken = categories.iter().any(|c| {
            cat_parent_id(c).map(|s| s.to_string()) == parent_id.clone()
                && jsonutil::get_str_or(c, "slug", "") == slug
        });
        if !taken {
            break;
        }
        slug = format!("{}-{}", base_slug.chars().take(52).collect::<String>(), suffix);
        suffix += 1;
    }

    let max_sort = categories
        .iter()
        .filter(|c| cat_parent_id(c).map(|s| s.to_string()) == parent_id.clone())
        .filter_map(|c| c.get("sortOrder").and_then(|x| x.as_i64()))
        .max()
        .unwrap_or(0);

    let now_iso = jsonutil::now_iso();
    let status = input
        .get("status")
        .and_then(|x| x.as_str())
        .unwrap_or("active")
        .to_string();
    let is_auto_created = input.get("isAutoCreated").and_then(|x| x.as_bool()).unwrap_or(false);
    let id_prefix = if parent_id.is_some() { "sub" } else { "cat" };
    let node_id = new_node_id(id_prefix, 2);

    let visual_key = input
        .get("visualKey")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .or_else(|| parent_node.and_then(|p| p.get("visualKey")).and_then(|x| x.as_str()).map(String::from))
        .unwrap_or_else(|| "video_skincare".into());

    let node = json!({
        "id": node_id,
        "parentId": parent_id.clone().map(Value::String).unwrap_or(Value::Null),
        "name": clean_name,
        "slug": slug,
        "sortOrder": input.get("sortOrder").and_then(|x| x.as_i64()).unwrap_or(max_sort + 10),
        "isActive": status != "hidden",
        "status": status,
        "source": if is_auto_created { "auto" } else { "admin" },
        "isAutoCreated": is_auto_created,
        "visualKey": visual_key,
        "aliases": input.get("aliases").and_then(|x| x.as_array()).cloned().unwrap_or_default(),
        "createdAt": now_iso,
        "updatedAt": now_iso,
    });

    let node_id_c = jsonutil::get_str_or(&node, "id", "").to_string();
    let node_name = jsonutil::get_str_or(&node, "name", "").to_string();
    let is_sub = parent_id.is_some();
    let actor_owned = actor.to_string();
    let node_for_closure = node.clone();

    store::mutate_store(
        app,
        json!({
            "type": "catalog_updated",
            "section": "categories",
            "scope": "categories",
            "ids": [node_id_c],
        }),
        move |state| {
            if let Some(arr) = categories_array_mut(state) {
                arr.push(node_for_closure.clone());
            }
            add_sync_log(
                state,
                json!({
                    "section": "categories",
                    "action": "create",
                    "actor": actor_owned,
                    "targetId": node_id_c,
                    "result": "success",
                    "summary": format!("Tambah {} \"{}\"", if is_sub { "subkategori" } else { "kategori" }, node_name),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
        },
    )?;

    let state = store::load_store(app)?;
    Ok(json!({
        "category": node,
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
    }))
}

/// Port updateCategoryNode().
pub fn update_category_node(app: &AppState, id: &str, patch: &Value, actor: &str) -> Result<Value, ApiError> {
    let state = store::load_store(app)?;
    let categories = categories_array(&state);
    let Some(target_pos) = categories.iter().position(|c| jsonutil::get_str_or(c, "id", "") == id) else {
        return Err(err_at(404, "Kategori tidak ditemukan."));
    };
    let target = categories[target_pos].clone();
    let now_iso = jsonutil::now_iso();
    let mut renamed = false;
    let old_name = cat_name(&target).to_string();
    let mut updated = target.clone();

    // name
    if let Some(name) = patch.get("name").and_then(|x| x.as_str()) {
        let clean_name = sanitize_category_label(name);
        if clean_name.chars().count() < 2 {
            return Err(err_at(400, "Nama kategori minimal 2 karakter."));
        }
        let dup = categories.iter().find(|c| {
            jsonutil::get_str_or(c, "id", "") != id
                && cat_parent_id(c).map(|s| s.to_string()) == cat_parent_id(&updated).map(|s| s.to_string())
                && cat_name(c).trim().to_lowercase() == clean_name.to_lowercase()
        });
        if let Some(d) = dup {
            return Err(err_at(
                409,
                &format!("Nama kategori \"{}\" sudah digunakan di tingkat yang sama.", cat_name(d)),
            ));
        }
        if old_name != clean_name {
            jsonutil::set_str(&mut updated, "name", &clean_name);
            renamed = true;
        }
    }

    // moveDirection / sortOrder (swap sibling bila moveDirection)
    let mut sibling_swap: Option<(String, i64)> = None;
    let move_direction = patch.get("moveDirection").and_then(|x| x.as_str());
    if move_direction == Some("up") || move_direction == Some("down") {
        let dir_up = move_direction == Some("up");
        let mut siblings: Vec<Value> = categories
            .iter()
            .filter(|c| {
                cat_parent_id(c).map(|s| s.to_string()) == cat_parent_id(&updated).map(|s| s.to_string())
            })
            .cloned()
            .collect();
        siblings.sort_by(|a, b| {
            let sa = a.get("sortOrder").and_then(|x| x.as_i64()).unwrap_or(0);
            let sb = b.get("sortOrder").and_then(|x| x.as_i64()).unwrap_or(0);
            sa.cmp(&sb).then_with(|| cat_name(a).cmp(cat_name(b)))
        });
        if let Some(idx) = siblings.iter().position(|c| jsonutil::get_str_or(c, "id", "") == id) {
            let swap_idx = if dir_up { idx as i64 - 1 } else { idx as i64 + 1 };
            if swap_idx >= 0 && (swap_idx as usize) < siblings.len() {
                let other = siblings[swap_idx as usize].clone();
                let temp_order = updated.get("sortOrder").and_then(|x| x.as_i64()).unwrap_or(0);
                let other_order = other.get("sortOrder").and_then(|x| x.as_i64()).unwrap_or(0);
                let new_target_order = if other_order == temp_order {
                    if dir_up {
                        temp_order - 1
                    } else {
                        temp_order + 1
                    }
                } else {
                    other_order
                };
                jsonutil::set_i64(&mut updated, "sortOrder", new_target_order);
                sibling_swap = Some((jsonutil::get_str_or(&other, "id", "").to_string(), temp_order));
            }
        }
    } else if let Some(sort_order) = patch.get("sortOrder").and_then(|x| x.as_i64()) {
        jsonutil::set_i64(&mut updated, "sortOrder", sort_order);
    }

    if let Some(status) = patch.get("status").and_then(|x| x.as_str()) {
        jsonutil::set_str(&mut updated, "status", status);
        if let Some(o) = updated.as_object_mut() {
            o.insert("isActive".into(), Value::Bool(status == "active"));
        }
    }
    if let Some(is_active) = patch.get("isActive").and_then(|x| x.as_bool()) {
        if let Some(o) = updated.as_object_mut() {
            o.insert("isActive".into(), Value::Bool(is_active));
        }
        if patch.get("status").and_then(|x| x.as_str()).is_none() {
            jsonutil::set_str(&mut updated, "status", if is_active { "active" } else { "hidden" });
        }
    }
    jsonutil::set_str(&mut updated, "updatedAt", &now_iso);

    let target_id = id.to_string();
    let target_name = cat_name(&updated).to_string();
    let target_status = jsonutil::get_str_or(&updated, "status", "active").to_string();
    let updated_c = updated.clone();
    let actor_owned = actor.to_string();
    let renamed_c = renamed;
    let old_name_c = old_name.clone();
    let top_level = cat_parent_id(&updated).is_none();
    let now_c = now_iso.clone();

    store::mutate_store(
        app,
        json!({
            "type": "catalog_updated",
            "section": "categories",
            "scope": "categories",
            "ids": [target_id],
        }),
        move |state| {
            if renamed_c {
                propagate_category_rename(state, &target_id, &old_name_c, &target_name, top_level);
            }
            if let Some(arr) = categories_array_mut(state) {
                if let Some(pos) = arr.iter().position(|c| jsonutil::get_str_or(c, "id", "") == target_id) {
                    arr[pos] = updated_c.clone();
                }
                if let Some((other_id, other_order)) = sibling_swap {
                    if let Some(pos) = arr.iter().position(|c| jsonutil::get_str_or(c, "id", "") == other_id) {
                        jsonutil::set_i64(&mut arr[pos], "sortOrder", other_order);
                        jsonutil::set_str(&mut arr[pos], "updatedAt", &now_c);
                    }
                }
            }
            add_sync_log(
                state,
                json!({
                    "section": "categories",
                    "action": "update",
                    "actor": actor_owned,
                    "targetId": target_id,
                    "result": "success",
                    "summary": format!("Perbarui kategori \"{}\" ({})", target_name, target_status),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
        },
    )?;

    let state = store::load_store(app)?;
    Ok(json!({
        "category": updated,
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
    }))
}

fn is_top_level(node: &Value) -> bool {
    cat_parent_id(node).is_none()
}

fn finish_update_node(
    _app: &AppState,
    _updated: &Value,
    _renamed: bool,
    _old_name: &str,
    _patch: &Value,
) -> Result<(), ApiError> {
    Ok(())
}

fn lower_eq(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Propagasi rename kategori ke videos/products/keywords/productViewRecords
/// (port blok rename di updateCategoryNode).
fn propagate_category_rename(state: &mut Value, target_id: &str, old_name: &str, new_name: &str, top_level: bool) {
    if top_level {
        for key in ["videos", "products", "keywords"] {
            if let Some(arr) = state.get_mut(key).and_then(|x| x.as_array_mut()) {
                for item in arr.iter_mut() {
                    let cid = jsonutil::get_str_or(item, "categoryId", "");
                    let cat = jsonutil::get_str_or(item, "category", "");
                    if cid == target_id || lower_eq(&cat, old_name) {
                        jsonutil::set_str(item, "category", new_name);
                        jsonutil::set_str(item, "categoryId", target_id);
                    }
                }
            }
        }
        if let Some(records) = state.get_mut("productViewRecords").and_then(|x| x.as_object_mut()) {
            for (_k, pv) in records.iter_mut() {
                if let Some(c) = pv.get_mut("campaign") {
                    let kat = jsonutil::get_str_or(c, "kategori", "");
                    if lower_eq(&kat, old_name) {
                        jsonutil::set_str(c, "kategori", new_name);
                    }
                }
            }
        }
    } else {
        for key in ["videos", "products", "keywords"] {
            if let Some(arr) = state.get_mut(key).and_then(|x| x.as_array_mut()) {
                for item in arr.iter_mut() {
                    let sid = jsonutil::get_str_or(item, "subcategoryId", "");
                    let sub = item
                        .get("subCategory")
                        .or_else(|| item.get("subcategory"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    if sid == target_id || lower_eq(sub, old_name) {
                        jsonutil::set_str(item, "subCategory", new_name);
                        if key == "products" {
                            jsonutil::set_str(item, "subcategory", new_name);
                        }
                        jsonutil::set_str(item, "subcategoryId", target_id);
                    }
                }
            }
        }
    }
}

/// Port mergeCategoryNodes().
pub fn merge_category_nodes(app: &AppState, input: &Value, actor: &str) -> Result<Value, ApiError> {
    let source_id = input.get("sourceId").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let target_id = input.get("targetId").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if source_id == target_id {
        return Err(err_at(400, "Kategori sumber dan tujuan tidak boleh sama."));
    }

    let state = store::load_store(app)?;
    let categories = categories_array(&state);
    let source = categories
        .iter()
        .find(|c| jsonutil::get_str_or(c, "id", "") == source_id)
        .cloned();
    let target = categories
        .iter()
        .find(|c| jsonutil::get_str_or(c, "id", "") == target_id)
        .cloned();
    let (Some(source), Some(target)) = (source, target) else {
        return Err(err_at(404, "Kategori sumber atau tujuan tidak ditemukan."));
    };

    let source_name = cat_name(&source).to_string();
    let target_name = cat_name(&target).to_string();
    let source_parent = cat_parent_id(&source).map(|s| s.to_string());
    let target_parent = cat_parent_id(&target).map(|s| s.to_string());
    let is_source_main = source_parent.is_none();
    let is_target_main = target_parent.is_none();
    let target_parent_node = target_parent
        .as_deref()
        .and_then(|pid| categories.iter().find(|c| jsonutil::get_str_or(c, "id", "") == pid))
        .cloned();

    let target_id_c = target_id.clone();
    let moved_count = store::mutate_store(
        app,
        json!({
            "type": "catalog_updated",
            "section": "categories",
            "scope": "categories",
            "ids": [target_id_c],
        }),
        move |state| {
            let mut moved_count = 0usize;
            let target_id = target_id_c.clone();
            let target_parent_name = target_parent_node
                .as_ref()
                .map(|n| cat_name(n).to_string())
                .unwrap_or_else(|| target_name.clone());
            let target_parent_id_v = target_parent_node
                .as_ref()
                .and_then(|n| n.get("id"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());

            // Re-parent subkategori source (dedup nama) bila kedua utama.
            if is_source_main && is_target_main {
                let child_subs: Vec<Value> = categories_array(state)
                    .into_iter()
                    .filter(|c| cat_parent_id(c) == Some(source_id.as_str()))
                    .collect();
                for sub in child_subs {
                    let sub_id = jsonutil::get_str_or(&sub, "id", "").to_string();
                    let sub_name = cat_name(&sub).to_string();
                    let sibling = categories_array(state).into_iter().find(|c| {
                        cat_parent_id(c) == Some(target_id.as_str())
                            && lower_eq(cat_name(c), &sub_name)
                    });
                    if let Some(sibling) = sibling {
                        let sib_id = jsonutil::get_str_or(&sibling, "id", "").to_string();
                        for key in ["videos", "products", "keywords"] {
                            if let Some(arr) = state.get_mut(key).and_then(|x| x.as_array_mut()) {
                                for item in arr.iter_mut() {
                                    if jsonutil::get_str_or(item, "subcategoryId", "") == sub_id {
                                        jsonutil::set_str(item, "subcategoryId", &sib_id);
                                    }
                                }
                            }
                        }
                        if let Some(arr) = categories_array_mut(state) {
                            arr.retain(|c| jsonutil::get_str_or(c, "id", "") != sub_id);
                        }
                    } else {
                        if let Some(arr) = categories_array_mut(state) {
                            if let Some(pos) =
                                arr.iter().position(|c| jsonutil::get_str_or(c, "id", "") == sub_id)
                            {
                                arr[pos]
                                    .as_object_mut()
                                    .map(|o| o.insert("parentId".into(), Value::String(target_id.clone())));
                            }
                        }
                    }
                }
            }

            // videos
            if let Some(arr) = state.get_mut("videos").and_then(|x| x.as_array_mut()) {
                for v in arr.iter_mut() {
                    let vid = jsonutil::get_str_or(v, "categoryId", "");
                    let vcat = jsonutil::get_str_or(v, "category", "");
                    let vsub_id = jsonutil::get_str_or(v, "subcategoryId", "");
                    let vsub = jsonutil::get_str_or(v, "subCategory", "");
                    if is_source_main {
                        if vid == source_id || lower_eq(&vcat, &source_name) {
                            jsonutil::set_str(
                                v,
                                "category",
                                if is_target_main { &target_name } else { &target_parent_name },
                            );
                            jsonutil::set_str(
                                v,
                                "categoryId",
                                if is_target_main {
                                    &target_id
                                } else {
                                    target_parent_id_v.as_deref().unwrap_or(&target_id)
                                },
                            );
                            if !is_target_main {
                                jsonutil::set_str(v, "subCategory", &target_name);
                                jsonutil::set_str(v, "subcategoryId", &target_id);
                            }
                            moved_count += 1;
                        }
                    } else if vsub_id == source_id || lower_eq(&vsub, &source_name) {
                        if is_target_main {
                            jsonutil::set_str(v, "category", &target_name);
                            jsonutil::set_str(v, "categoryId", &target_id);
                            if let Some(o) = v.as_object_mut() {
                                o.remove("subCategory");
                                o.remove("subcategoryId");
                            }
                        } else {
                            jsonutil::set_str(v, "subCategory", &target_name);
                            jsonutil::set_str(v, "subcategoryId", &target_id);
                            if let Some(tpi) = &target_parent_id_v {
                                jsonutil::set_str(v, "category", &target_parent_name);
                                jsonutil::set_str(v, "categoryId", tpi);
                            }
                        }
                        moved_count += 1;
                    }
                }
            }

            // products
            if let Some(arr) = state.get_mut("products").and_then(|x| x.as_array_mut()) {
                for p in arr.iter_mut() {
                    let pid = jsonutil::get_str_or(p, "categoryId", "");
                    let pcat = jsonutil::get_str_or(p, "category", "");
                    let psub_id = jsonutil::get_str_or(p, "subcategoryId", "");
                    let psub = jsonutil::get_str_or(p, "subCategory", "");
                    let psub2 = jsonutil::get_str_or(p, "subcategory", "");
                    if is_source_main {
                        if pid == source_id || lower_eq(&pcat, &source_name) {
                            jsonutil::set_str(
                                p,
                                "category",
                                if is_target_main { &target_name } else { &target_parent_name },
                            );
                            jsonutil::set_str(
                                p,
                                "categoryId",
                                if is_target_main {
                                    &target_id
                                } else {
                                    target_parent_id_v.as_deref().unwrap_or(&target_id)
                                },
                            );
                            if !is_target_main {
                                jsonutil::set_str(p, "subCategory", &target_name);
                                jsonutil::set_str(p, "subcategory", &target_name);
                                jsonutil::set_str(p, "subcategoryId", &target_id);
                            }
                            moved_count += 1;
                        }
                    } else if psub_id == source_id || lower_eq(&psub, &source_name) || lower_eq(&psub2, &source_name)
                    {
                        if is_target_main {
                            jsonutil::set_str(p, "category", &target_name);
                            jsonutil::set_str(p, "categoryId", &target_id);
                            jsonutil::set_str(p, "subcategory", "General");
                            if let Some(o) = p.as_object_mut() {
                                o.remove("subCategory");
                                o.remove("subcategoryId");
                            }
                        } else {
                            jsonutil::set_str(p, "subCategory", &target_name);
                            jsonutil::set_str(p, "subcategory", &target_name);
                            jsonutil::set_str(p, "subcategoryId", &target_id);
                            if let Some(tpi) = &target_parent_id_v {
                                jsonutil::set_str(p, "category", &target_parent_name);
                                jsonutil::set_str(p, "categoryId", tpi);
                            }
                        }
                        moved_count += 1;
                    }
                }
            }

            // keywords
            if let Some(arr) = state.get_mut("keywords").and_then(|x| x.as_array_mut()) {
                for k in arr.iter_mut() {
                    let kid = jsonutil::get_str_or(k, "categoryId", "");
                    let kcat = jsonutil::get_str_or(k, "category", "");
                    let ksub_id = jsonutil::get_str_or(k, "subcategoryId", "");
                    let ksub = jsonutil::get_str_or(k, "subCategory", "");
                    if is_source_main {
                        if kid == source_id || lower_eq(&kcat, &source_name) {
                            jsonutil::set_str(
                                k,
                                "category",
                                if is_target_main { &target_name } else { &target_parent_name },
                            );
                            jsonutil::set_str(
                                k,
                                "categoryId",
                                if is_target_main {
                                    &target_id
                                } else {
                                    target_parent_id_v.as_deref().unwrap_or(&target_id)
                                },
                            );
                            moved_count += 1;
                        }
                    } else if ksub_id == source_id || lower_eq(&ksub, &source_name) {
                        if is_target_main {
                            if let Some(o) = k.as_object_mut() {
                                o.remove("subCategory");
                                o.remove("subcategoryId");
                            }
                            jsonutil::set_str(k, "category", &target_name);
                            jsonutil::set_str(k, "categoryId", &target_id);
                        } else {
                            jsonutil::set_str(k, "subCategory", &target_name);
                            jsonutil::set_str(k, "subcategoryId", &target_id);
                            if let Some(tpi) = &target_parent_id_v {
                                jsonutil::set_str(k, "category", &target_parent_name);
                                jsonutil::set_str(k, "categoryId", tpi);
                            }
                        }
                        moved_count += 1;
                    }
                }
            }

            // productViewRecords
            if is_source_main {
                if let Some(records) = state.get_mut("productViewRecords").and_then(|x| x.as_object_mut()) {
                    for (_k, pv) in records.iter_mut() {
                        if let Some(c) = pv.get_mut("campaign") {
                            let kat = jsonutil::get_str_or(c, "kategori", "");
                            if lower_eq(&kat, &source_name) {
                                jsonutil::set_str(
                                    c,
                                    "kategori",
                                    if is_target_main { &target_name } else { &target_parent_name },
                                );
                            }
                        }
                    }
                }
            }

            // alias di target
            if let Some(arr) = categories_array_mut(state) {
                if let Some(pos) = arr.iter().position(|c| jsonutil::get_str_or(c, "id", "") == target_id) {
                    let mut aliases: Vec<String> = arr[pos]
                        .get("aliases")
                        .and_then(|a| a.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str())
                                .map(|s| s.to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    let src_low = source_name.to_lowercase();
                    if !aliases.contains(&src_low) {
                        aliases.push(src_low);
                    }
                    if let Some(o) = arr[pos].as_object_mut() {
                        o.insert("aliases".into(), json!(aliases));
                        o.insert("updatedAt".into(), Value::String(jsonutil::now_iso()));
                    }
                }
                arr.retain(|c| jsonutil::get_str_or(c, "id", "") != source_id);
            }

            add_sync_log(
                state,
                json!({
                    "section": "categories",
                    "action": "merge",
                    "actor": actor,
                    "targetId": target_id,
                    "result": "success",
                    "summary": format!("Gabung kategori \"{}\" -> \"{}\" ({} item dipindahkan)", source_name, target_name, moved_count),
                    "count": moved_count,
                    "engine": "typescript",
                }),
            );
            moved_count
        },
    )?;

    let state = store::load_store(app)?;
    let target_after = categories_array(&state)
        .into_iter()
        .find(|c| jsonutil::get_str_or(c, "id", "") == target_id)
        .unwrap_or(target);
    Ok(json!({
        "movedCount": moved_count,
        "target": target_after,
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
    }))
}

/// Port deleteCategoryNode().
pub fn delete_category_node(app: &AppState, id: &str, options: &Value, actor: &str) -> Result<Value, ApiError> {
    let reassign = options.get("reassignToReview").and_then(|x| x.as_bool()).unwrap_or(false);
    let state = store::load_store(app)?;
    let categories = categories_array(&state);
    let Some(target_pos) = categories.iter().position(|c| jsonutil::get_str_or(c, "id", "") == id) else {
        return Err(err_at(404, "Kategori tidak ditemukan."));
    };
    let target = categories[target_pos].clone();
    let target_name = cat_name(&target).to_string();
    let is_top = cat_parent_id(&target).is_none();

    let has_children = categories.iter().any(|c| cat_parent_id(c) == Some(id));
    if has_children && !reassign {
        return Err(err_at(
            409,
            "Kategori masih memiliki subkategori. Hapus/gabungkan subkategori terlebih dahulu.",
        ));
    }

    let target_low = target_name.to_lowercase();
    let used_count = ["videos", "products", "keywords"]
        .iter()
        .map(|key| {
            state
                .get(*key)
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter(|item| {
                            if is_top {
                                jsonutil::get_str_or(item, "categoryId", "") == id
                                    || lower_eq(jsonutil::get_str_or(item, "category", ""), &target_low)
                            } else {
                                jsonutil::get_str_or(item, "subcategoryId", "") == id
                                    || [item.get("subCategory"), item.get("subcategory")]
                                        .iter()
                                        .filter_map(|f| f.as_ref().and_then(|x| x.as_str()))
                                        .any(|s| lower_eq(s, &target_low))
                            }
                        })
                        .count()
                })
                .unwrap_or(0)
        })
        .sum::<usize>();

    if used_count > 0 && !reassign {
        return Err(err_at(
            409,
            &format!(
                "Kategori \"{}\" masih dipakai oleh {} item. Gunakan fitur Gabungkan atau konfirmasi pindah ke Perlu Tinjau.",
                target_name, used_count
            ),
        ));
    }

    let id_owned = id.to_string();
    let actor_owned = actor.to_string();
    store::mutate_store(
        app,
        json!({
            "type": "catalog_updated",
            "section": "categories",
            "scope": "categories",
            "ids": [id_owned],
        }),
        move |state| {
            if used_count > 0 {
                for key in ["videos", "products", "keywords"] {
                    if let Some(arr) = state.get_mut(key).and_then(|x| x.as_array_mut()) {
                        for item in arr.iter_mut() {
                            let matches_top = is_top
                                && (jsonutil::get_str_or(item, "categoryId", "") == id_owned
                                    || lower_eq(jsonutil::get_str_or(item, "category", ""), &target_low));
                            let matches_sub = !is_top
                                && (jsonutil::get_str_or(item, "subcategoryId", "") == id_owned
                                    || [item.get("subCategory"), item.get("subcategory")]
                                        .iter()
                                        .filter_map(|f| f.as_ref().and_then(|x| x.as_str()))
                                        .any(|s| lower_eq(s, &target_low)));
                            if matches_top {
                                jsonutil::set_str(item, "category", REVIEW_CATEGORY_LABEL);
                                if let Some(o) = item.as_object_mut() {
                                    o.remove("categoryId");
                                    o.remove("subCategory");
                                    o.remove("subcategoryId");
                                }
                                if key == "products" {
                                    jsonutil::set_str(item, "subcategory", "General");
                                }
                            } else if matches_sub {
                                if let Some(o) = item.as_object_mut() {
                                    o.remove("subCategory");
                                    o.remove("subcategoryId");
                                }
                                if key == "products" {
                                    jsonutil::set_str(item, "subcategory", "General");
                                }
                            }
                        }
                    }
                }
            }
            if let Some(arr) = categories_array_mut(state) {
                arr.retain(|c| {
                    jsonutil::get_str_or(c, "id", "") != id_owned
                        && cat_parent_id(c) != Some(id_owned.as_str())
                });
            }
            add_sync_log(
                state,
                json!({
                    "section": "categories",
                    "action": "delete",
                    "actor": actor_owned,
                    "targetId": id_owned,
                    "result": "success",
                    "summary": format!("Hapus kategori \"{}\"", target_name),
                    "count": used_count,
                    "engine": "typescript",
                }),
            );
        },
    )?;

    let state = store::load_store(app)?;
    Ok(json!({
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
        "reassignedCount": used_count,
    }))
}

// ============================================================
// REQUEST PRODUK ADMIN
// ============================================================

/// Port listAdminProductRequests() -> {requests: [...]}.
pub fn list_admin_product_requests(app: &AppState) -> Result<Value, ApiError> {
    let state = store::load_store(app)?;
    let requests = state
        .get("productRequests")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let users = state.get("users").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let products = state.get("products").and_then(|x| x.as_array()).cloned().unwrap_or_default();

    // requesterCountByProduct: Map<productId, Set<userId>>
    let mut requester_map: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    for r in &requests {
        let pid = jsonutil::get_str_or(r, "productId", "").to_string();
        let uid = jsonutil::get_str_or(r, "userId", "").to_string();
        requester_map.entry(pid).or_default().insert(uid);
    }

    let mut sorted = requests.clone();
    sorted.sort_by_key(|r| -parse_request_ts(r));

    let views: Vec<Value> = sorted
        .into_iter()
        .map(|r| {
            let mut v = r.clone();
            let user_id = jsonutil::get_str_or(&r, "userId", "");
            let product_id = jsonutil::get_str_or(&r, "productId", "");
            let requester = users.iter().find(|u| jsonutil::get_str_or(u, "id", "") == user_id);
            let product = products.iter().find(|p| jsonutil::get_str_or(p, "id", "") == product_id);
            if let Some(o) = v.as_object_mut() {
                o.insert(
                    "requesterName".into(),
                    Value::String(
                        requester
                            .map(|u| jsonutil::get_str_or(u, "name", "").to_string())
                            .unwrap_or_else(|| "Pengguna".into()),
                    ),
                );
                o.insert(
                    "requesterEmail".into(),
                    Value::String(
                        requester
                            .map(|u| jsonutil::get_str_or(u, "email", "").to_string())
                            .unwrap_or_default(),
                    ),
                );
                o.insert(
                    "requesterCount".into(),
                    Value::from(requester_map.get(product_id).map(|s| s.len()).unwrap_or(0) as i64),
                );
                match product.map(|p| jsonutil::get_str_or(p, "name", "").to_string()) {
                    Some(n) if !n.is_empty() => {
                        o.insert("productName".into(), Value::String(n));
                    }
                    _ => {}
                }
                match product.map(|p| jsonutil::get_str_or(p, "image", "").to_string()) {
                    Some(n) if !n.is_empty() => {
                        o.insert("productImage".into(), Value::String(n));
                    }
                    _ => {}
                }
                o.insert(
                    "productPrice".into(),
                    product
                        .and_then(|p| p.get("price").cloned())
                        .unwrap_or(Value::Null),
                );
                match product.map(|p| jsonutil::get_str_or(p, "category", "").to_string()) {
                    Some(n) if !n.is_empty() => {
                        o.insert("categoryName".into(), Value::String(n));
                    }
                    _ => {}
                }
            }
            v
        })
        .collect();

    Ok(json!({ "requests": views }))
}

fn parse_request_ts(r: &Value) -> i64 {
    jsonutil::parse_iso_ms(jsonutil::get_str_or(r, "createdAt", "")).unwrap_or(0)
}

/// Port updateProductRequestStatus() -> {ok:true, request}.
pub fn update_product_request_status(
    app: &AppState,
    id: &str,
    patch: &Value,
    _actor: &str,
) -> Result<Value, ApiError> {
    let state = store::load_store(app)?;
    let requests = state
        .get("productRequests")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let Some(pos) = requests.iter().position(|r| jsonutil::get_str_or(r, "id", "") == id) else {
        return Err(err_at(404, "Permintaan tidak ditemukan."));
    };

    let mut request = requests[pos].clone();
    let status = patch.get("status").and_then(|x| x.as_str());
    if let Some(st) = status {
        jsonutil::set_str(&mut request, "status", st);
    }
    if let Some(Value::String(note)) = patch.get("adminNote") {
        let truncated: String = note.chars().take(500).collect();
        jsonutil::set_str(&mut request, "adminNote", &truncated);
    }
    if let Some(Value::String(note)) = patch.get("publicNote") {
        let truncated: String = note.chars().take(280).collect();
        jsonutil::set_str(&mut request, "publicNote", &truncated);
    }
    if let Some(bid) = patch.get("fulfilledByBatchId").filter(|v| v.is_string()) {
        if let Some(o) = request.as_object_mut() {
            o.insert("fulfilledByBatchId".into(), bid.clone());
        }
    }
    let new_status = jsonutil::get_str_or(&request, "status", "").to_string();
    if new_status == "available" || new_status == "rejected" {
        jsonutil::set_str(&mut request, "resolvedAt", &jsonutil::now_iso());
    }

    let product_id = jsonutil::get_str_or(&request, "productId", "").to_string();
    let user_id = jsonutil::get_str_or(&request, "userId", "").to_string();
    let request_id = id.to_string();
    let updated = request.clone();

    store::mutate_store(
        app,
        json!({
            "type": "request_updated",
            "section": "users",
            "userId": user_id,
            "ids": [request_id],
        }),
        move |state| {
            if let Some(arr) = state.get_mut("productRequests").and_then(|x| x.as_array_mut()) {
                if let Some(p) = arr.iter().position(|r| jsonutil::get_str_or(r, "id", "") == request_id) {
                    arr[p] = updated.clone();
                }
            }
            add_sync_log(
                state,
                json!({
                    "section": "bulk-import",
                    "action": "update",
                    "summary": format!("Status permintaan {} -> {}", product_id, new_status),
                    "count": 1,
                    "engine": "typescript",
                    "targetId": request_id,
                    "result": "success",
                }),
            );
        },
    )?;

    Ok(json!({ "ok": true, "request": request }))
}

/// Port fulfillProductRequestsForBatch().
pub fn fulfill_product_requests_for_batch(
    app: &AppState,
    product_ids: &[String],
    batch_id: &str,
) -> Result<i64, ApiError> {
    let id_set: std::collections::HashSet<&String> = product_ids.iter().filter(|s| !s.is_empty()).collect();
    if id_set.is_empty() {
        return Ok(0);
    }
    let ids_vec: Vec<String> = id_set.iter().map(|s| s.to_string()).collect();

    let fulfilled = store::mutate_store(
        app,
        json!({ "type": "request_updated", "section": "users", "ids": ids_vec }),
        move |state| {
            let mut fulfilled = 0usize;
            if let Some(arr) = state.get_mut("productRequests").and_then(|x| x.as_array_mut()) {
                for request in arr.iter_mut() {
                    let pid = jsonutil::get_str_or(request, "productId", "").to_string();
                    let status = jsonutil::get_str_or(request, "status", "");
                    if id_set.contains(&pid) && (status == "pending" || status == "processing") {
                        jsonutil::set_str(request, "status", "available");
                        jsonutil::set_str(request, "resolvedAt", &jsonutil::now_iso());
                        jsonutil::set_str(request, "fulfilledByBatchId", batch_id);
                        fulfilled += 1;
                    }
                }
            }
            fulfilled
        },
    )?;
    Ok(fulfilled as i64)
}

/// Port getCatalogStateSnapshot() (dipakai internal/admin, belum ada route Rust).
pub fn get_catalog_state_snapshot(app: &AppState) -> Result<Value, ApiError> {
    let state = store::load_store(app)?;
    Ok(json!({
        "categories": state.get("categories").cloned().unwrap_or(json!([])),
        "videos": state.get("videos").cloned().unwrap_or(json!([])),
        "products": state.get("products").cloned().unwrap_or(json!([])),
        "keywords": state.get("keywords").cloned().unwrap_or(json!([])),
        "productViewRecords": state.get("productViewRecords").cloned().unwrap_or(json!({})),
        "mappingProfiles": state.get("mappingProfiles").cloned().unwrap_or(json!({})),
        "importHistory": state.get("importHistory").cloned().unwrap_or(json!([])),
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
        "updatedAt": state.get("updatedAt").cloned().unwrap_or(Value::String(jsonutil::now_iso())),
    }))
}

/// Port listCategories({includeHidden, includePending}) untuk route admin.
pub fn list_admin_categories(state: &Value) -> Value {
    let nodes_all: Vec<crate::types::CategoryNode> = state
        .get("categories")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|n| serde_json::from_value(n.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let videos: Vec<Value> = state
        .get("videos")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let products: Vec<Value> = state
        .get("products")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let keywords: Vec<Value> = state
        .get("keywords")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();

    let tree = taxonomy::build_category_tree_with_counts(
        &nodes_all,
        &videos,
        &products,
        &keywords,
        true,
        true,
    );

    // includeHidden + includePending true -> seluruh kategori (tanpa filter).
    let nodes = state.get("categories").cloned().unwrap_or(json!([]));

    json!({
        "nodes": nodes,
        "tree": serde_json::to_value(&tree).unwrap_or(json!([])),
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
    })
}
