//! Test pipeline thumbnail R3 (tanpa jaringan internet — semua SSRF/gambar dibuat lokal).
//!
//! Modul disertakan langsung dari `src/` karena crate utama bin-only. Modul `store`
//! di bawah adalah stub observabel (perilaku sama: baca/mutasi/tulis atomik + bump
//! syncVersion + addSyncLog) agar `thumbs.rs` dapat diuji tanpa menarik
//! taxonomy/pricing milik agen lain.

#[path = "../src/error.rs"]
pub mod error;
#[path = "../src/jsonutil.rs"]
pub mod jsonutil;
#[path = "../src/config.rs"]
pub mod config;
#[path = "../src/state.rs"]
pub mod state;
#[path = "../src/thumbs.rs"]
pub mod thumbs;

/// Stub store untuk konteks uji (kontrak sama dengan src/store.rs).
pub mod store {
    use crate::error::ApiError;
    use crate::state::AppState;
    use serde_json::Value;
    use std::path::Path;

    pub fn load_store(app: &AppState) -> Result<Value, ApiError> {
        let raw = std::fs::read_to_string(&app.config.store_path)
            .map_err(|_| ApiError::internal("Store tidak dapat dibaca (stub uji)."))?;
        serde_json::from_str(&raw).map_err(|_| ApiError::internal("Store tidak valid (stub uji)."))
    }

    pub fn mutate_store<T>(
        app: &AppState,
        event: Value,
        f: impl FnOnce(&mut Value) -> T,
    ) -> Result<T, ApiError> {
        let mut v = load_store(app)?;
        let result = f(&mut v);
        let current = v.get("syncVersion").and_then(|x| x.as_i64()).unwrap_or(1);
        if let Some(o) = v.as_object_mut() {
            o.insert("syncVersion".into(), Value::from(current + 1));
            o.insert("updatedAt".into(), Value::String(crate::jsonutil::now_iso()));
        }
        write_atomic(&app.config.store_path, &v);
        let mut payload = event;
        if let Some(o) = payload.as_object_mut() {
            o.insert("syncVersion".into(), Value::from(current + 1));
            o.insert("timestamp".into(), Value::String(crate::jsonutil::now_iso()));
        }
        let _ = app.bus.send(payload);
        Ok(result)
    }

    pub fn add_sync_log(state: &mut Value, entry: Value) {
        use rand::RngCore;
        let mut b = [0u8; 3];
        rand::thread_rng().fill_bytes(&mut b);
        let mut full = serde_json::Map::new();
        full.insert(
            "id".into(),
            Value::String(format!(
                "log_{}_{}",
                chrono::Utc::now().timestamp_millis(),
                hex::encode(b)
            )),
        );
        full.insert("timestamp".into(), Value::String(crate::jsonutil::now_iso()));
        if let Some(o) = entry.as_object() {
            for (k, v) in o {
                full.insert(k.clone(), v.clone());
            }
        }
        if let Some(arr) = state.get_mut("syncLogs").and_then(|x| x.as_array_mut()) {
            arr.insert(0, Value::Object(full));
            if arr.len() > 100 {
                arr.truncate(100);
            }
        }
    }

    fn write_atomic(path: &Path, v: &Value) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = format!(
            "{}.tmp.{}.{}",
            path.display(),
            std::process::id(),
            chrono::Utc::now().timestamp_millis()
        );
        if let Ok(pretty) = serde_json::to_string_pretty(v) {
            if std::fs::write(&tmp, pretty).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
}

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use state::AppState;
use thumbs::{ThumbPatch, StoreThumbnailResult};

// ---------------------------------------------------------------------------
// Helper: env + AppState berbasis tempdir (env dijaga mutex agar tidak balapan)
// ---------------------------------------------------------------------------

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn seed_store_json() -> Value {
    json!({
        "adminCredentialHash": null,
        "adminTokenVersion": 1,
        "users": [],
        "videos": [],
        "products": [],
        "keywords": [],
        "syncLogs": [],
        "productRequests": [],
        "settings": { "dailyProductRequestLimit": 10 },
        "syncVersion": 1,
    })
}

fn write_store(path: &std::path::Path, v: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

fn make_app(dir: &tempfile::TempDir, store: &Value) -> Arc<AppState> {
    let store_path = dir.path().join("katalis-store.json");
    write_store(&store_path, store);
    std::env::set_var("KATALIS_STORE_PATH", &store_path);
    std::env::remove_var("KATALIS_THUMB_LOCAL_DIR");
    std::env::remove_var("KATALIS_LIVE_ENRICH");
    let config = config::Config::load();
    Arc::new(AppState::new(config))
}

fn thumbs_root(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("thumbs")
}

fn read_store(path: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn store_path_of(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("katalis-store.json")
}

async fn response_bytes(resp: axum::response::Response) -> (u16, axum::http::HeaderMap, Value) {
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: Value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, headers, body)
}

fn sample_video(id: &str, status: &str, image: &str) -> Value {
    json!({
        "id": id,
        "caption": format!("Konten {}", id),
        "thumbnailStatus": status,
        "image": image,
        "tiktokUrl": format!("https://www.tiktok.com/@demo/video/{}", id),
    })
}

fn sample_product(id: &str, status: &str, image: &str) -> Value {
    json!({
        "id": id,
        "name": format!("Produk {}", id),
        "thumbnailStatus": status,
        "image": image,
    })
}

// ---------------------------------------------------------------------------
// 1) Allowlist host — vektor dari lib/thumbnails.test.ts
// ---------------------------------------------------------------------------

#[test]
fn allowlist_host_thumbnail_hanya_tiktok_cdn() {
    assert!(thumbs::host_matches_allowlist("p16-sign.tiktokcdn.com"));
    assert!(thumbs::host_matches_allowlist("www.tiktok.com"));
    assert!(!thumbs::host_matches_allowlist("example.com"));
    assert!(!thumbs::host_matches_allowlist("tiktokcdn.com.evil.com"));
    assert!(thumbs::host_matches_allowlist("v16-webapp.tiktokcdn.com"));
    assert!(thumbs::host_matches_allowlist("ibytedtos.com"));
    assert!(thumbs::host_matches_allowlist("ibytedtos.com".to_uppercase().as_str()));
}

// ---------------------------------------------------------------------------
// 2) Blokir IP privat — vektor TS + penguatan spek R3
// ---------------------------------------------------------------------------

#[test]
fn blokir_ip_privat_loopback_link_local() {
    // vektor TS
    assert!(thumbs::is_private_or_blocked_ip("10.0.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("127.0.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("169.254.1.1"));
    assert!(thumbs::is_private_or_blocked_ip("192.168.1.1"));
    assert!(thumbs::is_private_or_blocked_ip("::1"));
    assert!(!thumbs::is_private_or_blocked_ip("8.8.8.8"));

    // penguatan R3
    assert!(thumbs::is_private_or_blocked_ip("0.1.2.3"));
    assert!(thumbs::is_private_or_blocked_ip("100.64.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("100.127.255.255"));
    assert!(thumbs::is_private_or_blocked_ip("172.16.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("172.31.255.1"));
    assert!(!thumbs::is_private_or_blocked_ip("172.32.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("224.0.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("255.255.255.255"));
    assert!(thumbs::is_private_or_blocked_ip("::"));
    assert!(thumbs::is_private_or_blocked_ip("fe80::1"));
    assert!(thumbs::is_private_or_blocked_ip("fc00::1"));
    assert!(thumbs::is_private_or_blocked_ip("fd12:3456::1"));
    // IPv4-mapped ::ffff: (penguatan, tidak tertangani TS asli)
    assert!(thumbs::is_private_or_blocked_ip("::ffff:10.0.0.1"));
    assert!(thumbs::is_private_or_blocked_ip("::ffff:127.0.0.1"));
    assert!(!thumbs::is_private_or_blocked_ip("::ffff:8.8.8.8"));
    assert!(!thumbs::is_private_or_blocked_ip("2001:db8::1"));
    // bukan IP valid -> blokir (paritas TS)
    assert!(thumbs::is_private_or_blocked_ip("bukan-ip"));
}

// ---------------------------------------------------------------------------
// 3) Magic bytes (port isAllowedImage)
// ---------------------------------------------------------------------------

#[test]
fn magic_bytes_cek_gambar() {
    let jpeg = vec![0xffu8, 0xd8, 0xff, 0xe0, 0, 1, 2, 3, 4, 5, 6, 7];
    assert_eq!(thumbs::is_allowed_image(&jpeg), Ok("image/jpeg"));

    let png = vec![0x89u8, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 1, 2, 3];
    assert_eq!(thumbs::is_allowed_image(&png), Ok("image/png"));

    let mut webp = b"RIFF\x00\x00\x00\x00WEBP".to_vec();
    webp.extend_from_slice(b"VP8 ");
    assert_eq!(thumbs::is_allowed_image(&webp), Ok("image/webp"));

    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00".to_vec();
    assert_eq!(
        thumbs::is_allowed_image(&gif),
        Err("Magic bytes bukan JPEG/PNG/WebP.".to_string())
    );

    let pendek = vec![0xffu8, 0xd8, 0xff];
    assert_eq!(
        thumbs::is_allowed_image(&pendek),
        Err("File gambar terlalu kecil.".to_string())
    );
}

// ---------------------------------------------------------------------------
// 4) Validasi key thumbnail
// ---------------------------------------------------------------------------

#[test]
fn validasi_key_thumbnail() {
    assert!(thumbs::is_valid_thumb_key("abc.webp"));
    assert!(thumbs::is_valid_thumb_key("2cf24dba5fb0a30e26e83b2ac5b9e29e.webp"));
    assert!(thumbs::is_valid_thumb_key("2cf24dba5fb0a30e26e83b2ac5b9e29e-sm.webp"));
    assert!(thumbs::is_valid_thumb_key("x.WEBP")); // ext di-lowercase (paritas TS)
    assert!(thumbs::is_valid_thumb_key("webp")); // tanpa titik: ext = "webp" (paritas TS)

    assert!(!thumbs::is_valid_thumb_key("abc.png"));
    assert!(!thumbs::is_valid_thumb_key("abc.jpg"));
    assert!(!thumbs::is_valid_thumb_key(""));
    assert!(!thumbs::is_valid_thumb_key("sub/abc.webp"));
    assert!(!thumbs::is_valid_thumb_key(".."));
    assert!(!thumbs::is_valid_thumb_key("../abc.webp"));
    assert!(!thumbs::is_valid_thumb_key("abc../webp"));
    assert!(!thumbs::is_valid_thumb_key("a..webp"));
}

// ---------------------------------------------------------------------------
// 5) Hash konten + ekstraksi video_id (vektor TS)
// ---------------------------------------------------------------------------

#[test]
fn hash_konten_sha256_32_karakter() {
    assert_eq!(thumbs::hash_thumbnail_content(b"hello"), "2cf24dba5fb0a30e26e83b2ac5b9e29e");
    let h = thumbs::hash_thumbnail_content(b"");
    assert_eq!(h.len(), 32);
}

#[test]
fn ekstraksi_video_id_dari_nama_file() {
    assert_eq!(thumbs::extract_video_id_from_filename("7719991112223334441.jpg"), "7719991112223334441");
    assert_eq!(thumbs::extract_video_id_from_filename("video-7719991112223334441.webp"), "7719991112223334441");
    assert_eq!(thumbs::extract_video_id_from_filename("thumbnail.png"), "");
}

// ---------------------------------------------------------------------------
// 6) Validasi URL (bagian sinkron assertSafeUrl) + keputusan redirect
// ---------------------------------------------------------------------------

#[test]
fn validasi_url_thumbnail() {
    assert_eq!(
        thumbs::validate_thumb_url("http://p16-sign.tiktokcdn.com/a.webp"),
        Err("URL thumbnail wajib menggunakan https://.".to_string())
    );
    assert!(thumbs::validate_thumb_url("https://example.com/a.webp")
        .unwrap_err()
        .contains("tidak ada dalam allowlist thumbnail"));
    assert!(thumbs::validate_thumb_url("https://tiktokcdn.com.evil.com/a.webp").is_err());
    assert_eq!(
        thumbs::validate_thumb_url("bukan url"),
        Err("URL thumbnail tidak valid.".to_string())
    );
    assert!(thumbs::validate_thumb_url("https://www.tiktok.com/").is_ok());
    assert!(thumbs::validate_thumb_url("https://p16-sign.tiktokcdn.com/img/a.webp?x=1").is_ok());
}

#[test]
fn keputusan_redirect() {
    let base = url::Url::parse("https://v16-webapp.tiktokcdn.com/a/b.webp").unwrap();
    assert_eq!(
        thumbs::redirect_target(&base, None, 3),
        Err("Redirect tanpa Location.".to_string())
    );
    assert_eq!(
        thumbs::redirect_target(&base, Some("https://x.tiktokcdn.com/y.webp"), 0),
        Err("Terlalu banyak redirect.".to_string())
    );
    let next = thumbs::redirect_target(&base, Some("/img/c.webp"), 3).unwrap().unwrap();
    assert_eq!(next.as_str(), "https://v16-webapp.tiktokcdn.com/img/c.webp");
    let abs = thumbs::redirect_target(&base, Some("https://p16-sign.tiktokcdn.com/z.webp"), 1)
        .unwrap()
        .unwrap();
    assert_eq!(abs.as_str(), "https://p16-sign.tiktokcdn.com/z.webp");
}

// ---------------------------------------------------------------------------
// 7) SSRF: blokir sebelum koneksi (tanpa jaringan)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ssrf_http_ditolak_sebelum_koneksi() {
    let err = thumbs::download_image_safe("http://127.0.0.1:9/img.png")
        .await
        .unwrap_err();
    assert_eq!(err, "URL thumbnail wajib menggunakan https://.");
}

#[tokio::test]
async fn ssrf_host_non_allowlist_ditolak_sebelum_dns() {
    let err = thumbs::download_image_safe("https://127.0.0.1:9/img.png")
        .await
        .unwrap_err();
    assert!(err.contains("tidak ada dalam allowlist thumbnail"));
}

#[tokio::test]
async fn ssrf_dns_ip_privat_diblokir() {
    // Resolusi numerik 127.0.0.1 tidak menyentuh jaringan.
    let err = thumbs::resolve_safe_addrs("127.0.0.1").await.unwrap_err();
    assert_eq!(
        err,
        "Host thumbnail mengarah ke IP privat/loopback/link-local."
    );
    let err = thumbs::resolve_safe_addrs("0.0.0.0").await.unwrap_err();
    assert_eq!(
        err,
        "Host thumbnail mengarah ke IP privat/loopback/link-local."
    );
}

// ---------------------------------------------------------------------------
// 8) Processing: resize cover 9:16 + encode + fallback JPEG >200KB
// ---------------------------------------------------------------------------

fn gradient_png(w: u32, h: u32) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(
                x,
                y,
                image::Rgb([(x % 256) as u8, ((y * 2) % 256) as u8, ((x + y) % 256) as u8]),
            );
        }
    }
    let dyn_img = image::DynamicImage::ImageRgb8(img);
    let mut out = std::io::Cursor::new(Vec::new());
    dyn_img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Noise deterministik (LCG) — WebP lossless pasti jauh > 200KB.
fn noise_png(w: u32, h: u32) -> Vec<u8> {
    let mut seed: u64 = 0x2545F4914F6CDD1D;
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for _ in 0..(w * h) {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let r = (seed >> 33) as u8;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let g = (seed >> 33) as u8;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let b = (seed >> 33) as u8;
        px.push(r);
        px.push(g);
        px.push(b);
    }
    let img = image::RgbImage::from_raw(w, h, px).unwrap();
    let dyn_img = image::DynamicImage::ImageRgb8(img);
    let mut out = std::io::Cursor::new(Vec::new());
    dyn_img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn proses_thumbnail_cover_9_16() {
    let input = gradient_png(800, 1200);
    let processed = thumbs::process_thumbnail(&input).unwrap();
    assert_eq!(processed.main_ext, "webp");

    let main = image::load_from_memory(&processed.main).unwrap();
    assert_eq!((main.width(), main.height()), (540, 960));
    assert_eq!(thumbs::is_allowed_image(&processed.main), Ok("image/webp"));

    let small = image::load_from_memory(&processed.small).unwrap();
    assert_eq!((small.width(), small.height()), (270, 480));
}

#[test]
fn proses_thumbnail_selalu_webp_lossy_paritas_ts() {
    let input = noise_png(540, 960);
    let processed = thumbs::process_thumbnail(&input).unwrap();
    assert_eq!(processed.main_ext, "webp", "paritas TS: sharp webp lossy q82");
    assert_eq!(thumbs::is_allowed_image(&processed.main), Ok("image/webp"));

    // Gambar realistis (gradien halus) → WebP lossy q82 jauh di bawah 200KB.
    let gradient = thumbs::process_thumbnail(&gradient_png(800, 1200)).unwrap();
    assert_eq!(gradient.main_ext, "webp");
    assert!(gradient.main.len() < 200 * 1024, "ukuran webp gradien = {} bytes", gradient.main.len());

    // Noise murni = worst-case codec: tetap WebP valid (tanpa fallback JPEG, paritas TS).
    let processed = thumbs::process_thumbnail(&noise_png(540, 960)).unwrap();
    assert_eq!(processed.main_ext, "webp");
    assert!(image::load_from_memory(&processed.main).is_ok());
}

#[test]
fn simpan_thumbnail_content_hash_dan_varian_kecil() {
    let dir = tempfile::tempdir().unwrap();
    let input = gradient_png(640, 800);
    let stored: StoreThumbnailResult = thumbs::store_thumbnail_buffer_in(dir.path(), &input).unwrap();

    assert_eq!((stored.width, stored.height), (540, 960));
    assert!(stored.key.ends_with(".webp"));
    assert_eq!(stored.small_key, format!("{}-sm.webp", stored.key.trim_end_matches(".webp")));
    assert_eq!(
        stored.key,
        format!("{}.webp", thumbs::hash_thumbnail_content(
            &thumbs::process_thumbnail(&input).unwrap().main
        ))
    );
    assert!(dir.path().join(&stored.key).exists());
    assert!(dir.path().join(&stored.small_key).exists());

    // Paritas TS: noise pun tetap .webp (tanpa fallback JPEG) + varian kecil -sm.webp
    let stored_noise = thumbs::store_thumbnail_buffer_in(dir.path(), &noise_png(540, 960)).unwrap();
    assert!(stored_noise.key.ends_with(".webp"));
    assert!(stored_noise.small_key.ends_with("-sm.webp"));
    assert!(dir.path().join(&stored_noise.key).exists());
    assert!(dir.path().join(&stored_noise.small_key).exists());
}

#[test]
fn file_thumbnail_put_get_delete_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    thumbs::put_thumb_file(dir.path(), "abc.webp", b"data-thumbnail").unwrap();
    assert_eq!(thumbs::get_thumb_file(dir.path(), "abc.webp"), Some(b"data-thumbnail".to_vec()));
    assert_eq!(thumbs::get_thumb_file(dir.path(), "tidak-ada.webp"), None);
    thumbs::delete_thumb_file(dir.path(), "abc.webp");
    assert_eq!(thumbs::get_thumb_file(dir.path(), "abc.webp"), None);
}

// ---------------------------------------------------------------------------
// 9) handle_get_thumb — port route GET
// ---------------------------------------------------------------------------

#[tokio::test]
async fn get_thumb_valid_memiliki_header_paritas_ts() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &seed_store_json());
    let root = thumbs_root(&dir);
    thumbs::put_thumb_file(&root, "abc.webp", b"0123456789abcdef").unwrap();

    let resp = thumbs::handle_get_thumb(Arc::clone(&app), "abc.webp").await.unwrap();
    let (status, headers, _) = response_bytes(resp).await;
    assert_eq!(status, 200);
    assert_eq!(headers.get("content-type").unwrap(), "image/webp");
    assert_eq!(headers.get("cache-control").unwrap(), "public, max-age=31536000, immutable");
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(headers.get("content-length").unwrap(), "16");
}

#[tokio::test]
async fn get_thumb_key_invalid_400_dan_tidak_ada_404() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &seed_store_json());

    let err = thumbs::handle_get_thumb(Arc::clone(&app), "abc.png").await.unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(err.body, json!({ "error": "Kunci thumbnail tidak valid." }));

    let err = thumbs::handle_get_thumb(Arc::clone(&app), "../escape.webp").await.unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(err.body, json!({ "error": "Kunci thumbnail tidak valid." }));

    let err = thumbs::handle_get_thumb(Arc::clone(&app), "sub/abc.webp").await.unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::BAD_REQUEST);

    let err = thumbs::handle_get_thumb(Arc::clone(&app), "hilang.webp").await.unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::NOT_FOUND);
    assert_eq!(err.body, json!({ "error": "Thumbnail tidak ditemukan." }));
}

// ---------------------------------------------------------------------------
// 10) updateVideoThumbnail / updateProductThumbnail (store)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn update_video_thumbnail_menerapkan_patch_dan_log() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    store["videos"] = json!([sample_video("111", "pending", "https://example.com/v1.webp")]);
    store["products"] = json!([sample_product("P1", "pending", "https://example.com/p1.webp")]);
    let app = make_app(&dir, &store);
    let path = store_path_of(&dir);

    let ok = thumbs::update_video_thumbnail(
        &app,
        "111",
        ThumbPatch { key: Some("hash11.webp"), status: Some("ok"), source: Some("url") },
    )
    .unwrap();
    assert!(ok);

    let state = read_store(&path);
    let video = &state["videos"][0];
    assert_eq!(video["thumbnailKey"], "hash11.webp");
    assert_eq!(video["image"], "/api/thumbs/hash11.webp");
    assert_eq!(video["thumbnailStatus"], "ready");
    assert_eq!(video["thumbnailSource"], "url");
    assert!(video["thumbnailUpdatedAt"].is_string());
    assert_eq!(state["syncVersion"], 2);
    assert_eq!(state["syncLogs"][0]["section"], "thumbnails");
    assert_eq!(state["syncLogs"][0]["summary"], "Thumbnail video 111: tersimpan");
    assert_eq!(state["syncLogs"][0]["result"], "success");
    assert_eq!(state["syncLogs"][0]["engine"], "typescript");
    assert_eq!(state["syncLogs"][0]["targetId"], "111");
}

#[tokio::test]
async fn update_video_thumbnail_status_tanpa_key() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    let mut video = sample_video("222", "ready", "/api/thumbs/ada.webp");
    video["thumbnailKey"] = json!("ada.webp"); // key sudah ada sebelumnya
    store["videos"] = json!([video]);
    let app = make_app(&dir, &store);
    let path = store_path_of(&dir);

    thumbs::update_video_thumbnail(
        &app,
        "222",
        ThumbPatch { key: None, status: Some("missing"), source: Some("oembed") },
    )
    .unwrap();

    let state = read_store(&path);
    let video = &state["videos"][0];
    assert_eq!(video["thumbnailStatus"], "missing");
    assert_eq!(video["thumbnailSource"], "oembed");
    assert_eq!(video["thumbnailKey"], "ada.webp"); // tidak dihapus (paritas TS)
    assert!(video["thumbnailUpdatedAt"].is_string());
}

#[tokio::test]
async fn update_video_thumbnail_tidak_ditemukan_tidak_bump_sync_version() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    store["videos"] = json!([sample_video("333", "pending", "https://example.com/v3.webp")]);
    let app = make_app(&dir, &store);
    let path = store_path_of(&dir);

    let ok = thumbs::update_video_thumbnail(
        &app,
        "404",
        ThumbPatch { key: Some("h.webp"), status: Some("ok"), source: Some("url") },
    )
    .unwrap();
    assert!(!ok);
    assert_eq!(read_store(&path)["syncVersion"], 1); // TS: early return tanpa saveAndEmit
}

#[tokio::test]
async fn update_product_thumbnail_menerapkan_patch() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    store["products"] = json!([sample_product("P1", "pending", "https://example.com/p1.webp")]);
    let app = make_app(&dir, &store);
    let path = store_path_of(&dir);

    let ok = thumbs::update_product_thumbnail(
        &app,
        "P1",
        ThumbPatch { key: Some("hashp1.webp"), status: Some("ok"), source: Some("url") },
    )
    .unwrap();
    assert!(ok);

    let state = read_store(&path);
    let product = &state["products"][0];
    assert_eq!(product["thumbnailKey"], "hashp1.webp");
    assert_eq!(product["image"], "/api/thumbs/hashp1.webp");
    assert_eq!(product["thumbnailStatus"], "ready");
    assert_eq!(state["syncLogs"][0]["summary"], "Thumbnail produk P1: tersimpan");
}

// ---------------------------------------------------------------------------
// 11) enrichPendingThumbnails — gagal tanpa jaringan (host non-allowlist)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn enrich_pending_gagal_aman_tanpa_jaringan() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    store["videos"] = json!([
        sample_video("111", "pending", "https://example.com/v1.webp"),
        sample_video("222", "ready", "/api/thumbs/ok.webp"), // bukan kandidat
    ]);
    store["products"] = json!([
        sample_product("P1", "missing", "https://example.com/p1.webp"),
    ]);
    let app = make_app(&dir, &store);
    let path = store_path_of(&dir);

    let counts = thumbs::enrich_pending_thumbnails(&app, 24).await.unwrap();
    assert_eq!(counts.processed, 2);
    assert_eq!(counts.ok, 0);
    assert_eq!(counts.failed, 2);

    // Paritas TS: kegagalan enrich TIDAK mengubah status item (hanya hasil counts).
    let state = read_store(&path);
    assert_eq!(state["videos"][0]["thumbnailStatus"], "pending");
    assert_eq!(state["videos"][1]["thumbnailStatus"], "ready"); // tak tersentuh
    assert_eq!(state["products"][0]["thumbnailStatus"], "missing");
}

#[tokio::test]
async fn enrich_pending_menghormati_limit() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    store["videos"] = json!([
        sample_video("1", "pending", "https://example.com/1.webp"),
        sample_video("2", "pending", "https://example.com/2.webp"),
        sample_video("3", "pending", "https://example.com/3.webp"),
    ]);
    let app = make_app(&dir, &store);

    let counts = thumbs::enrich_pending_thumbnails(&app, 2).await.unwrap();
    assert_eq!(counts.processed, 2);
}

// ---------------------------------------------------------------------------
// 12) oEmbed fallback (env gate, tanpa jaringan)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn oembed_tanpa_live_enrich_tidak_menyentuh_jaringan() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    std::env::remove_var("KATALIS_LIVE_ENRICH");
    let out = thumbs::fetch_oembed_thumbnail("https://www.tiktok.com/@demo/video/123").await;
    assert_eq!(out.unwrap(), None);
}

#[tokio::test]
async fn oembed_url_tiktok_tidak_valid_melempar_error() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // Dengan live enrich aktif, validasi URL berjalan SEBELUM jaringan → error aman offline.
    std::env::set_var("KATALIS_LIVE_ENRICH", "true");
    let err = thumbs::fetch_oembed_thumbnail("http://www.tiktok.com/@x/video/1")
        .await
        .unwrap_err();
    assert_eq!(err, "URL thumbnail wajib menggunakan https://.");
    std::env::remove_var("KATALIS_LIVE_ENRICH");
}

// ---------------------------------------------------------------------------
// 13) handle_admin_thumbnails — GET daftar + POST aksi + DELETE
// ---------------------------------------------------------------------------

fn admin_store() -> Value {
    let mut store = seed_store_json();
    store["videos"] = json!([
        sample_video("111", "ready", "/api/thumbs/ok.webp"),
        sample_video("222", "pending", "https://example.com/v2.webp"),
        sample_video("333", "missing", "https://example.com/v3.webp"),
        sample_video("444", "failed", "https://example.com/v4.webp"),
    ]);
    store
}

#[tokio::test]
async fn admin_get_daftar_bentuk_persis_ts() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());

    let resp = thumbs::handle_admin_thumbnails_with_filter(Arc::clone(&app), "GET", None, "all")
        .await
        .unwrap();
    let (status, headers, body) = response_bytes(resp).await;
    assert_eq!(status, 200);
    assert_eq!(headers.get("cache-control").unwrap(), "no-store");
    assert_eq!(body["ok"], true);
    assert!(body["warning"].is_null());
    assert_eq!(body["counts"]["all"], 4);
    assert_eq!(body["counts"]["ready"], 1);
    assert_eq!(body["counts"]["pending"], 1);
    assert_eq!(body["counts"]["missing"], 2);
    assert_eq!(body["videos"].as_array().unwrap().len(), 4);
    let first = &body["videos"][0];
    assert_eq!(first["id"], "111");
    assert_eq!(first["caption"], "Konten 111");
    assert_eq!(first["thumbnailStatus"], "ready");
    assert_eq!(first["image"], "/api/thumbs/ok.webp");

    let resp = thumbs::handle_admin_thumbnails_with_filter(Arc::clone(&app), "GET", None, "pending")
        .await
        .unwrap();
    let (_, _, body) = response_bytes(resp).await;
    assert_eq!(body["videos"].as_array().unwrap().len(), 1);
    assert_eq!(body["videos"][0]["id"], "222");

    let resp = thumbs::handle_admin_thumbnails_with_filter(Arc::clone(&app), "GET", None, "missing")
        .await
        .unwrap();
    let (_, _, body) = response_bytes(resp).await;
    let ids: Vec<&str> = body["videos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["333", "444"]);
}

#[tokio::test]
async fn admin_get_slice_300() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut store = seed_store_json();
    let videos: Vec<Value> = (0..305)
        .map(|i| sample_video(&format!("v{i}"), "ready", "/api/thumbs/x.webp"))
        .collect();
    store["videos"] = Value::Array(videos);
    let app = make_app(&dir, &store);

    let resp = thumbs::handle_admin_thumbnails_with_filter(Arc::clone(&app), "GET", None, "all")
        .await
        .unwrap();
    let (_, _, body) = response_bytes(resp).await;
    assert_eq!(body["counts"]["all"], 305);
    assert_eq!(body["videos"].as_array().unwrap().len(), 300);
}

#[tokio::test]
async fn admin_post_aksi_tidak_dikenal_400() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());

    let body = json!({ "action": "aneh" });
    let err = thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", Some(&body))
        .await
        .unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(err.body, json!({ "ok": false, "error": "Aksi thumbnail tidak dikenal." }));
}

#[tokio::test]
async fn admin_post_oembed_tanpa_videoid_400() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());

    let body = json!({ "action": "oembed" });
    let err = thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", Some(&body))
        .await
        .unwrap_err();
    assert_eq!(err.body, json!({ "ok": false, "error": "videoId wajib diisi." }));
}

#[tokio::test]
async fn admin_post_oembed_env_gate_akan_set_missing() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());
    let path = store_path_of(&dir);

    let body = json!({ "action": "oembed", "videoId": "222" });
    let resp = thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", Some(&body))
        .await
        .unwrap();
    let (status, _, body) = response_bytes(resp).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    assert_eq!(body["videoId"], "222");

    let state = read_store(&path);
    assert_eq!(state["videos"][1]["thumbnailStatus"], "missing");
    assert_eq!(state["videos"][1]["thumbnailSource"], "oembed");
}

#[tokio::test]
async fn admin_post_replace_butuh_videoid_dan_url() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());

    let body = json!({ "action": "replace", "videoId": "222" });
    let err = thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", Some(&body))
        .await
        .unwrap_err();
    assert_eq!(err.body, json!({ "ok": false, "error": "videoId dan url wajib diisi." }));

    // URL non-allowlist → gagal aman (tanpa jaringan), video jadi failed.
    let path = store_path_of(&dir);
    let body = json!({ "action": "url", "videoId": "222", "url": "https://example.com/x.webp" });
    let resp = thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", Some(&body))
        .await
        .unwrap();
    let (status, _, body) = response_bytes(resp).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    assert_eq!(body["videoId"], "222");
    assert_eq!(read_store(&path)["videos"][1]["thumbnailStatus"], "failed");
}

#[tokio::test]
async fn admin_post_retry_bentuk_persis_ts() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());

    let body = json!({ "action": "retry" });
    let resp = thumbs::handle_admin_thumbnails(Arc::clone(&app), "POST", Some(&body))
        .await
        .unwrap();
    let (status, _, body) = response_bytes(resp).await;
    assert_eq!(status, 200);
    // Paritas TS: { ...result, ok: true, warning } — kandidat = pending/missing + https
    // (111 ready & 444 failed bukan kandidat) → processed = 2, tanpa jaringan → failed = 2.
    assert_eq!(body["processed"], 2);
    assert_eq!(body["ok"], true);
    assert_eq!(body["failed"], 2);
    assert!(body["warning"].is_null());
}

#[tokio::test]
async fn admin_delete_set_missing() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let app = make_app(&dir, &admin_store());
    let path = store_path_of(&dir);

    let body = json!({ "videoId": "111" });
    let resp = thumbs::handle_admin_thumbnails(Arc::clone(&app), "DELETE", Some(&body))
        .await
        .unwrap();
    let (status, _, body) = response_bytes(resp).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(read_store(&path)["videos"][0]["thumbnailStatus"], "missing");

    let body = json!({});
    let err = thumbs::handle_admin_thumbnails(Arc::clone(&app), "DELETE", Some(&body))
        .await
        .unwrap_err();
    assert_eq!(err.body, json!({ "ok": false, "error": "videoId wajib diisi." }));

    let err = thumbs::handle_admin_thumbnails(Arc::clone(&app), "DELETE", None)
        .await
        .unwrap_err();
    assert_eq!(err.body, json!({ "ok": false, "error": "Payload JSON tidak valid." }));
}

// ---------------------------------------------------------------------------
// 14) runWithConcurrency — urutan hasil + limit worker
// ---------------------------------------------------------------------------

#[tokio::test]
async fn run_with_concurrency_terurut_dan_berbatas() {
    type Fut = std::pin::Pin<Box<dyn std::future::Future<Output = Result<usize, String>> + Send>>;
    let tasks: Vec<Box<dyn FnOnce() -> Fut>> = (0usize..10)
        .map(|i| -> Box<dyn FnOnce() -> Fut> {
            Box::new(move || {
                Box::pin(async move {
                    tokio::time::sleep(std::time::Duration::from_millis((10 - i) as u64)).await;
                    Ok(i)
                }) as Fut
            })
        })
        .collect();
    let results = thumbs::run_with_concurrency(tasks, 4).await;
    let values: Vec<usize> = results.into_iter().map(|r| r.unwrap()).collect();
    assert_eq!(values, (0usize..10).collect::<Vec<usize>>());

    let kosong: Vec<Box<dyn FnOnce() -> Fut>> = vec![];
    assert!(thumbs::run_with_concurrency(kosong, 4).await.is_empty());
}

// ---------------------------------------------------------------------------
// 15) Peringatan storage (port getThumbnailStorageWarning)
// ---------------------------------------------------------------------------

#[test]
fn peringatan_storage_hanya_di_production() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let prev = std::env::var("NODE_ENV").ok();
    std::env::set_var("NODE_ENV", "production");
    std::env::remove_var("NEXT_PHASE");
    assert!(thumbs::get_thumbnail_storage_warning().is_string());
    std::env::set_var("NEXT_PHASE", "phase-production-build");
    assert!(thumbs::get_thumbnail_storage_warning().is_null());
    std::env::remove_var("NODE_ENV");
    std::env::remove_var("NEXT_PHASE");
    assert!(thumbs::get_thumbnail_storage_warning().is_null());
    if let Some(v) = prev {
        std::env::set_var("NODE_ENV", v);
    }
}
