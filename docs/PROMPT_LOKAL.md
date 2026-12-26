MISI: rombak UI dan perbaiki sistem LarisData (versi LOKAL, tanpa database)

Repository: https://github.com/academylevered-spec/katalis-app (branch main)
Jika repository tidak bisa dibaca, berhenti dan beri tahu saya.
Kerjakan di branch redesign/<nama-agent>, jangan push ke main.

PENTING
- Jangan pakai PostgreSQL, SQL, Supabase, atau database apa pun. Jangan minta DATABASE_URL.
- Data tetap disimpan di file lokal .data/ (lib/server-store.ts). Abaikan lib/pg-store.ts dan db/.
- Aplikasi harus jalan di komputer saya dengan npm install lalu npm run dev.
- Tetap Next.js 15, React 19, TypeScript, Tailwind 4.

TUGAS
1. Pahami source code, lalu tulis daftar bug dan rencana singkat.
2. Penyimpanan lokal aman: data tidak hilang saat restart, penulisan file tidak korup,
   ada backup dan restore.
3. Input data Admin utuh (tambah, ubah, hapus, cari, impor JSON/CSV/XLSX, validasi, pratinjau,
   anti-duplikat) untuk: Konten Trending, Produk Trending, Product View, Keyword Volume,
   Keyword per Produk, Kategori, Thumbnail. Data langsung tampil di dashboard user.
   Satu Product ID menghubungkan produk, video, keyword, dan Product View.
4. Periksa dan perbaiki TikTok Tools. Fitur yang tidak bisa jalan nyata ditandai jujur.
5. Rancang UI sendiri dan logo SVG orisinal "LarisData" (+ favicon). Mode gelap/terang,
   responsif HP dan desktop, state loading/kosong/gagal, teks bahasa Indonesia.
   Tanpa tombol mati atau data contoh palsu.
6. Pertahankan: Admin bisa menyalin ulang Secret Key klien; Product ID input Admin langsung
   tampil di Product View; klik video membuka TikTok; klik kreator membuka profil.

VERIFIKASI
npx tsc --noEmit, npm test, npm run build. Uji: input data tiap modul, restart, login klien.
Dua tes di lib/product-view-live.test.ts memang gagal tanpa browser/akses marketplace.

LAPORAN (bahasa Indonesia, ringkas)
Yang selesai dan belum, cara menjalankan, isi .env.local, dan hal yang tidak bisa diuji.
