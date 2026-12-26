# Misi: rombak UI dan perkuat sistem LarisData

Repository (Private, branch `main`): https://github.com/academylevered-spec/katalis-app

Anda senior full-stack engineer sekaligus product designer. Jika repository tidak bisa dibaca,
BERHENTI dan beri tahu saya. Jangan menebak isinya atau membuat project kosong.
Kerjakan di branch baru `redesign/<nama-agent>`; jangan push ke `main`.

## Produk
LarisData (nama lama di kode: Katalis/Catalyst): riset TikTok Shop dan Affiliate Indonesia.
Pengguna: affiliator, seller, kreator (klien dengan Secret Key berdurasi) dan satu Admin yang menginput data.

## Stack
Tetap Next.js 15 App Router, React 19, TypeScript, Tailwind 4, PostgreSQL (`pg`).

## Langkah 0: pahami dulu
Baca `README.md`, `.env.example`, `db/`, `lib/`, `app/api/`, `components/`, `python/`.
Lalu tulis ringkasan arsitektur, daftar bug yang Anda temukan, dan rencana bertahap. Setelah itu lanjut eksekusi.

## 1. Data: fondasi
`lib/server-store.ts` menyimpan ke `.data/`; PostgreSQL belum dibaca sebagai sumber data (verifikasi dulu).
- Jadikan PostgreSQL sumber utama bila `DATABASE_URL` diisi; JSON hanya untuk pengembangan.
- Semua data bertahan setelah restart, termasuk `secretKeyEnc`, kredensial Admin, pengaturan, request.
- Migrasi aman diulang, skrip pemindahan data lama dengan dry-run dan backup, transaksi, index, pagination.

## 2. Input data Admin (setiap modul harus utuh dari ujung ke ujung)
Modul: Konten Trending, Produk Trending, Keyword Volume, Keyword per Produk, Product View, Kategori (3 level),
Thumbnail, Impor Massal, Klien dan Secret Key, Request.
Untuk tiap modul data katalog:
- tambah, lihat, cari, ubah, hapus; form manual dan impor (JSON/CSV/XLSX) bila relevan;
- validasi dengan pesan per baris/kolom yang jelas, pratinjau sebelum simpan, anti-duplikat;
- setelah simpan langsung tampil di dashboard user tanpa refresh.
Keterkaitan: satu Product ID menghubungkan produk, video, keyword, dan Product View.

## 3. TikTok Tools
Periksa tiap fungsi (resolve, unduh, ekstrak frame, audio, transkrip). Perbaiki yang rusak.
Fitur yang tidak bisa berjalan nyata harus ditandai jujur atau disembunyikan, bukan dipalsukan.

## 4. UI: rancang sendiri
Anda bebas membuat desain baru yang orisinal. `docs/ui-reference/` hanya inspirasi, bukan kewajiban.
- Buat logo SVG orisinal "LarisData" (versi penuh, ikon, favicon), tanpa memakai atau meniru logo merek lain.
- Design system dulu (warna, tipografi, spasi, komponen), lalu halaman.
- Halaman: depan, login, beranda, semua modul user, TikTok Tools, koleksi, riwayat, request, Admin.
- Mode gelap dan terang, responsif 390px sampai 1440px, state loading/kosong/gagal, navigasi keyboard, kontras terbaca.
- Teks bahasa Indonesia. Tanpa tombol mati, data contoh, atau klaim angka palsu.
- Pecah komponen raksasa (terutama `AdminDashboard.tsx`) per modul.

## 5. Perilaku yang wajib dipertahankan
- Secret Key: login diverifikasi hash; Admin bisa menyalin ulang (AES-256-GCM).
- Product ID input Admin langsung tampil di Product View.
- Klik gambar video membuka TikTok; klik kreator membuka profil; tombol Lihat membuka detail.

## 6. Kualitas dan keamanan
Cek otorisasi di setiap API, validasi input, rate limit, tanpa secret di kode atau log.
Halaman cepat: muat data sesuai kebutuhan, gambar teroptimasi, library berat dimuat saat dipakai.
Jangan menghapus atau melemahkan tes.

## Verifikasi (wajib sebelum bilang selesai)
`npm install`, `npx tsc --noEmit`, `npm test`, `npm run build`.
Catatan awal: dua tes di `lib/product-view-live.test.ts` gagal tanpa browser/akses marketplace.
Uji nyata: Admin input tiap modul, restart server, klien login dan melihat datanya.
Sertakan screenshot 390px dan 1280px. Katakan terus terang apa yang tidak bisa diuji.

## Laporan akhir (bahasa Indonesia)
Tabel per modul (selesai/sebagian/belum), hasil verifikasi, environment yang harus diisi,
langkah migrasi dan deploy, serta sisa pekerjaan.
