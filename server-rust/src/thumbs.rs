//! [MILIK AGEN R3] Pipeline thumbnail — port 1:1 `lib/thumbnails.ts` (509 baris).
//!
//! Kontrak:
//! - GET /api/thumbs/{key} — serve file WebP dari storage lokal `.data/thumbs/`
//!   (root dihitung dari `store_path.parent()` atau env `KATALIS_THUMB_LOCAL_DIR`),
//!   cache immutable 1 tahun, content-type webp, validasi key (hanya ekstensi .webp,
//!   tanpa '/'/'..').
//! - GET/POST/DELETE /api/admin/thumbnails — port route TS (daftar pending, retry,
//!   oembed, replace/url, hapus thumbnail).
//! - `fetch_and_store_thumbnail(...)` — unduh SSRF-safe (HTTPS, allowlist host persis
//!   TS, blokir IP privat via DNS + resolve ter-pin, maks 3 redirect, timeout 8s,
//!   maks 5MB, cek magic bytes), proses `image` crate menjadi cover 540×960 (9:16,
//!   crop tengah) + varian kecil 270×480, encode WebP lossless (fallback JPEG q82
//!   bila hasil >200KB), simpan content-hash sha256-32, update field thumbnail di
//!   item store (updateVideoThumbnail/updateProductThumbnail), concurrency maks 4.
//!
//! Prinsip TS dipertahankan: hanya video_id + metadata + file thumbnail di storage
//! kita. Video TIDAK pernah diunduh, disimpan, atau di-proxy.

use std::future::Future;
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures::{stream, StreamExt};
use image::DynamicImage;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::error::ApiError;
use crate::jsonutil;
use crate::state::AppState;
use crate::store;

/// Port THUMBNALLOWED_HOSTS — persis TS.
pub const THUMB_ALLOWED_HOSTS: [&str; 9] = [
    "tiktokcdn.com",
    "tiktokcdn-us.com",
    "tiktokcdn-eu.com",
    "tiktokcdn-as.com",
    "tiktokcdn-in.com",
    "tiktokcdn-id.com",
    "ibytedtos.com",
    "tiktok.com",
    "www.tiktok.com",
];

const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const DOWNLOAD_TIMEOUT_MS: u64 = 8_000;
const MAX_REDIRECTS: u32 = 3;
const MAX_CONCURRENCY: usize = 4;
/// Port `limitInputPixels: 50_000_000` (sharp).
const MAX_INPUT_PIXELS: u64 = 50_000_000;
/// Ambang fallback JPEG untuk gambar utama (WebP lossless bisa melebihi ini).
const MAIN_WEBP_MAX_BYTES: usize = 200 * 1024;
const THUMB_WIDTH: u32 = 540;
const THUMB_HEIGHT: u32 = 960;
const SMALL_WIDTH: u32 = 270;
const SMALL_HEIGHT: u32 = 480;
const DOWNLOAD_USER_AGENT: &str = "KatalisThumbnailBot/1.0 (+https://katalis.local)";
const DOWNLOAD_ACCEPT: &str = "image/avif,image/webp,image/jpeg,image/png";
const THUMB_CACHE_HEADER: &str = "public, max-age=31536000, immutable";

/// Set karakter aman `encodeURIComponent` (A-Z a-z 0-9 - _ . ! ~ * ' ( )).
const URL_COMPONENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

// ---------------------------------------------------------------------------
// Storage lokal (port LocalThumbnailStorage)
// ---------------------------------------------------------------------------

/// Direktori thumbnail lokal: `KATALIS_THUMB_LOCAL_DIR` bila di-set, selain itu
/// `<parent store_path>/thumbs` (paritas `cwd/.data/thumbs` di TS).
pub fn thumbs_dir(app: &AppState) -> PathBuf {
    if let Ok(dir) = std::env::var("KATALIS_THUMB_LOCAL_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    app.config
        .store_path
        .parent()
        .map(|p| p.join("thumbs"))
        .unwrap_or_else(|| PathBuf::from(".data").join("thumbs"))
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Port LocalThumbnailStorage.put — tulis tmp lalu rename atomik (mode 0600).
pub fn put_thumb_file(dir: &Path, key: &str, data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let target = dir.join(key);
    let tmp = dir.join(format!(
        "{}.tmp.{}.{}",
        key,
        std::process::id(),
        now_ms()
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true).mode(0o600);
    let mut file = opts.open(&tmp)?;
    file.write_all(data)?;
    drop(file);
    std::fs::rename(&tmp, &target)?;
    Ok(())
}

/// Port LocalThumbnailStorage.get — None bila gagal baca.
pub fn get_thumb_file(dir: &Path, key: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join(key)).ok()
}

/// Port LocalThumbnailStorage.delete — abaikan error.
pub fn delete_thumb_file(dir: &Path, key: &str) {
    let _ = std::fs::remove_file(dir.join(key));
}

/// Port LocalThumbnailStorage.publicUrl.
pub fn storage_public_url(key: &str) -> String {
    let base = Path::new(key)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| key.to_string());
    format!("/api/thumbs/{}", encode_url_component(&base))
}

fn encode_url_component(s: &str) -> String {
    utf8_percent_encode(s, URL_COMPONENT_SET).to_string()
}

// ---------------------------------------------------------------------------
// Validasi key (port route GET /api/thumbs/[key])
// ---------------------------------------------------------------------------

/// Paritas TS: ext terakhir (lowercase) harus 'webp', tanpa '/' dan tanpa '..'.
pub fn is_valid_thumb_key(key: &str) -> bool {
    let ext = key.rsplit('.').next().unwrap_or("").to_lowercase();
    ext == "webp" && !key.contains('/') && !key.contains("..")
}

// ---------------------------------------------------------------------------
// Allowlist host + blokir IP privat (port hostMatchesAllowlist/isPrivateIp)
// ---------------------------------------------------------------------------

/// Port hostMatchesAllowlist() — persis TS (exact atau subdomain `.allowed`).
pub fn host_matches_allowlist(hostname: &str) -> bool {
    let host = hostname.to_lowercase();
    THUMB_ALLOWED_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
}

/// Port isPrivateIp() + penguatan sesuai spek R3:
/// - IPv4: 0/8, 10/8, 127/8, 169.254/16, 172.16-31, 192.168/16, 100.64-127 (CGNAT),
///   >= 224 (multicast/reserved/broadcast).
/// - IPv6: ::, ::1, fc00::/7 (fc/fd), fe80::/10, dan IPv4-mapped ::ffff:a.b.c.d.
/// - Selain IPv4/IPv6 valid -> blokir (paritas TS).
pub fn is_private_or_blocked_ip(ip: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let candidate = ip.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(v4) = candidate.parse::<Ipv4Addr>() {
        return is_blocked_ipv4(&v4);
    }
    if let Ok(v6) = candidate.parse::<Ipv6Addr>() {
        if let Some(mapped) = v6.to_ipv4_mapped() {
            return is_blocked_ipv4(&mapped);
        }
        return is_blocked_ipv6(&v6);
    }
    true
}

fn is_blocked_ipv4(v4: &std::net::Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || o[0] >= 224
}

fn is_blocked_ipv6(v6: &std::net::Ipv6Addr) -> bool {
    let seg = v6.segments();
    v6.is_unspecified()                       // ::
        || v6.is_loopback()                    // ::1
        || (seg[0] & 0xfe00) == 0xfc00         // fc00::/7 (fc/fd unique local)
        || (seg[0] & 0xffc0) == 0xfe80         // fe80::/10 link-local
}

// ---------------------------------------------------------------------------
// Validasi URL (port assertSafeUrl, bagian sinkron) + DNS SSRF check
// ---------------------------------------------------------------------------

/// Bagian sinkron assertSafeUrl: parse URL, wajib https, cek allowlist host.
pub fn validate_thumb_url(raw_url: &str) -> Result<Url, String> {
    let url = Url::parse(raw_url).map_err(|_| "URL thumbnail tidak valid.".to_string())?;
    if url.scheme() != "https" {
        return Err("URL thumbnail wajib menggunakan https://.".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "URL thumbnail tidak valid.".to_string())?;
    if !host_matches_allowlist(host) {
        return Err(format!(
            "Host \"{host}\" tidak ada dalam allowlist thumbnail."
        ));
    }
    Ok(url)
}

/// Port assertSafeUrl: validasi sinkron + DNS lookup (blokir IP privat).
pub async fn assert_safe_url(raw_url: &str) -> Result<Url, String> {
    let url = validate_thumb_url(raw_url)?;
    let host = url.host_str().unwrap_or("").to_string();
    resolve_safe_addrs(&host).await?;
    Ok(url)
}

/// DNS resolve (blocking di spawn_blocking) + tolak bila ada IP privat/loopback.
/// Hasil dipakai untuk pin reqwest (cegah DNS rebinding).
pub async fn resolve_safe_addrs(host: &str) -> Result<Vec<SocketAddr>, String> {
    let host = host.to_string();
    let addrs = tokio::task::spawn_blocking(move || -> Result<Vec<SocketAddr>, String> {
        use std::net::ToSocketAddrs;
        let list: Vec<SocketAddr> = (host.as_str(), 0u16)
            .to_socket_addrs()
            .map_err(|_| "Host thumbnail tidak dapat di-resolve.".to_string())?
            .collect();
        Ok(list)
    })
    .await
    .map_err(|_| "Host thumbnail tidak dapat di-resolve.".to_string())??;

    if addrs.is_empty() {
        return Err("Host thumbnail tidak dapat di-resolve.".to_string());
    }
    for addr in &addrs {
        if is_private_or_blocked_ip(&addr.ip().to_string()) {
            return Err(
                "Host thumbnail mengarah ke IP privat/loopback/link-local.".to_string(),
            );
        }
    }
    Ok(addrs)
}

/// Client khusus unduhan: redirect manual, timeout 8s, DNS di-pin ke hasil lookup.
fn build_pinned_client(host: &str, addrs: &[SocketAddr]) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_millis(DOWNLOAD_TIMEOUT_MS))
        .connect_timeout(Duration::from_millis(DOWNLOAD_TIMEOUT_MS))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(DOWNLOAD_USER_AGENT);
    for addr in addrs {
        builder = builder.resolve(host, *addr);
    }
    builder
        .build()
        .map_err(|e| format!("Gagal menyiapkan koneksi thumbnail: {e}"))
}

/// Keputusan redirect (port blok 3xx downloadImageSafe) — murni, mudah diuji.
pub fn redirect_target(
    current: &Url,
    location: Option<&str>,
    redirects_left: u32,
) -> Result<Option<Url>, String> {
    let Some(location) = location else {
        return Err("Redirect tanpa Location.".to_string());
    };
    if redirects_left == 0 {
        return Err("Terlalu banyak redirect.".to_string());
    }
    current
        .join(location)
        .map(Some)
        .map_err(|_| "URL thumbnail tidak valid.".to_string())
}

// ---------------------------------------------------------------------------
// Unduhan aman (port downloadImageSafe)
// ---------------------------------------------------------------------------

pub async fn download_image_safe(raw_url: &str) -> Result<(Vec<u8>, &'static str), String> {
    download_image_safe_inner(raw_url, MAX_REDIRECTS).await
}

fn download_image_safe_inner<'a>(
    raw_url: &'a str,
    redirects_left: u32,
) -> std::pin::Pin<Box<dyn Future<Output = Result<(Vec<u8>, &'static str), String>> + Send + 'a>>
{
    Box::pin(async move {
        let url = validate_thumb_url(raw_url)?;
        let host = url
            .host_str()
            .ok_or_else(|| "URL thumbnail tidak valid.".to_string())?
            .to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let addrs = resolve_safe_addrs(&host).await?;
        let pinned: Vec<SocketAddr> = addrs
            .into_iter()
            .map(|a| SocketAddr::new(a.ip(), port))
            .collect();
        let client = build_pinned_client(&host, &pinned)?;

        let resp = client
            .get(url.as_str())
            .header(reqwest::header::ACCEPT, DOWNLOAD_ACCEPT)
            .send()
            .await
            .map_err(|e| format!("Gagal mengunduh thumbnail: {e}"))?;

        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            match redirect_target(&url, location.as_deref(), redirects_left)? {
                Some(next) => {
                    return download_image_safe_inner(next.as_str(), redirects_left - 1).await
                }
                None => return Err("Redirect tanpa Location.".to_string()),
            }
        }

        if !(200..300).contains(&status) {
            return Err(format!("Gagal mengunduh thumbnail (HTTP {status})."));
        }

        let content_type_raw = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let content_type = content_type_raw
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if !["image/jpeg", "image/png", "image/webp"].contains(&content_type.as_str()) {
            return Err(format!(
                "Content-Type \"{content_type}\" bukan gambar yang diizinkan."
            ));
        }

        let content_length = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        if content_length > MAX_IMAGE_BYTES as u64 {
            return Err("Ukuran thumbnail melebihi 5 MB.".to_string());
        }

        // Batas ukuran diberlakukan saat streaming (port reader.read loop).
        let mut total: usize = 0;
        let mut chunks: Vec<Vec<u8>> = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Gagal mengunduh thumbnail: {e}"))?;
            total += chunk.len();
            if total > MAX_IMAGE_BYTES {
                return Err("Ukuran thumbnail melebihi 5 MB.".to_string());
            }
            chunks.push(chunk.to_vec());
        }

        let buffer = chunks.concat();
        let mime = is_allowed_image(&buffer)?;
        Ok((buffer, mime))
    })
}

/// Port isAllowedImage — verifikasi magic bytes JPEG/PNG/WebP (persis TS).
pub fn is_allowed_image(buffer: &[u8]) -> Result<&'static str, String> {
    if buffer.len() < 12 {
        return Err("File gambar terlalu kecil.".to_string());
    }
    if buffer[0] == 0xff && buffer[1] == 0xd8 && buffer[2] == 0xff {
        return Ok("image/jpeg");
    }
    if buffer[0] == 0x89 && buffer[1] == 0x50 && buffer[2] == 0x4e && buffer[3] == 0x47 {
        return Ok("image/png");
    }
    if &buffer[0..4] == b"RIFF" && &buffer[8..12] == b"WEBP" {
        return Ok("image/webp");
    }
    Err("Magic bytes bukan JPEG/PNG/WebP.".to_string())
}

// ---------------------------------------------------------------------------
// Processing (port processThumbnail — sharp -> crate `image`)
// ---------------------------------------------------------------------------

pub struct ProcessedImage {
    pub main: Vec<u8>,
    pub small: Vec<u8>,
    pub main_ext: &'static str,
    pub width: u32,
    pub height: u32,
}

/// Port processThumbnail (sharp webp lossy q82 main / q75 small): cover 540×960
/// + varian kecil 270×480 (crop tengah; deviasi: sharp 'attention'→tengah).
/// Selalu WebP (paritas TS — tidak ada fallback JPEG).
pub fn process_thumbnail(input: &[u8]) -> Result<ProcessedImage, String> {
    let img = image::load_from_memory(input)
        .map_err(|e| format!("Gagal memproses thumbnail: {e}"))?;
    if (img.width() as u64) * (img.height() as u64) > MAX_INPUT_PIXELS {
        return Err("Ukuran gambar melebihi batas piksel terlalu besar.".to_string());
    }
    let main_img = resize_cover_center(&img, THUMB_WIDTH, THUMB_HEIGHT);
    let small_img = resize_cover_center(&img, SMALL_WIDTH, SMALL_HEIGHT);

    let main = encode_webp(&main_img, 82)?;
    let small = encode_webp(&small_img, 75)?;

    Ok(ProcessedImage {
        main,
        small,
        main_ext: "webp",
        width: main_img.width(),
        height: main_img.height(),
    })
}

/// Cover resize + crop tengah (paritas sharp fit:'cover'; crop tengah sesuai spek).
fn resize_cover_center(img: &DynamicImage, target_w: u32, target_h: u32) -> DynamicImage {
    use image::imageops::{crop_imm, resize, FilterType};
    let w = img.width().max(1) as f64;
    let h = img.height().max(1) as f64;
    let scale = ((target_w as f64) / w).max((target_h as f64) / h);
    let nw = ((w * scale).round() as u32).max(target_w);
    let nh = ((h * scale).round() as u32).max(target_h);
    let resized = resize(img, nw, nh, FilterType::Lanczos3);
    let x = nw.saturating_sub(target_w) / 2;
    let y = nh.saturating_sub(target_h) / 2;
    let cropped = crop_imm(&resized, x, y, target_w, target_h);
    DynamicImage::ImageRgba8(cropped.to_image())
}

/// Encode WebP lossy q<quality> — paritas sharp .webp({quality}) (crate image-webp).
fn encode_webp(img: &DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let mut out = Cursor::new(Vec::new());
    let mut encoder = image_webp::WebPEncoder::new(&mut out);
    let mut params = image_webp::EncoderParams::default();
    params.use_lossy = true;
    params.lossy_quality = quality.clamp(1, 100);
    encoder.set_params(params);
    encoder
        .encode(rgba.as_raw(), w, h, image_webp::ColorType::Rgba8)
        .map_err(|e| format!("Gagal mengencode WebP: {e}"))?;
    Ok(out.into_inner())
}

/// Port hashThumbnailContent: sha256 hex, 32 karakter pertama.
pub fn hash_thumbnail_content(buffer: &[u8]) -> String {
    let digest = Sha256::digest(buffer);
    hex::encode(digest)[..32].to_string()
}

/// Port extractVideoIdFromFilename.
pub fn extract_video_id_from_filename(filename: &str) -> String {
    use once_cell::sync::Lazy;
    use regex::Regex;
    static VIDEO_ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new("([0-9]{8,24})").unwrap());
    let base = Path::new(filename)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    // Paritas /\.[^.]+$/ — hapus ekstensi terakhir hanya bila ada karakter setelah titik.
    let base = match base.rfind('.') {
        Some(pos) if pos + 1 < base.len() => base[..pos].to_string(),
        _ => base,
    };
    VIDEO_ID_RE
        .find(&base)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Simpan hasil proses (port storeThumbnailBuffer)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StoreThumbnailResult {
    pub key: String,
    pub small_key: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

/// Port storeThumbnailBuffer ke direktori tertentu (testable).
pub fn store_thumbnail_buffer_in(dir: &Path, input: &[u8]) -> Result<StoreThumbnailResult, String> {
    let processed = process_thumbnail(input)?;
    let hash = hash_thumbnail_content(&processed.main);
    let key = format!("{hash}.{}", processed.main_ext);
    let small_key = format!("{hash}-sm.webp");
    put_thumb_file(dir, &key, &processed.main)
        .map_err(|e| format!("Gagal menyimpan thumbnail: {e}"))?;
    put_thumb_file(dir, &small_key, &processed.small)
        .map_err(|e| format!("Gagal menyimpan thumbnail kecil: {e}"))?;
    Ok(StoreThumbnailResult {
        key,
        small_key,
        width: processed.width,
        height: processed.height,
        bytes: processed.main.len(),
    })
}

/// Port storeThumbnailBuffer — simpan ke storage lokal aplikasi.
pub fn store_thumbnail_buffer(app: &AppState, input: &[u8]) -> Result<StoreThumbnailResult, String> {
    let dir = thumbs_dir(app);
    store_thumbnail_buffer_in(&dir, input)
}

/// Port fetchAndStoreThumbnail — unduh + proses + simpan (CPU-bound di spawn_blocking).
pub async fn fetch_and_store_thumbnail(
    app: &AppState,
    raw_url: &str,
) -> Result<StoreThumbnailResult, String> {
    let (buffer, _mime) = download_image_safe(raw_url).await?;
    let dir = thumbs_dir(app);
    tokio::task::spawn_blocking(move || store_thumbnail_buffer_in(&dir, &buffer))
        .await
        .map_err(|e| format!("Gagal memproses thumbnail: {e}"))?
}

// ---------------------------------------------------------------------------
// Update item store (port updateVideoThumbnail/updateProductThumbnail)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
pub struct ThumbPatch<'a> {
    pub key: Option<&'a str>,
    pub status: Option<&'a str>,
    pub source: Option<&'a str>,
}

fn api_err_message(e: ApiError) -> String {
    e.body
        .get("error")
        .and_then(|x| x.as_str())
        .unwrap_or("Gagal memproses thumbnail.")
        .to_string()
}

/// Port updateVideoThumbnail — patch field thumbnail video + sync log + event.
pub fn update_video_thumbnail(
    app: &AppState,
    video_id: &str,
    patch: ThumbPatch,
) -> Result<bool, ApiError> {
    // TS: early return false tanpa saveAndEmit bila video tidak ada.
    let state = store::load_store(app)?;
    let found = state
        .get("videos")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .any(|v| v.get("id").and_then(|x| x.as_str()) == Some(video_id))
        })
        .unwrap_or(false);
    if !found {
        return Ok(false);
    }

    let event = json!({
        "type": "catalog_updated",
        "section": "content",
        "scope": "content",
        "ids": [video_id],
    });
    store::mutate_store(app, event, |state| {
        let Some(video) = state
            .get_mut("videos")
            .and_then(|v| v.as_array_mut())
            .and_then(|arr| {
                arr.iter_mut()
                    .find(|v| v.get("id").and_then(|x| x.as_str()) == Some(video_id))
            })
        else {
            return false;
        };
        apply_video_thumb_patch(video, patch);
        store::add_sync_log(
            state,
            json!({
                "section": "thumbnails",
                "action": "update",
                "summary": format!(
                    "Thumbnail video {}: {}",
                    video_id,
                    if patch.key.is_some() { "tersimpan" } else { patch.status.unwrap_or("") }
                ),
                "count": 1,
                "engine": "typescript",
                "targetId": video_id,
                "result": if patch.status == Some("failed") { "rejected" } else { "success" },
            }),
        );
        true
    })
}

fn apply_video_thumb_patch(video: &mut Value, patch: ThumbPatch) {
    let now = jsonutil::now_iso();
    if let Some(key) = patch.key {
        let image = storage_public_url(key);
        if let Some(o) = video.as_object_mut() {
            o.insert("thumbnailKey".into(), Value::String(key.to_string()));
            o.insert("image".into(), Value::String(image));
            o.insert(
                "thumbnailStatus".into(),
                Value::String(
                    if patch.status == Some("failed") { "failed" } else { "ready" }.to_string(),
                ),
            );
            if let Some(src) = patch.source {
                o.insert("thumbnailSource".into(), Value::String(src.to_string()));
            }
            o.insert("thumbnailUpdatedAt".into(), Value::String(now));
        }
    } else if let Some(status) = patch.status {
        let mapped = if status == "ok" { "ready" } else { status };
        if let Some(o) = video.as_object_mut() {
            o.insert("thumbnailStatus".into(), Value::String(mapped.to_string()));
            if let Some(src) = patch.source {
                o.insert("thumbnailSource".into(), Value::String(src.to_string()));
            }
            if status == "missing" || status == "failed" {
                o.insert("thumbnailUpdatedAt".into(), Value::String(now));
            }
        }
    }
}

/// Port updateProductThumbnail.
pub fn update_product_thumbnail(
    app: &AppState,
    product_id: &str,
    patch: ThumbPatch,
) -> Result<bool, ApiError> {
    let state = store::load_store(app)?;
    let found = state
        .get("products")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .any(|p| p.get("id").and_then(|x| x.as_str()) == Some(product_id))
        })
        .unwrap_or(false);
    if !found {
        return Ok(false);
    }

    let event = json!({
        "type": "catalog_updated",
        "section": "products",
        "scope": "products",
        "ids": [product_id],
    });
    store::mutate_store(app, event, |state| {
        let Some(product) = state
            .get_mut("products")
            .and_then(|v| v.as_array_mut())
            .and_then(|arr| {
                arr.iter_mut()
                    .find(|p| p.get("id").and_then(|x| x.as_str()) == Some(product_id))
            })
        else {
            return false;
        };
        let now = jsonutil::now_iso();
        if let Some(key) = patch.key {
            let image = storage_public_url(key);
            if let Some(o) = product.as_object_mut() {
                o.insert("thumbnailKey".into(), Value::String(key.to_string()));
                o.insert("image".into(), Value::String(image));
                o.insert("thumbnailStatus".into(), Value::String("ready".into()));
                if let Some(src) = patch.source {
                    o.insert("thumbnailSource".into(), Value::String(src.to_string()));
                }
                o.insert("thumbnailUpdatedAt".into(), Value::String(now));
            }
        } else if let Some(status) = patch.status {
            let mapped = if status == "ok" { "ready" } else { status };
            if let Some(o) = product.as_object_mut() {
                o.insert("thumbnailStatus".into(), Value::String(mapped.to_string()));
            }
        }
        store::add_sync_log(
            state,
            json!({
                "section": "thumbnails",
                "action": "update",
                "summary": format!(
                    "Thumbnail produk {}: {}",
                    product_id,
                    if patch.key.is_some() { "tersimpan" } else { patch.status.unwrap_or("") }
                ),
                "count": 1,
                "engine": "typescript",
                "targetId": product_id,
                "result": "success",
            }),
        );
        true
    })
}

// ---------------------------------------------------------------------------
// runWithConcurrency + enrich (port lib/server-store.ts)
// ---------------------------------------------------------------------------

/// Port runWithConcurrency — hasil terurut sesuai indeks task, limit worker paralel.
pub async fn run_with_concurrency<T, F, Fut>(
    tasks: Vec<F>,
    limit: usize,
) -> Vec<Result<T, String>>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    if tasks.is_empty() {
        return Vec::new();
    }
    let workers = limit.max(1).min(tasks.len());
    let mut results: Vec<(usize, Result<T, String>)> = stream::iter(tasks.into_iter().enumerate())
        .map(|(i, task)| async move { (i, task().await) })
        .buffer_unordered(workers)
        .collect()
        .await;
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, r)| r).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnrichCounts {
    pub processed: usize,
    pub ok: usize,
    pub failed: usize,
}

/// Port enrichPendingThumbnails — batch video+produk, concurrency 4, update store.
pub async fn enrich_pending_thumbnails<'a>(
    app: &'a AppState,
    limit: usize,
) -> Result<EnrichCounts, ApiError> {
    let state = store::load_store(app)?;

    let collect = |section: &str| -> Vec<(String, String)> {
        state
            .get(section)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let status = jsonutil::get_str_or(item, "thumbnailStatus", "");
                        let image = jsonutil::get_str(item, "image")?;
                        if (status == "pending" || status == "missing")
                            && image.starts_with("https://")
                        {
                            let id = jsonutil::get_str(item, "id")?.to_string();
                            Some((id, image.to_string()))
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut video_candidates = collect("videos");
    video_candidates.truncate(limit);
    let mut product_candidates = collect("products");
    product_candidates.truncate(limit);

    let processed = video_candidates.len() + product_candidates.len();

    type ThumbTaskOutput<'a> =
        std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
    let mut tasks: Vec<Box<dyn FnOnce() -> ThumbTaskOutput<'a> + Send + 'a>> = Vec::new();
    for (id, url) in video_candidates {
        tasks.push(Box::new(move || {
            let app = app;
            Box::pin(async move {
                let stored = fetch_and_store_thumbnail(app, &url).await?;
                let _ = update_video_thumbnail(
                    app,
                    &id,
                    ThumbPatch { key: Some(&stored.key), status: Some("ok"), source: Some("url") },
                )
                .map_err(api_err_message)?;
                Ok(stored.key)
            }) as ThumbTaskOutput
        }));
    }
    for (id, url) in product_candidates {
        tasks.push(Box::new(move || {
            let app = app;
            Box::pin(async move {
                let stored = fetch_and_store_thumbnail(app, &url).await?;
                let _ = update_product_thumbnail(
                    app,
                    &id,
                    ThumbPatch { key: Some(&stored.key), status: Some("ok"), source: Some("url") },
                )
                .map_err(api_err_message)?;
                Ok(stored.key)
            }) as ThumbTaskOutput
        }));
    }

    let results = run_with_concurrency(tasks, MAX_CONCURRENCY).await;
    let ok = results.iter().filter(|r| r.is_ok()).count();
    let failed = results.len() - ok;
    Ok(EnrichCounts { processed, ok, failed })
}

/// Port fetchOEmbedThumbnail — ambil thumbnail_url via oEmbed TikTok.
/// Err hanya untuk URL TikTok tidak valid (paritas TS: assertSafeUrl melempar);
/// kegagalan jaringan/parse -> Ok(None).
pub async fn fetch_oembed_thumbnail(tiktok_url: &str) -> Result<Option<String>, String> {
    // Paritas TS: `process.env.KATALIS_LIVE_ENRICH !== 'true'` (tanpa trim).
    if std::env::var("KATALIS_LIVE_ENRICH").unwrap_or_default() != "true" {
        return Ok(None);
    }
    let target = assert_safe_url(tiktok_url).await?;
    let oembed_url = format!(
        "https://www.tiktok.com/oembed?url={}",
        encode_url_component(target.as_str())
    );
    // Hardening: host oembed juga di-validasi + DNS di-pin.
    let url = validate_thumb_url(&oembed_url)?;
    let addrs = resolve_safe_addrs("www.tiktok.com").await?;
    let pinned: Vec<SocketAddr> = addrs
        .into_iter()
        .map(|a| SocketAddr::new(a.ip(), 443))
        .collect();
    let client = build_pinned_client("www.tiktok.com", &pinned)?;
    let resp = match client
        .get(url.as_str())
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return Ok(None),
    };
    if !resp.status().is_success() {
        return Ok(None);
    }
    let raw = match resp.bytes().await {
        Ok(b) => b,
        Err(_) => return Ok(None),
    };
    let data: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    Ok(data
        .get("thumbnail_url")
        .and_then(|x| x.as_str())
        .map(str::to_string))
}

/// Port enrichOEmbedThumbnail.
pub async fn enrich_oembed_thumbnail(app: &AppState, video_id: &str) -> Result<bool, ApiError> {
    let state = store::load_store(app)?;
    let tiktok_url = state
        .get("videos")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|v| v.get("id").and_then(|x| x.as_str()) == Some(video_id))
        })
        .and_then(|v| v.get("tiktokUrl"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    let remote = fetch_oembed_thumbnail(&tiktok_url)
        .await
        .map_err(|msg| ApiError::new(StatusCode::BAD_REQUEST, &msg))?;
    match remote {
        None => {
            update_video_thumbnail(
                app,
                video_id,
                ThumbPatch { key: None, status: Some("missing"), source: Some("oembed") },
            )?;
            Ok(false)
        }
        Some(remote) => match fetch_and_store_thumbnail(app, &remote).await {
            Ok(stored) => {
                update_video_thumbnail(
                    app,
                    video_id,
                    ThumbPatch { key: Some(&stored.key), status: Some("ok"), source: Some("oembed") },
                )?;
                Ok(true)
            }
            Err(_) => {
                update_video_thumbnail(
                    app,
                    video_id,
                    ThumbPatch { key: None, status: Some("failed"), source: Some("oembed") },
                )?;
                Ok(false)
            }
        },
    }
}

/// Port enrichThumbnailFromUrl.
pub async fn enrich_thumbnail_from_url(
    app: &AppState,
    video_id: &str,
    url: &str,
    source: &str,
) -> Result<bool, ApiError> {
    match fetch_and_store_thumbnail(app, url).await {
        Ok(stored) => {
            update_video_thumbnail(
                app,
                video_id,
                ThumbPatch { key: Some(&stored.key), status: Some("ok"), source: Some(source) },
            )?;
            Ok(true)
        }
        Err(_) => {
            update_video_thumbnail(
                app,
                video_id,
                ThumbPatch { key: None, status: Some("failed"), source: Some(source) },
            )?;
            Ok(false)
        }
    }
}

// ---------------------------------------------------------------------------
// Peringatan storage (port getThumbnailStorageWarning — driver Rust = local)
// ---------------------------------------------------------------------------

fn is_production_runtime_safe() -> bool {
    std::env::var("NODE_ENV").as_deref() == Ok("production")
        && std::env::var("NEXT_PHASE").as_deref() != Ok("phase-production-build")
}

pub fn get_thumbnail_storage_warning() -> Value {
    // Driver thumbnail di Rust selalu local; bila production, beri peringatan seperti TS.
    if is_production_runtime_safe() {
        Value::String(
            "Penyimpanan thumbnail masih mode lokal. Disk Cloud Run hilang saat restart — atur KATALIS_THUMB_DRIVER=gcs atau s3."
                .to_string(),
        )
    } else {
        Value::Null
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

fn json_no_store(status: StatusCode, body: Value) -> Response {
    let mut resp = (status, axum::Json(body)).into_response();
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    resp
}

fn json_error(message: &str) -> ApiError {
    ApiError::with_body(
        StatusCode::BAD_REQUEST,
        json!({ "ok": false, "error": message }),
    )
}

fn get_body_str(body: Option<&Value>, key: &str) -> String {
    match body.and_then(|b| b.get(key)) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// GET /api/thumbs/{key} — port 1:1 app/api/thumbs/[key]/route.ts.
pub async fn handle_get_thumb(
    app: Arc<AppState>,
    key: &str,
) -> Result<Response, ApiError> {
    if !is_valid_thumb_key(key) {
        return Err(ApiError::with_body(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Kunci thumbnail tidak valid." }),
        ));
    }
    let data = get_thumb_file(&thumbs_dir(&app), key);
    let Some(data) = data else {
        return Err(ApiError::with_body(
            StatusCode::NOT_FOUND,
            json!({ "error": "Thumbnail tidak ditemukan." }),
        ));
    };
    let content_length = data.len();
    let mut resp = (StatusCode::OK, data).into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/webp"));
    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&content_length.to_string()).expect("content-length"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(THUMB_CACHE_HEADER),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

/// GET/POST/DELETE /api/admin/thumbnails — port app/api/admin/thumbnails/route.ts.
pub async fn handle_admin_thumbnails(
    app: Arc<AppState>,
    method: &str,
    body: Option<&Value>,
) -> Result<Response, ApiError> {
    handle_admin_thumbnails_with_filter(app, method, body, "all").await
}

/// Varian dengan query param `filter` (GET). `handle_admin_thumbnails` default "all".
pub async fn handle_admin_thumbnails_with_filter(
    app: Arc<AppState>,
    method: &str,
    body: Option<&Value>,
    filter: &str,
) -> Result<Response, ApiError> {
    match method {
        "GET" => admin_list(app, filter).await,
        "POST" => admin_action(app, body).await,
        "DELETE" => admin_delete(app, body).await,
        _ => Err(json_error("Aksi thumbnail tidak dikenal.")),
    }
}

async fn admin_list(app: Arc<AppState>, filter: &str) -> Result<Response, ApiError> {
    let state = store::load_store(&app)?;
    let videos = state
        .get("videos")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let count_by = |statuses: &[&str]| {
        videos
            .iter()
            .filter(|v| statuses.contains(&jsonutil::get_str_or(v, "thumbnailStatus", "")))
            .count()
    };
    let counts = json!({
        "all": videos.len(),
        "ready": count_by(&["ready"]),
        "pending": count_by(&["pending"]),
        "missing": count_by(&["missing", "failed"]),
    });

    let filtered: Vec<&Value> = videos
        .iter()
        .filter(|v| {
            let status = jsonutil::get_str_or(v, "thumbnailStatus", "");
            match filter {
                "missing" => status == "missing" || status == "failed",
                "pending" => status == "pending",
                _ => true,
            }
        })
        .collect();

    let mut listed: Vec<Value> = Vec::new();
    for v in filtered.into_iter().take(300) {
        let mut item = serde_json::Map::new();
        for field in ["id", "caption", "thumbnailStatus", "thumbnailSource", "thumbnailKey", "image"] {
            if let Some(val) = v.get(field) {
                item.insert(field.to_string(), val.clone());
            }
        }
        listed.push(Value::Object(item));
    }

    Ok(json_no_store(
        StatusCode::OK,
        json!({
            "ok": true,
            "warning": get_thumbnail_storage_warning(),
            "counts": counts,
            "videos": listed,
        }),
    ))
}

async fn admin_action(app: Arc<AppState>, body: Option<&Value>) -> Result<Response, ApiError> {
    // Paritas TS try/catch: error internal dipetakan ke 400 {ok:false,error}.
    let result: Result<Response, ApiError> = async {
        let action = get_body_str(body, "action");
        match action.as_str() {
            "retry" => {
                let counts = enrich_pending_thumbnails(&app, 24).await?;
                Ok(json_no_store(
                    StatusCode::OK,
                    json!({
                        "processed": counts.processed,
                        "ok": true,
                        "failed": counts.failed,
                        "warning": get_thumbnail_storage_warning(),
                    }),
                ))
            }
            "oembed" => {
                let video_id = get_body_str(body, "videoId").trim().to_string();
                if video_id.is_empty() {
                    return Err(json_error("videoId wajib diisi."));
                }
                let ok = enrich_oembed_thumbnail(&app, &video_id).await?;
                Ok(json_no_store(
                    StatusCode::OK,
                    json!({ "ok": ok, "videoId": video_id }),
                ))
            }
            "replace" | "url" => {
                let video_id = get_body_str(body, "videoId").trim().to_string();
                let url = get_body_str(body, "url").trim().to_string();
                if video_id.is_empty() || url.is_empty() {
                    return Err(json_error("videoId dan url wajib diisi."));
                }
                let ok = enrich_thumbnail_from_url(&app, &video_id, &url, "url").await?;
                Ok(json_no_store(
                    StatusCode::OK,
                    json!({ "ok": ok, "videoId": video_id }),
                ))
            }
            _ => Err(json_error("Aksi thumbnail tidak dikenal.")),
        }
    }
    .await;
    result.map_err(|e| ApiError::with_body(StatusCode::BAD_REQUEST, e.body))
}

async fn admin_delete(app: Arc<AppState>, body: Option<&Value>) -> Result<Response, ApiError> {
    let Some(body) = body else {
        return Err(json_error("Payload JSON tidak valid."));
    };
    let video_id = get_body_str(Some(body), "videoId").trim().to_string();
    if video_id.is_empty() {
        return Err(json_error("videoId wajib diisi."));
    }
    update_video_thumbnail(
        &app,
        &video_id,
        ThumbPatch { key: None, status: Some("missing"), source: None },
    )?;
    Ok(json_no_store(StatusCode::OK, json!({ "ok": true })))
}
