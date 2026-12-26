# Instruksi untuk coding agent

## Peran
Anda senior full-stack engineer. Kerjakan langsung di repository ini:
https://github.com/academylevered-spec/katalis-app (branch `main`).
Jika repository atau folder `docs/ui-reference/` tidak bisa dibaca, BERHENTI dan beri tahu saya.
Jangan menebak isinya atau membuat project baru.

## Sistem
Katalis/LarisData: riset TikTok Affiliate dengan dashboard Admin dan akses klien memakai Secret Key berdurasi.
Next.js 15 App Router, React 19, TypeScript, Tailwind 4, PostgreSQL (`pg`).

## Baca dulu
`README.md`, `.env.example`, `db/`, `lib/`, `app/api/`, `components/`,
`docs/ui-reference/design-system.md`, dan setiap `docs/ui-reference/*/code.html`.

## Bagian A: ganti UI mengikuti desain V2
Tampilan saat ini masih versi lama. Warnanya mirip, tetapi **tata letaknya wajib diganti** mengikuti referensi.
Referensi adalah prototipe statis: tiru struktur, ukuran, jarak, komponen, state (kosong/gagal/loading), modal, dan versi mobile.
Buat ulang sebagai komponen React + Tailwind 4. Jangan memakai CDN, iframe, `innerHTML`, atau data contoh dari referensi.

| Referensi | Komponen yang diubah |
| --- | --- |
| 01-halaman-depan, 02-login | FrontLoginLanding |
| 03-konten-trending, 04-konten-mobile | pages/TrendingContentPage, VideoCard, VideoDetailModal |
| 05-produk-trending | pages/TrendingProductsPage, ProductCard, ProductDetailModal |
| 06-keyword-volume | pages/KeywordVolumePage |
| 07-keyword-produk | pages/ProductKeywordVolumePage |
| 08-produk-view | pages/ProductViewPage, LiveProductViewResult |
| 09-tiktok-tools | pages/TikTokToolsPage |
| 10-koleksi | pages/SavedCollectionPage |
| 11-riwayat | pages/HistoryPage |
| 12-request | pages/RequestProductPage |
| 13-admin | AdminDashboard dan panel-panelnya |
| semua | Sidebar, WorkspaceTopBar, ui/WorkspaceUI |

`14-index-prototipe` hanya daftar layar, bukan halaman aplikasi.
`HomePage` tidak punya referensi: samakan gayanya.
`components/AdminDashboard.tsx` sangat besar: pecah per modul sesuai navigasi referensi admin.

Jika referensi menampilkan fitur yang belum punya backend, jangan buat tombol palsu. Sembunyikan dan catat di laporan.
Jika fitur yang sudah ada tidak muncul di referensi, pertahankan.

## Bagian B: penyimpanan data
Data disimpan di `.data/katalis-store.json`; PostgreSQL belum dibaca sebagai sumber data, sehingga data bisa hilang saat restart.
Verifikasi dulu di kode, lalu:
1. PostgreSQL menjadi sumber utama jika `DATABASE_URL` diisi; file JSON hanya untuk pengembangan.
2. Semua data bertahan setelah restart, termasuk `secretKeyEnc`, kredensial Admin, pengaturan, dan request.
3. Migrasi baru `db/migrations/003_*.sql` yang aman diulang; selaraskan `db/schema.sql`; jangan hapus data.
4. Perbarui `scripts/migrate-json-to-pg.ts` (dengan `--dry-run` dan backup).
5. Transaksi, query berparameter, index, pagination; operasi gagal tidak boleh dilaporkan sukses.
6. Sinkron realtime tetap konsisten pada lebih dari satu instance.

## Wajib dipertahankan
- Semua fitur dan bentuk respons API, teks bahasa Indonesia, mode gelap/terang.
- Admin dapat menyalin ulang Secret Key (AES-256-GCM); login diverifikasi dengan hash.
- Product ID input Admin langsung tampil di Product View.
- Klik gambar video membuka TikTok; klik nama kreator membuka profilnya. Tombol Lihat membuka detail.

## Larangan
Jangan ganti framework, menulis secret di kode/log, menghapus atau melemahkan tes, atau mengubah hal di luar tugas.

## Urutan dan verifikasi
Kerjakan B dahulu, lalu A per halaman. Setelah tiap tahap jalankan `npx tsc --noEmit`; di akhir `npm test` dan `npm run build`.
Dua tes di `lib/product-view-live.test.ts` sudah gagal tanpa browser/akses marketplace; tidak boleh ada kegagalan baru.
Uji: buat klien, restart, login klien, salin key, input produk, cek Product ID; periksa tiap halaman di 390px dan 1280px.
Katakan terus terang apa yang tidak bisa dijalankan.

## Laporan akhir (bahasa Indonesia, ringkas)
Halaman yang sudah dan belum diganti, hasil verifikasi, variabel environment, langkah migrasi, dan sisa pekerjaan.
