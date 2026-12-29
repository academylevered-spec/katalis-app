# Rencana Migrasi Katalis ke Rust (Eksekusi 2026-12-18)

## 1. Arsitektur Saat Ini (hasil studi)
- **Monolit Next.js 15 (Node.js)**: 41.241 baris TS/TSX — UI + API + engine di satu proses Node.
  - `lib/server-store.ts` (3.505 baris): store JSON `.data/katalis-store.json` + semua logika (users, katalog, requests, kuota WIB, sinkronisasi).
  - `lib/categories.ts` (1.329 baris): taksonomi 28 kategori + resolver fuzzy (Damerau-Levenshtein ≤2) + auto-rules.
  - `lib/import-*.ts` (±4.000 baris): engine impor bertahap (preview → mapping → commit).
  - `lib/product-view-service.ts` + `product-fetcher.ts` + `product-browser.ts` (±1.900 baris): fitur **Product View** (fetch live produk dari TikTok Shop/Tokopedia, parser HTML loaderData/JSON-LD/OG).
  - `lib/thumbnails.ts` (509 baris): pipeline thumbnail SSRF-safe → WebP 9:16.
  - `lib/auth.ts` (441 baris): JWT-like HS256, scrypt, secret key CSPRNG-160.
  - `scripts/*.py` (±2.400 baris): validator skema Python (`sync_validator.py`) + resolver kategori (parity TS).
  - 25 route API, UI workspace (user) + dashboard admin (impor, katalog, users, kategori, thumbnails, settings).
- **Bug yang dilaporkan user**: Product View gagal untuk `https://shop-id.tokopedia.com/pdp/1738843871477400700` (perlu investigasi: parser URL sudah mendukung, kemungkinan kegagalan ada di fetch live → security check/stub SSR → fallback tidak berjalan mulus).

## 2. Arsitektur Target (Rust-first)
```
Browser ──► Rust Axum (0.0.0.0:3000)  ← satu pintu, same-origin
             ├─ /api/** (native Rust): auth, workspace/data, categories, sync/stream (SSE),
             │   thumbs, requests+kuota WIB, product-view (+download-image),
             │   admin: overview/catalog/settings/security/users/categories/requests/thumbnails/generate-key
             ├─ /api/admin/imports/** → reverse-proxy ke Next internal (engine impor TS tetap, 100% paritas)
             └─ sisanya (UI/_next)    → reverse-proxy ke Next internal (render React)
Next.js (127.0.0.1:3102) — hanya lapisan render + engine impor (tidak diekspos ke publik)
Store bersama: .data/katalis-store.json (mtime-reload 2 arah, atomic write tmp+rename)
Python: tetap mesin validasi skema (dipanggil Rust & TS via CLI kontrak JSON)
```
**Alasan**: semua I/O + logika data berat berjalan di Rust (responsif, tanpa GC pause), UI React tidak perlu ditulis ulang (zero regresi visual), engine impor yang paling kompleks tetap teruji (old tests must pass).

## 3. Strategi Paritas (anti-bug)
1. Kontrak respons API disalin 1:1 dari route TS (field, kode status, teks error Bahasa Indonesia).
2. Taksonomi diekspor dari `lib/categories.ts` (single source of truth) → `taxonomy.json` di-embed di Rust; resolver+auto-rules diuji paritas terhadap vektor dari TS/Python.
3. Parser harga Indonesia & validasi GMV diuji terhadap vektor dari `lib/import-validator.ts`.
4. Token sesi kompatibel (secret yang sama): login via Rust valid juga untuk endpoint TS (impor).
5. Store: skema `PersistedStoreState` identik; Rust me-reload saat mtime berubah (sinkron dengan TS).
6. Suite uji lama wajib lolos: node:test (56) + Python (10) + baru: `cargo test`.

## 4. Fase Eksekusi
| # | Fase | Hasil |
|---|------|-------|
| 0 | Studi arsitektur | peta 41k baris, kontrak 25 route |
| 1 | Skeleton Rust (Axum) + proxy | kerangka kompilasi di :3000 |
| 2 | Port auth+store inti (Rust) | login/me/bootstrap/session/config/settings |
| 3 | Port taxonomy+pricing (R1) | resolver parity + cargo test |
| 4 | Port product-view + FIX Tokopedia (R2) | bug "produk view" tuntas |
| 5 | Port thumbnails pipeline (R3) | thumbnail SSRF-safe native Rust |
| 6 | Port admin store+routes (R4) | users/catalog/categories/requests/overview |
| 7 | Restrukturisasi Python (R5) | paket `python/katalis/`, CLI kontrak tetap |
| 8 | UI: input manual per kategori/sub (R6) | input mudah + filter diperiksa |
| 9 | Wipe data dummy | store kosong siap data riil |
| 10 | Verifikasi penuh + rilis | cargo/node/python tests, build, e2e curl, preview |

## 5. Perbaikan Fitur (admin & user)
- **Admin**: panel **Input Manual** (form terpandu: pilih kategori → subkategori → isi field) yang memakai `/api/admin/catalog` (validasi Python tetap berjalan); Overview tetap realtime.
- **User**: Product View diperbaiki (Tokopedia PDP + shortlink + fallback katalog), kuota request tampil akurat (reset 00:00 WIB), SSE realtime lebih stabil (heartbeat 25s + fallback polling).
- **Filter**: dua level kategori/subkategori + search + sort dipastikan berfungsi (client-side, diverifikasi e2e).

## 6. Risiko & Mitigasi
- Paritas field JSON → gunakan passthrough `serde_json::Value` + struct tipis hanya untuk entitas yang dimutasi.
- Dua proses menulis satu store → atomic rename + mtime-check + SSE polling 2,5s (pola yang sudah ada di TS).
- WebP encoding di Rust (tanpa sharp) → `image` crate; fallback JPEG bila hasil terlalu besar.
- Scraping marketplace bisa kena security check → deteksi challenge + fallback katalog + pesan Bahasa Indonesia yang jelas.

## 7. Definisi Selesai
- `cargo test` hijau, `npm test` (56) hijau, `python` tests hijau, `npm run build` + `npm run lint` hijau.
- e2e curl: login admin → semua endpoint utama 200/valid → product-view link Tokopedia contoh user memberi hasil yang benar.
- Server hidup di port 3000, preview ready, data dummy = 0.
