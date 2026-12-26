# Katalis

Platform riset TikTok Affiliate: konten trending, produk, volume kata kunci, Product View, dan dashboard Admin untuk manajemen klien.

Dibangun dengan Next.js 15, React 19, TypeScript, dan Tailwind CSS 4.

## Menjalankan

Butuh Node.js 20 atau lebih baru.

```bash
npm install
cp .env.example .env.local   # lalu isi nilainya
npm run dev
```

Buka http://localhost:3000.

## Konfigurasi wajib

| Variabel | Keterangan |
| --- | --- |
| `SESSION_SIGNING_SECRET` | Minimal 32 karakter acak. **Jangan diganti** setelah dipakai, karena Secret Key klien tidak bisa disalin lagi. |
| `ADMIN_SECRET_KEY` | Secret Key untuk masuk ke dashboard Admin. |

Variabel lain dijelaskan di [`.env.example`](.env.example). Jangan commit file `.env`.

## Struktur

| Folder | Isi |
| --- | --- |
| `app/` | Halaman dan API (`app/api`) |
| `components/` | UI workspace dan dashboard Admin |
| `lib/` | Logika server, autentikasi, penyimpanan, beserta tes |
| `db/` | Skema dan migrasi PostgreSQL |
| `python/`, `scripts/` | Validasi data dan skrip bantu |

## Perintah

```bash
npm run dev     # mode pengembangan
npm run build   # build produksi
npm test        # tes otomatis
```

## Catatan

- Data utama (termasuk salinan terenkripsi Secret Key) disimpan di file lokal `.data/`. Gunakan hosting dengan penyimpanan permanen.
- Klien yang dibuat sebelum fitur **Salin Key** perlu **Ganti Key** satu kali.
- Dua tes pengambilan data marketplace di `product-view-live.test.ts` masih gagal saat dijalankan tanpa browser dan akses jaringan ke marketplace.
