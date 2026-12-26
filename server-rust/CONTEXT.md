# CONTEXT — Porting Katalis ke Rust (WAJIB dibaca agen)

Projek: Katalis (Catalyst Data Intelligence) — riset konten/produk affiliate TikTok Shop + Tokopedia, pasar Indonesia.
Target: server Rust (Axum) menjadi **satu-satunya server publik di port 3000**; Next.js tetap merender UI di belakang proxy internal `http://127.0.0.1:3102`.

## Aturan Keras
1. **Bahasa UI/error: Indonesia** — salin persis teks error dari route TS yang kamu porting.
2. **Paritas kontrak**: respons JSON, kode status, header, dan field Wajib identik dengan route TS. Unknown fields jangan hilangkan (pakai passthrough `serde_json::Value` bila ragu).
3. **TikTok/Tokopedia ID selalu string** (angka besar). Harga IDR = integer rupiah (i64) atau pasangan priceMin/priceMax.
4. **Jangan pernah** menyimpan video; hanya video_id/metadata/thumbnail.
5. Kode di `lib/*.ts` adalah **sumber kebenaran perilaku** — baca dulu file TS yang sesuai sebelum menulis Rust.
6. **Ownership file** (jangan sentuh file milik agen lain):
   - core/inti: `config.rs, error.rs, jsonutil.rs, types.rs, auth.rs, state.rs, store.rs, sse.rs, proxy.rs, routes/core.rs, routes/mod.rs, main.rs` (sudah ditulis oleh koordinator)
   - R1: `src/taxonomy.rs`, `src/pricing.rs`, `src/taxonomy.json`, `tests/*.rs` milikmu, `scripts/dump_taxonomy.mjs`
   - R2: `src/product_view.rs`, `src/routes/product_view.rs`
   - R3: `src/thumbs.rs`, `src/routes/thumbs.rs`
   - R4: `src/users.rs`, `src/admin_ops.rs`, `src/routes/admin.rs`
7. Setiap selesai: jalankan
   ```
   export PATH=/home/z/my-project/.cargo/bin:$PATH CARGO_HOME=/home/z/my-project/.cargo RUSTUP_HOME=/home/z/my-project/.rustup
   cd /home/z/my-project/work/server-rust && cargo check 2>&1 | tail -30
   ```
   (boleh `cargo test` juga). Kerangka dijamin kompilasi sebelum kamu mulai.
8. Unit test wajib untuk logika non-trivial (`cargo test`), data vektor dari TS boleh dibuat via `npx tsx`.
9. Jangan ubah file di luar `server-rust/` (kecuali R5 python & R6 UI yang punya lingkup sendiri).
10. Tidak boleh ada `TODO`/`unimplemented!()` tertinggal di file finalmu.

## Fakta Teknis Penting
- **Store**: `work/.data/katalis-store.json`, skema `PersistedStoreState` (lihat lib/server-store.ts baris 68-87). Rust menyimpan seluruh state sebagai `serde_json::Value`; akses via helper `jsonutil`. **Wajib**: reload dari disk bila mtime berubah (dipakai bersama proses Next). Simpan atomik: tulis `.tmp.<pid>.<ts>` lalu `rename`.
- **Signing secret**: env `SESSION_SIGNING_SECRET` (≥32 char prod, ≥16 dev) atau file `.data/.signing-key` (hex 64, dibuat otomatis). Token sesi = HS256 JWT-like (header `{alg:"HS256",typ:"JWT"}`, payload `{sub,role,tv,iat,exp}` ms epoch, base64url tanpa padding).
- **Scrypt** hash admin/member: `salt(16B hex):derived(64B hex)`, params Node default N=16384 r=8 p=1 → crate `scrypt` `Params::new(14, 8, 1, 64 byte len)`.
- **Admin key**: env `ADMIN_SECRET_KEY` ATAU hash tersimpan; compare konstanta-waktu via double-sha256 (lihat `verifyConstantTimeDigest`).
- **Kuota request**: hari WIB (UTC+7), window midnight; default limit 10 (`settings.dailyProductRequestLimit`), env `MAX_DAILY_PRODUCT_REQUESTS` menimpa bila >0.
- **SSE**: event bus broadcast; event: `connected`, `catalog_updated`, `admin_updated`, `request_updated`, `session_invalidated`, keepalive comment tiap 25s, cek sinkron tiap 2,5s (syncVersion + validitas sesi). Shape event lihat `app/api/sync/stream/route.ts`.
- **Rate limit**: sliding window in-memory per bucket key, port dari `lib/rate-limit.ts`.
- **Next internal**: `http://127.0.0.1:3102` (env `KATALIS_INTERNAL_ORIGIN`). Proxy: pertahankan method/headers/body; strip hop-by-hop.
- **Rust style**: modul kecil, fungsi murni untuk parser, `tracing` untuk log, error `ApiError` → JSON `{ok:false,error}`. Hindari `unwrap()` di jalur request.

## API yang diporting Rust (kontrak di app/api/**)
auth: login, me, session-config, admin-bootstrap — user: categories, workspace/data, requests, product-view, product-view/download-image, thumbs/{key}, sync/stream — admin: overview, catalog (POST/DELETE), settings, security, generate-key, users (+[id], rotate-key), categories (+merge), requests (+[id]), thumbnails.
**Tetap di TS (proxy)**: `/api/admin/imports/**` (jangan dibuat di Rust).

## Checker cepat
- TS test: `cd /home/z/my-project/work && npm test`
- Rust: `cargo check` / `cargo test` (dengan env PATH di atas)
- Python: `cd /home/z/my-project/work && python3 -m unittest discover -s scripts -p 'test_*.py'` (bila R5 mengubah layout, R5 wajib memperbarui cara ini tetap hijau)
