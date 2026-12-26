# LarisData

Riset TikTok Affiliate dengan dashboard Admin. Next.js 15, React 19, TypeScript, Tailwind 4.

## Menjalankan

```bash
npm install
cp .env.example .env.local   # isi ADMIN_SECRET_KEY dan SESSION_SIGNING_SECRET (min. 32 karakter)
npm run dev
```

Buka http://localhost:3000.

Database tidak wajib: tanpa `DATABASE_URL`, data disimpan di `.data/`.
Isi `DATABASE_URL` untuk memakai PostgreSQL (`db/`).

**Mode produksi (`npm start`)** wajib punya `DATABASE_URL`. Untuk mencoba produksi di komputer
tanpa database, isi `KATALIS_ALLOW_JSON_IN_PROD=true`. Jangan dipakai di hosting yang menghapus file.

## Perintah

`npm run typecheck`, `npm test`, `npm run build`, `npm start`.
