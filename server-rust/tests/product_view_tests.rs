//! [MILIK AGEN R2] Integration tests Product View — port vektor uji dari
//! lib/product-view-service.test.ts + lib/product-view-live.test.ts.
//!
//! Krate utama katalis-server adalah binari (tanpa lib.rs), sehingga modul
//! yang diuji disertakan langsung via #[path]. Daftar modul di sini HARUS
//! sama seperti deklarasi `mod` di src/main.rs untuk modul yang dirujuk
//! `crate::...` di file sumber (agar path crate tetap valid).

#[path = "../src/config.rs"]
mod config;
#[path = "../src/error.rs"]
mod error;
#[path = "../src/jsonutil.rs"]
mod jsonutil;
#[path = "../src/state.rs"]
mod state;
#[path = "../src/auth.rs"]
mod auth;
#[path = "../src/types.rs"]
mod types;
#[path = "../src/taxonomy.rs"]
mod taxonomy;
#[path = "../src/store.rs"]
mod store;
#[path = "../src/product_view.rs"]
mod product_view;

mod util {
    use serde_json::Value;

    /// Wrapper ergonomis di atas helper jsonutil (hanya untuk file test ini).
    pub trait JsonUtilExt {
        fn get_str(&self, key: &str) -> Option<&str>;
        fn get_array(&self, key: &str) -> Option<&Vec<Value>>;
    }

    impl JsonUtilExt for Value {
        fn get_str(&self, key: &str) -> Option<&str> {
            crate::jsonutil::get_str(self, key)
        }
        fn get_array(&self, key: &str) -> Option<&Vec<Value>> {
            crate::jsonutil::get_array(self, key)
        }
    }
}

use std::sync::Arc;

use once_cell::sync::Lazy;
use serde_json::{json, Value};
use util::JsonUtilExt as _;

use product_view::{
    build_candidate_urls, build_fallback_product_view_data, extract_product_view_from_html,
    fetch_product_view_live, get_product_view_entry, handle_download_image, handle_product_view,
    is_allowed_marketplace_url, is_marketplace_challenge_html, parse_product_input, ParsedKind,
    save_product_view_entry_from_live, upgrade_to_original_image_url,
};
use state::AppState;
use types::SessionUser;

const FIXTURE: &str = include_str!("../../tests/fixtures/pdp-real-sample.html");

// Stub halaman SSR challenge Tokopedia persis seperti respons aslinya
// (HTTP 200, ~700 byte, tanpa konten produk).
const SSR_CHALLENGE_STUB: &str = r#"<!doctype html>
<html>
  <head>
    <meta http-equiv="Content-Type" content="text/html; charset=utf-8">
    <meta name="robots" content="noindex, nofollow">
    <meta
      name="ssr-challenge-config"
      content="eyJ2ZXJzaW9uIjoxLCJzZWVkIjoiOTA2MzQ1NzY5NTIxY2M1MThkNDk4ZTNmOWIyNWYwN2RkNTcwMjBlYiIsInBvdyI6eyJhbGciOiJzaGEyNTYtbGVhZGluZy16ZXJvLXYxIiwiZGlmZmljdWx0eSI6MTJ9fQ"
    >
    <script
      charset="utf-8"
      src="https://sf16-website-login.neutral.ttwstatic.com/obj/tiktok_web_login_static/oec/unisec/ssr/1.0.0.10/sg/index.js"
    ></script>
  </head>
  <body></body>
</html>"#;

fn test_app(store_file: &std::path::Path) -> Arc<AppState> {
    std::env::set_var("KATALIS_STORE_PATH", store_file);
    let config = config::Config::load();
    Arc::new(AppState::new(config))
}

fn session() -> SessionUser {
    SessionUser {
        id: "admin".into(),
        role: "admin".into(),
        name: "Administrator".into(),
        identifier: "Admin Secret Key".into(),
        expires_at: None,
        remaining_days: None,
    }
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

// ---------------------------------------------------------------------------
// parseProductInput (port product-view-service.test.ts)
// ---------------------------------------------------------------------------

#[test]
fn parse_product_input_accepts_all_documented_shapes() {
    // 19-digit ID preserved as string without precision loss
    let id_res = parse_product_input("  1738327764336346660  ");
    assert_eq!(id_res.kind, ParsedKind::Id);
    assert_eq!(id_res.product_id.as_deref(), Some("1738327764336346660"));

    // Share text with Tokopedia Shop semantic URL
    let share_res = parse_product_input(
        "Promo hari ini! Cek https://shop-id.tokopedia.com/pdp/product/1730809384388953990?source=share buruan!",
    );
    assert_eq!(share_res.kind, ParsedKind::Url);
    assert_eq!(share_res.product_id.as_deref(), Some("1730809384388953990"));

    // /pdp/<id> — bentuk yang dilaporkan user
    let pdp_res = parse_product_input("https://shop-id.tokopedia.com/pdp/1738843871477400700");
    assert_eq!(pdp_res.kind, ParsedKind::Url);
    assert_eq!(pdp_res.product_id.as_deref(), Some("1738843871477400700"));

    // Query param extraction
    let qp_res = parse_product_input(
        "https://shop.tiktok.com/view/item?item_id=1738327764336346660&region=ID",
    );
    assert_eq!(qp_res.kind, ParsedKind::Url);
    assert_eq!(qp_res.product_id.as_deref(), Some("1738327764336346660"));

    // Shortlink detection
    let short_res = parse_product_input("https://vt.tiktok.com/ZSY123abc/");
    assert_eq!(short_res.kind, ParsedKind::Shortlink);
    assert_eq!(
        short_res.extracted_url.as_deref(),
        Some("https://vt.tiktok.com/ZSY123abc/")
    );

    // SSRF / non-marketplace URL blocked
    assert_eq!(
        parse_product_input("http://127.0.0.1:8080/pdp/1738327764336346660").kind,
        ParsedKind::Invalid
    );
    assert_eq!(
        parse_product_input("https://evil.example.com/view/product/1738327764336346660").kind,
        ParsedKind::Invalid
    );
}

#[test]
fn build_candidate_urls_emit_prioritized_list() {
    let urls = build_candidate_urls(
        Some("1738327764336346660"),
        Some("https://www.tiktok.com/@shop/product/1738327764336346660"),
    );
    assert_eq!(
        urls,
        vec![
            "https://shop-id.tokopedia.com/pdp/product/1738327764336346660",
            "https://shop-id.tokopedia.com/pdp/1738327764336346660",
            "https://shop.tiktok.com/view/product/1738327764336346660",
            "https://www.tiktok.com/@shop/product/1738327764336346660",
        ]
    );
    assert!(is_allowed_marketplace_url(
        "https://shop-id.tokopedia.com/pdp/1738843871477400700"
    ));
    assert!(!is_allowed_marketplace_url("http://127.0.0.1:8080/pdp/x"));
}

#[test]
fn upgrade_to_original_image_url_upgrades_resized_cdn_urls() {
    let resized = "https://p16-oec-sg.ibyteimg.com/tos-alisg-i-aphluv4xwc-sg/55aeef0adcf74753a59d456dcb764382~tplv-aphluv4xwc-resize-webp:800:800.webp?dr=15582&t=555f072d";
    let orig_jpg = upgrade_to_original_image_url(resized, "jpeg");
    assert!(orig_jpg.contains("~tplv-aphluv4xwc-origin-jpeg.jpeg"));
    assert!(!orig_jpg.contains("resize-webp:800:800"));

    let orig_png = upgrade_to_original_image_url(resized, "png");
    assert!(orig_png.contains("~tplv-aphluv4xwc-origin-png.png"));

    let local_img = "/images/product_sunscreen_spf50.jpg";
    assert_eq!(upgrade_to_original_image_url(local_img, "jpeg"), local_img);
}

// ---------------------------------------------------------------------------
// isMarketplaceChallengeHtml + ekstraksi fixture nyata (port product-view-live.test.ts)
// ---------------------------------------------------------------------------

#[test]
fn challenge_stub_is_detected() {
    assert!(is_marketplace_challenge_html(SSR_CHALLENGE_STUB));
    assert!(is_marketplace_challenge_html(""));
    assert!(is_marketplace_challenge_html(
        "<html><head><title>Security Check</title></head></html>"
    ));
}

#[test]
fn real_fixture_extracts_complete_product_view() {
    // stub challenge tidak boleh menghasilkan data produk
    assert!(extract_product_view_from_html(
        SSR_CHALLENGE_STUB,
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

    assert_eq!(data.get_str("extractionSource"), Some("loaderData"));
    assert_eq!(data.get_str("platform"), Some("tokopedia_shop"));
    assert_eq!(data.get_str("productId"), Some("1738843871477400700"));
    let title = data.get_str("title").unwrap();
    assert!(title.contains("Micellar Water"), "judul tak terduga: {title}");

    let price = data.get("price").unwrap();
    let real = price.get_str("realPrice").unwrap();
    assert!(real.starts_with("Rp"), "realPrice: {real}");
    assert!(
        real[2..].chars().all(|c| c.is_ascii_digit() || c == '.'),
        "realPrice format id-ID: {real}"
    );
    if let Some(orig) = price.get_str("originalPrice") {
        assert!(orig.starts_with("Rp"));
    }

    assert!(data.get_array("images").unwrap().len() >= 1);
    assert!(!data
        .get("seller")
        .unwrap()
        .get_str("name")
        .unwrap()
        .is_empty());
    assert!(data.get_array("categories").unwrap().len() >= 2);
    assert!(data.get_array("skus").unwrap().len() >= 1);
}

#[test]
fn json_ld_fallback_without_inventing_metrics() {
    let json_ld = json!({
        "@context": "https://schema.org/",
        "@type": "ProductGroup",
        "productGroupID": "1738327764336346660",
        "name": "NIACELL+ 10% Niacinamide",
        "description": "Serum wajah",
        "image": ["https://p16-oec-sg.ibyteimg.com/tos-alisg/niacell.webp"],
        "offers": {"@type": "Offer", "priceCurrency": "IDR", "price": 49340},
    });
    let html = format!(
        r#"<html><head><title>Test Product</title><script type="application/ld+json">{}</script></head><body></body></html>"#,
        json_ld
    );
    let fallback = extract_product_view_from_html(
        &html,
        "1738327764336346660",
        "https://shop-id.tokopedia.com/pdp/product/1738327764336346660",
    )
    .expect("fallback json_ld");
    assert_eq!(fallback.get_str("extractionSource"), Some("json_ld"));
    assert_eq!(fallback.get_str("title"), Some("NIACELL+ 10% Niacinamide"));
    assert!(fallback.get("soldCount").unwrap().is_null());
    assert!(fallback.get("totalStock").unwrap().is_null());
    assert!(fallback.get("rating").unwrap().is_null());
}

// ---------------------------------------------------------------------------
// fetchProductViewLive — alur error & pesan. Kasus challenge marketplace:
// server Rust tanpa browser → ACCESS_RESTRICTED (port product-view-live.test.ts).
// ---------------------------------------------------------------------------

static ENV_LOCK: Lazy<std::sync::Mutex<()>> = Lazy::new(|| std::sync::Mutex::new(()));

#[tokio::test]
async fn fetch_live_challenge_stub_yields_access_restricted() {
    let tmp = tempfile::tempdir().unwrap();
    let app = {
        let _g = ENV_LOCK.lock().unwrap();
        let a = test_app(&tmp.path().join("store.json"));
        std::env::remove_var("KATALIS_STORE_PATH");
        a
    };
    // Jaringan sandbox dipakai apa adanya: Tokopedia membalas SSR challenge
    // stub (terverifikasi via curl) → alur harus mengembalikan
    // ACCESS_RESTRICTED. Bila jaringan mati total, lewati asersi jaringan.
    if tokio::net::lookup_host(("shop-id.tokopedia.com", 443))
        .await
        .is_err()
    {
        return;
    }
    let result =
        fetch_product_view_live(&app, "https://shop-id.tokopedia.com/pdp/1738843871477400700")
            .await;
    match result {
        Ok(_) => panic!("challenge stub tidak seharusnya menghasilkan data"),
        Err(f) => {
            assert_eq!(f.status, 502);
            assert_eq!(f.code, "ACCESS_RESTRICTED");
            assert!(f.error.contains("Security Check"));
        }
    }
}

#[tokio::test]
async fn handler_contract_invalid_and_fallback_paths() {
    let _g = ENV_LOCK.lock().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let app = test_app(&tmp.path().join("store.json"));
    let sess = session();

    // query kosong
    let err = handle_product_view(app.clone(), &sess, &json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(err.body.get("code").unwrap(), "INVALID_INPUT");
    assert_eq!(
        err.body.get("error").unwrap(),
        "Masukkan Product ID atau URL produk TikTok Shop."
    );

    // query terlalu panjang
    let err = handle_product_view(app.clone(), &sess, &json!({"query": "x".repeat(1300)}))
        .await
        .unwrap_err();
    assert_eq!(err.body.get("error").unwrap(), "Input terlalu panjang.");

    // seed katalog dengan entry (produk palsu → fetch live gagal → fallback 200)
    let fake_id = "9998777766665555444";
    let mut data = extract_product_view_from_html(
        FIXTURE,
        "1738843871477400700",
        "https://shop-id.tokopedia.com/pdp/1738843871477400700",
    )
    .unwrap();
    data.as_object_mut()
        .unwrap()
        .insert("productId".into(), json!(fake_id));
    assert!(save_product_view_entry_from_live(&app, &data));

    let resp = handle_product_view(
        app.clone(),
        &sess,
        &json!({"query": format!("https://shop-id.tokopedia.com/pdp/{fake_id}")}),
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body.get("ok").unwrap(), &json!(true));
    assert_eq!(body.pointer("/data/productId").unwrap(), &json!(fake_id));
    assert!(body
        .pointer("/data/title")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("Micellar Water"));
    assert!(body.get("campaignInsight").unwrap().is_object());

    std::env::remove_var("KATALIS_STORE_PATH");
}

// ---------------------------------------------------------------------------
// saveProductViewEntryFromLive + fallback stale (port product-view-live.test.ts)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn save_entry_from_live_and_build_fallback() {
    let _g = ENV_LOCK.lock().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let app = test_app(&tmp.path().join("store.json"));

    let data = extract_product_view_from_html(
        FIXTURE,
        "1738843871477400700",
        "https://shop-id.tokopedia.com/pdp/1738843871477400700",
    )
    .unwrap();
    let saved = save_product_view_entry_from_live(&app, &data);
    assert!(saved);

    let state = store::load_store(&app).unwrap();
    let entry = get_product_view_entry(&state, "1738843871477400700")
        .expect("entry harus tersimpan di katalog");

    let expected_harga = data
        .get("price")
        .and_then(|p| p.get("realPrice"))
        .and_then(|v| v.as_str())
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<i64>()
                .unwrap()
        })
        .unwrap();
    let campaign = entry.get("campaign").unwrap();
    assert_eq!(campaign.get("harga_idr").unwrap(), &json!(expected_harga));
    assert_eq!(
        campaign.get("total_sales").unwrap(),
        data.get("soldCount").unwrap()
    );
    assert!(!campaign.get_str("kategori").unwrap().is_empty());
    assert!(entry
        .pointer("/customProductView/title")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("Micellar Water"));
    assert!(entry.get("updatedAt").unwrap().as_str().unwrap().len() > 0);

    let fallback = build_fallback_product_view_data(entry, &state);
    assert!(fallback.get_str("title").unwrap().contains("Micellar Water"));
    assert_eq!(
        fallback.pointer("/price/realPrice").unwrap(),
        &json!(format!("Rp{}", product_view::format_id_id(expected_harga as f64)))
    );
    assert_eq!(
        fallback.get("soldCount").unwrap(),
        data.get("soldCount").unwrap()
    );
    assert!(fallback.get_array("images").unwrap().len() >= 1);

    std::env::remove_var("KATALIS_STORE_PATH");
}

// ---------------------------------------------------------------------------
// download-image contract
// ---------------------------------------------------------------------------

#[tokio::test]
async fn download_image_contract_paths() {
    let _g = ENV_LOCK.lock().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let app = test_app(&tmp.path().join("store.json"));

    let resp = handle_download_image(app.clone(), "", None, "jpeg")
        .await
        .unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(body.get("error").unwrap(), "Parameter URL gambar wajib diisi.");

    // path traversal ditolak
    let resp = handle_download_image(app.clone(), "/images/../../.signing-key", None, "jpeg")
        .await
        .unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(body.get("error").unwrap(), "Path gambar tidak valid.");

    // file lokal tidak ada → 404
    let resp = handle_download_image(app.clone(), "/images/tidak-ada-xyz.jpg", None, "jpeg")
        .await
        .unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(body.get("error").unwrap(), "File gambar tidak ditemukan.");

    // domain tidak diizinkan
    let resp = handle_download_image(app.clone(), "https://evil.example.com/a.jpg", None, "jpeg")
        .await
        .unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("error").unwrap(),
        "Domain gambar tidak diizinkan untuk diunduh."
    );

    std::env::remove_var("KATALIS_STORE_PATH");
}
