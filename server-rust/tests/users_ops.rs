//! [MILIK AGEN R4] Uji integrasi endpoint users + admin-ops (HTTP live).
//! Menjalankan binary server dengan store sementara + port acak, lalu menguji:
//! - strength validation & register -> login flow
//! - admin bootstrap + authenticate
//! - catalog upsert/delete (python engine + fallback typescript)
//! - category create/update/merge/delete
//! - requests admin list/status
//! - security GET/POST rotate + pembatalan sesi lama

use std::io::{Read, Write};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

struct TestServer {
    child: Child,
    port: u16,
    _tmp: tempfile::TempDir,
}

const ADMIN_EMAIL: &str = "arthanusantarakonsultan@gmail.com";
const SIGNING_SECRET: &str = "test-signing-secret-0123456789abcdef-XYZ";

fn find_free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind :0")
        .local_addr()
        .expect("addr")
        .port()
}

fn start_server(break_python: bool) -> TestServer {
    let tmp = tempfile::tempdir().expect("tmpdir");
    let store_path = tmp.path().join("store.json");
    let port = find_free_port();
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let project_root = std::path::Path::new(manifest_dir)
        .parent()
        .expect("parent")
        .to_path_buf();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_katalis-server"));
    cmd.env("KATALIS_STORE_PATH", &store_path)
        .env("PORT", port.to_string())
        .env("SESSION_SIGNING_SECRET", SIGNING_SECRET)
        // Gate bootstrap kini fail-closed tanpa token: test ini menguji alur
        // tokenless bootstrap, jadi tandai server anak secara eksplisit dev.
        .env("KATALIS_DEV", "1")
        .env_remove("ADMIN_SECRET_KEY")
        .env_remove("ADMIN_BOOTSTRAP_TOKEN")
        .env_remove("NODE_ENV")
        .current_dir(&project_root);
    if break_python {
        // PATH tanpa python3 -> spawn validator gagal -> fallback 'typescript'
        cmd.env("PATH", "/nonexistent-path-for-python");
    }
    let child = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn server");

    TestServer {
        child,
        port,
        _tmp: tmp,
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_health(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("server tidak siap dalam 20s");
        }
        if let Ok((status, _, _)) = http(port, "GET", "/api/health", &[], None) {
            if status == 200 {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn dechunk(body: &str) -> String {
    if !body.contains("\r\n") {
        return body.to_string();
    }
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some(idx) = rest.find("\r\n") else { break };
        let size_str = &rest[..idx];
        let size = usize::from_str_radix(
            size_str.trim().split(';').next().unwrap_or("0"),
            16,
        )
        .unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = idx + 2;
        let end = (start + size).min(rest.len());
        out.push_str(&rest[start..end]);
        rest = &rest[((end + 2).min(rest.len()))..];
        if rest.is_empty() {
            break;
        }
    }
    out
}

/// HTTP/1.1 client minimal (tanpa dependensi eksternal di tests/).
fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<(u16, String, String), String> {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))
        .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .ok();
    let body_str = body.unwrap_or("");
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n", method, path);
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if !body_str.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body_str.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(body_str);
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&buf).to_string();
    let status: u16 = text
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let head_lower = head.to_lowercase();
    let body_final = if head_lower.contains("transfer-encoding: chunked") {
        dechunk(resp_body)
    } else {
        resp_body.to_string()
    };
    Ok((status, head.to_string(), body_final))
}

fn json_get<'a>(json: &'a str, key: &str) -> Option<String> {
    // Ekstraksi nilai string/bool/number sederhana "key": value.
    let needle = format!("\"{}\":", key);
    let mut search_from = 0usize;
    while let Some(pos) = json[search_from..].find(&needle) {
        let abs = search_from + pos;
        let after = &json[abs + needle.len()..];
        let trimmed = after.trim_start();
        if let Some(rest) = trimmed.strip_prefix('"') {
            let end = rest.find('"')?;
            return Some(rest[..end].to_string());
        }
        let token: String = trimmed
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-+.".contains(*c))
            .collect();
        if !token.is_empty() {
            return Some(token);
        }
        search_from = abs + needle.len();
        if search_from >= json.len() {
            break;
        }
    }
    None
}

fn admin_auth_header(port: u16, key: &str) -> String {
    format!("Bearer {}", key)
}

// ============================================================
// 1. users flow: bootstrap, register, login, update, rotate, delete
// ============================================================

#[test]
fn test_users_and_admin_security_flow() {
    let server = start_server(false);
    wait_health(server.port);

    // session-config awal: perlu setup admin
    let (status, _, body) =
        http(server.port, "GET", "/api/auth/session-config", &[], None).unwrap();
    assert_eq!(status, 200, "session-config: {}", body);
    assert_eq!(json_get(&body, "needsAdminSetup").as_deref(), Some("true"));

    // bootstrap dengan secret lemah -> ditolak
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(r#"{"secretKey":"12345678abcdefgh"}"#),
    )
    .unwrap();
    assert_eq!(status, 400, "weak bootstrap harus 400: {}", body);
    assert!(
        body.contains("pola yang mudah ditebak"),
        "pesan kekuatan lemah: {}",
        body
    );

    // bootstrap sukses
    let admin_key = "BootstrapAdmin#2024";
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(&format!(r#"{{"secretKey":"{}"}}"#, admin_key)),
    )
    .unwrap();
    assert_eq!(status, 200, "bootstrap: {}", body);
    assert_eq!(json_get(&body, "ok").as_deref(), Some("true"));
    let admin_token = json_get(&body, "token").expect("token bootstrap");
    let auth = [(
        "Authorization",
        &admin_auth_header(server.port, &admin_token) as &str,
    )];
    let _ = auth;

    // bootstrap kedua -> 409 (sudah dikonfigurasi)
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(&format!(r#"{{"secretKey":"{}"}}"#, admin_key)),
    )
    .unwrap();
    assert_eq!(status, 409, "bootstrap ulang: {}", body);
    assert!(body.contains("sudah dikonfigurasi"));

    // admin login via email admin + secret
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(&format!(
            r#"{{"identifier":"{}","secretKey":"{}"}}"#,
            ADMIN_EMAIL, admin_key
        )),
    )
    .unwrap();
    assert_eq!(status, 200, "login admin: {}", body);
    assert_eq!(json_get(&body, "role").as_deref(), Some("admin"));
    let admin_token2 = json_get(&body, "token").expect("token admin");
    let auth_header = format!("Bearer {}", admin_token2);

    // register user tanpa nama -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/users",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"   ","durationDays":30}"#),
    )
    .unwrap();
    assert_eq!(status, 400, "register tanpa nama: {}", body);
    assert!(body.contains("Nama klien wajib diisi."));

    // register dengan key kustom lemah -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/users",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Klien A","secretKey":"password12345","durationDays":30}"#),
    )
    .unwrap();
    assert_eq!(status, 400, "register key lemah: {}", body);

    // register sukses generateKey otomatis
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/users",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Klien Uji","email":"klien.uji@example.com","generateKey":true,"durationDays":30}"#),
    )
    .unwrap();
    assert_eq!(status, 201, "register sukses: {}", body);
    let issued_key = json_get(&body, "issuedKey").expect("issuedKey");
    assert!(issued_key.starts_with("CAT-"), "issuedKey: {}", issued_key);
    let user_id = json_get(&body, "id").expect("user id");

    // email duplikat -> 409
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/users",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Klien Duplikat","email":"KLIEN.UJI@example.com","generateKey":true,"durationDays":10}"#),
    )
    .unwrap();
    assert_eq!(status, 409, "email duplikat: {}", body);
    assert!(body.contains("sudah terdaftar"));

    // login member pakai issued key
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(&format!(r#"{{"identifier":"{}"}}"#, issued_key)),
    )
    .unwrap();
    assert_eq!(status, 200, "login member: {}", body);
    assert_eq!(json_get(&body, "role").as_deref(), Some("member"));
    assert_eq!(json_get(&body, "matchedBy").as_deref(), Some("secretKey"));
    let member_token = json_get(&body, "token").expect("member token");

    // login email saja (tanpa secret) -> 401
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(r#"{"identifier":"klien.uji@example.com"}"#),
    )
    .unwrap();
    assert_eq!(status, 401, "login email saja: {}", body);
    assert!(body.contains("Login hanya dengan Email atau Nomor HP"));

    // PATCH user: perpanjang + status revoked
    let (status, _, body) = http(
        server.port,
        "PATCH",
        &format!("/api/admin/users/{}", user_id),
        &[("Authorization", &auth_header)],
        Some(r#"{"extendDays":5}"#),
    )
    .unwrap();
    assert_eq!(status, 200, "patch user: {}", body);
    assert_eq!(json_get(&body, "durationDays").as_deref(), Some("35"));

    // member sesi masih valid (admin_updated tidak menghentikan sesi)
    let (status, _, _) = http(
        server.port,
        "GET",
        "/api/auth/me",
        &[("Authorization", &format!("Bearer {}", member_token))],
        None,
    )
    .unwrap();
    assert_eq!(status, 200, "me member setelah patch");

    // rotate key member -> sesi lama invalid
    let (status, _, body) = http(
        server.port,
        "POST",
        &format!("/api/admin/users/{}/rotate-key", user_id),
        &[("Authorization", &auth_header)],
        Some(r#"{"mode":"custom","secretKey":"KunciBaruKuat#2024x"}"#),
    )
    .unwrap();
    assert_eq!(status, 200, "rotate key member: {}", body);
    let new_member_key = json_get(&body, "issuedKey").expect("issuedKey rotate");

    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/auth/me",
        &[("Authorization", &format!("Bearer {}", member_token))],
        None,
    )
    .unwrap();
    assert_eq!(status, 401, "me member setelah rotate: {}", body);
    assert!(body.contains("Sesi Anda telah dihentikan"));

    // login dengan key baru
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(&format!(r#"{{"identifier":"{}"}}"#, new_member_key)),
    )
    .unwrap();
    assert_eq!(status, 200, "login key baru: {}", body);

    // security GET
    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/admin/security",
        &[("Authorization", &auth_header)],
        None,
    )
    .unwrap();
    assert_eq!(status, 200, "security GET: {}", body);
    assert!(body.contains("defaultAdminEmail"));
    assert!(body.contains("hasStoredAdminSecret"));

    // security POST rotate admin key dengan custom lemah -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/security",
        &[("Authorization", &auth_header)],
        Some(r#"{"customSecret":"abc"}"#),
    )
    .unwrap();
    assert_eq!(status, 400, "rotate admin lemah: {}", body);
    assert!(body.contains("Secret Key minimal harus 16 karakter."));

    // security POST rotate admin key -> sesi admin lama invalid
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/security",
        &[("Authorization", &auth_header)],
        Some(r#"{"customSecret":"AdminBaruKuat#2024"}"#),
    )
    .unwrap();
    assert_eq!(status, 200, "rotate admin: {}", body);
    let new_admin_key = json_get(&body, "generatedKey").expect("generatedKey");

    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/admin/security",
        &[("Authorization", &auth_header)],
        None,
    )
    .unwrap();
    assert_eq!(status, 401, "sesi admin lama invalid: {}", body);
    assert!(body.contains("Sesi Administrator telah berakhir"));

    // login admin dengan key baru
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(&format!(
            r#"{{"identifier":"{}","secretKey":"{}"}}"#,
            ADMIN_EMAIL, new_admin_key
        )),
    )
    .unwrap();
    assert_eq!(status, 200, "login admin key baru: {}", body);
    let auth_header_new = format!("Bearer {}", json_get(&body, "token").unwrap());

    // DELETE user
    let (status, _, body) = http(
        server.port,
        "DELETE",
        &format!("/api/admin/users/{}", user_id),
        &[("Authorization", &auth_header_new)],
        None,
    )
    .unwrap();
    assert_eq!(status, 200, "delete user: {}", body);
    assert_eq!(json_get(&body, "ok").as_deref(), Some("true"));

    // login key member terhapus -> 401
    let (status, _, _) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(&format!(r#"{{"identifier":"{}"}}"#, new_member_key)),
    )
    .unwrap();
    assert_eq!(status, 401, "login user terhapus");

    // tanpa token -> 401
    let (status, _, _) = http(server.port, "GET", "/api/admin/security", &[], None).unwrap();
    assert_eq!(status, 401);
}

// ============================================================
// 2. catalog upsert/delete (python) + fallback typescript
// ============================================================

#[test]
fn test_catalog_upsert_delete_python_and_fallback() {
    // --- Python engine ---
    let server = start_server(false);
    wait_health(server.port);

    let admin_key = "BootstrapAdmin#2024";
    let (_, _, body) = http(
        server.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(&format!(r#"{{"secretKey":"{}"}}"#, admin_key)),
    )
    .unwrap();
    let admin_token = json_get(&body, "token").expect("token");
    let auth_header = format!("Bearer {}", admin_token);

    let product_json = r#"[{"id":"1738327764336346660","name":"NIACELL+ 10% Niacinamide Radiance and Glow","shopName":"ITS ME SKINCARE","price":49340,"commission":9,"unitsSold":44731}]"#;
    let payload = format!(
        r#"{{"section":"products","rawJson":{}}}"#,
        serde_escape(product_json)
    );
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/catalog",
        &[("Authorization", &auth_header)],
        Some(&payload),
    )
    .unwrap();
    assert_eq!(status, 200, "catalog POST python: {}", body);
    assert_eq!(json_get(&body, "engine").as_deref(), Some("python"));
    assert_eq!(json_get(&body, "count").as_deref(), Some("1"));
    assert!(body.contains("\"dryRun\":false"), "dryRun false: {}", body);

    // section invalid -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/catalog",
        &[("Authorization", &auth_header)],
        Some(r#"{"section":"bukan-section","rawJson":"[]"}"#),
    )
    .unwrap();
    assert_eq!(status, 400);
    assert!(body.contains("Section katalog tidak valid."));

    // DELETE item
    let (status, _, body) = http(
        server.port,
        "DELETE",
        "/api/admin/catalog",
        &[("Authorization", &auth_header)],
        Some(r#"{"section":"products","id":"1738327764336346660"}"#),
    )
    .unwrap();
    assert_eq!(status, 200, "catalog DELETE: {}", body);
    assert_eq!(json_get(&body, "ok").as_deref(), Some("true"));

    // DELETE ulang -> 404
    let (status, _, body) = http(
        server.port,
        "DELETE",
        "/api/admin/catalog",
        &[("Authorization", &auth_header)],
        Some(r#"{"section":"products","id":"1738327764336346660"}"#),
    )
    .unwrap();
    assert_eq!(status, 404, "catalog DELETE ulang: {}", body);
    assert!(body.contains("Item tidak ditemukan di katalog."));

    // --- Fallback engine 'typescript' (python tidak tersedia) ---
    let server2 = start_server(true);
    wait_health(server2.port);
    let (_, _, body) = http(
        server2.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(&format!(r#"{{"secretKey":"{}"}}"#, admin_key)),
    )
    .unwrap();
    let admin_token2 = json_get(&body, "token").expect("token");
    let auth_header2 = format!("Bearer {}", admin_token2);

    let (status, _, body) = http(
        server2.port,
        "POST",
        "/api/admin/catalog",
        &[("Authorization", &auth_header2)],
        Some(&payload),
    )
    .unwrap();
    assert_eq!(status, 200, "catalog POST fallback: {}", body);
    assert_eq!(json_get(&body, "engine").as_deref(), Some("typescript"));
    assert_eq!(json_get(&body, "count").as_deref(), Some("1"));

    // fallback: input tak terstruktur -> 400 dengan pesan TS
    let (status, _, body) = http(
        server2.port,
        "POST",
        "/api/admin/catalog",
        &[("Authorization", &auth_header2)],
        Some(r#"{"section":"products","rawJson":"teks tidak jelas apa"}"#),
    )
    .unwrap();
    assert_eq!(status, 400, "fallback unstructured: {}", body);
    assert!(body.contains("Input tidak terstruktur"), "pesan: {}", body);
}

/// Escape string JSON (untuk menanam rawJson sebagai string).
fn serde_escape(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ============================================================
// 3. categories CRUD + merge
// ============================================================

#[test]
fn test_categories_crud_merge_delete() {
    let server = start_server(false);
    wait_health(server.port);

    let admin_key = "BootstrapAdmin#2024";
    let (_, _, body) = http(
        server.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(&format!(r#"{{"secretKey":"{}"}}"#, admin_key)),
    )
    .unwrap();
    let admin_token = json_get(&body, "token").expect("token");
    let auth_header = format!("Bearer {}", admin_token);

    // GET awal: nodes berisi seed (>= 1), tree array
    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        None,
    )
    .unwrap();
    assert_eq!(status, 200, "categories GET: {}", body);
    assert_eq!(json_get(&body, "ok").as_deref(), Some("true"));
    let sync_version_base: i64 = json_get(&body, "syncVersion").unwrap().parse().unwrap();

    // POST kategori nama pendek -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"a"}"#),
    )
    .unwrap();
    assert_eq!(status, 400);
    assert!(body.contains("Nama kategori minimal 2 karakter."));

    // POST kategori reserved -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Perlu Tinjau"}"#),
    )
    .unwrap();
    assert_eq!(status, 400);
    assert!(body.contains("dicadangkan"));

    // POST kategori sukses -> 201
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Kategori Uji R4"}"#),
    )
    .unwrap();
    assert_eq!(status, 201, "categories POST: {}", body);
    let cat_id = json_get(&body, "id").expect("category id");
    let sync_v1: i64 = json_get(&body, "syncVersion").unwrap().parse().unwrap();
    assert!(sync_v1 > sync_version_base, "syncVersion naik");

    // POST duplikat -> 409
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"kategori uji r4"}"#),
    )
    .unwrap();
    assert_eq!(status, 409, "duplikat: {}", body);
    assert!(body.contains("sudah ada pada tingkat yang sama"));

    // PATCH rename
    let (status, _, body) = http(
        server.port,
        "PATCH",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(&format!(r#"{{"id":"{}","name":"Kategori Uji R4 Revisi"}}"#, cat_id)),
    )
    .unwrap();
    assert_eq!(status, 200, "categories PATCH: {}", body);
    assert!(body.contains("Kategori Uji R4 Revisi"));

    // PATCH tanpa id -> 400
    let (status, _, body) = http(
        server.port,
        "PATCH",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Tanpa Id"}"#),
    )
    .unwrap();
    assert_eq!(status, 400);
    assert!(body.contains("ID kategori wajib diisi."));

    // buat kedua kategori untuk merge
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Kategori Tujuan R4"}"#),
    )
    .unwrap();
    assert_eq!(status, 201);
    let target_id = json_get(&body, "id").expect("target id");

    // merge source == target -> 400
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories/merge",
        &[("Authorization", &auth_header)],
        Some(&format!(r#"{{"sourceId":"{}","targetId":"{}"}}"#, cat_id, cat_id)),
    )
    .unwrap();
    assert_eq!(status, 400);
    assert!(body.contains("tidak boleh sama"));

    // merge sukses
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/admin/categories/merge",
        &[("Authorization", &auth_header)],
        Some(&format!(r#"{{"sourceId":"{}","targetId":"{}"}}"#, cat_id, target_id)),
    )
    .unwrap();
    assert_eq!(status, 200, "merge: {}", body);
    assert_eq!(json_get(&body, "movedCount").as_deref(), Some("0"));
    assert!(body.contains("Kategori Tujuan R4"));

    // DELETE kategori hasil merge
    let (status, _, body) = http(
        server.port,
        "DELETE",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(&format!(r#"{{"id":"{}"}}"#, target_id)),
    )
    .unwrap();
    assert_eq!(status, 200, "delete kategori: {}", body);
    assert_eq!(json_get(&body, "reassignedCount").as_deref(), Some("0"));

    // DELETE ulang -> 404
    let (status, _, body) = http(
        server.port,
        "DELETE",
        "/api/admin/categories",
        &[("Authorization", &auth_header)],
        Some(&format!(r#"{{"id":"{}"}}"#, target_id)),
    )
    .unwrap();
    assert_eq!(status, 404, "delete ulang: {}", body);
    assert!(body.contains("Kategori tidak ditemukan."));
}

// ============================================================
// 4. admin requests list/status
// ============================================================

#[test]
fn test_admin_requests_flow() {
    let server = start_server(false);
    wait_health(server.port);

    let admin_key = "BootstrapAdmin#2024";
    let (_, _, body) = http(
        server.port,
        "POST",
        "/api/auth/admin-bootstrap",
        &[],
        Some(&format!(r#"{{"secretKey":"{}"}}"#, admin_key)),
    )
    .unwrap();
    let admin_token = json_get(&body, "token").expect("token");
    let auth_header = format!("Bearer {}", admin_token);

    // register member
    let (_, _, body) = http(
        server.port,
        "POST",
        "/api/admin/users",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"Klien Request","generateKey":true,"durationDays":30}"#),
    )
    .unwrap();
    let issued_key = json_get(&body, "issuedKey").expect("issuedKey");

    // login member
    let (_, _, body) = http(
        server.port,
        "POST",
        "/api/auth/login",
        &[],
        Some(&format!(r#"{{"identifier":"{}"}}"#, issued_key)),
    )
    .unwrap();
    let member_token = json_get(&body, "token").expect("member token");

    // member buat request produk
    let (status, _, body) = http(
        server.port,
        "POST",
        "/api/requests",
        &[("Authorization", &format!("Bearer {}", member_token))],
        Some(r#"{"productId":"1738327764336346660","requestTypes":["keyword_volume"],"note":"mohon data"}"#),
    )
    .unwrap();
    assert_eq!(status, 201, "member create request: {}", body);
    let request_id = json_get(&body, "id").expect("request id");
    assert!(request_id.starts_with("req_"));

    // admin GET /api/admin/requests
    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/admin/requests",
        &[("Authorization", &auth_header)],
        None,
    )
    .unwrap();
    assert_eq!(status, 200, "admin requests GET: {}", body);
    assert!(body.contains(&request_id), "request id ada di list: {}", body);
    assert!(body.contains("requesterName"));
    assert!(body.contains("\"pending\":1"), "counts: {}", body);

    // admin PATCH status invalid -> 400
    let (status, _, body) = http(
        server.port,
        "PATCH",
        &format!("/api/admin/requests/{}", request_id),
        &[("Authorization", &auth_header)],
        Some(r#"{"status":"selesai"}"#),
    )
    .unwrap();
    assert_eq!(status, 400);
    assert!(body.contains("Status tidak valid"));

    // admin PATCH -> processing
    let (status, _, body) = http(
        server.port,
        "PATCH",
        &format!("/api/admin/requests/{}", request_id),
        &[("Authorization", &auth_header)],
        Some(r#"{"status":"processing","adminNote":"sedang diproses"}"#),
    )
    .unwrap();
    assert_eq!(status, 200, "patch processing: {}", body);
    assert_eq!(json_get(&body, "status").as_deref(), Some("processing"));
    assert!(body.contains("sedang diproses"));

    // admin PATCH -> available
    let (status, _, body) = http(
        server.port,
        "PATCH",
        &format!("/api/admin/requests/{}", request_id),
        &[("Authorization", &auth_header)],
        Some(r#"{"status":"available","publicNote":"data tersedia"}"#),
    )
    .unwrap();
    assert_eq!(status, 200, "patch available: {}", body);
    assert!(body.contains("\"resolvedAt\":\""), "resolvedAt diisi");

    // member lihat status di list sendiri
    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/requests",
        &[("Authorization", &format!("Bearer {}", member_token))],
        None,
    )
    .unwrap();
    assert_eq!(status, 200);
    assert!(body.contains("available"), "status member: {}", body);

    // admin PATCH id tidak ada -> 404
    let (status, _, body) = http(
        server.port,
        "PATCH",
        "/api/admin/requests/req_tidak_ada",
        &[("Authorization", &auth_header)],
        Some(r#"{"status":"rejected"}"#),
    )
    .unwrap();
    assert_eq!(status, 404);
    assert!(body.contains("Permintaan tidak ditemukan."));

    // GET dengan filter status=rejected -> kosong
    let (status, _, body) = http(
        server.port,
        "GET",
        "/api/admin/requests?status=rejected",
        &[("Authorization", &auth_header)],
        None,
    )
    .unwrap();
    assert_eq!(status, 200);
    assert!(body.contains("\"requests\":[]"), "filter: {}", body);
}
