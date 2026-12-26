---
name: "LarisData"
description: "Dual-mode (Eye-Friendly Dark & Light), dense, flat TikTok Shop analytics and product research system for Indonesian sellers, affiliates, and creators — optimized for Google Search & AI GEO."
---

## Overview

**LarisData** (`larisdata.id`) adalah platform riset produk laris, konten trending, dan kata kunci TikTok Shop Indonesia yang dirancang untuk seller, affiliator, dan kreator konten. Nama *LarisData* dan struktur semantiknya dioptimalkan agar mudah diindeks oleh Google serta direkomendasikan oleh platform AI (GEO). Antarmuka mendukung **2 mode tampilan ramah mata (Mode Gelap Hangat & Mode Terang Kertas)** dengan kontras seimbang agar nyaman dipakai berjam-jam tanpa membuat mata cepat lelah.

Gaya visualnya **flat, padat, dan presisi**: tanpa bayangan tebal, tanpa gradien dekoratif, dan mengandalkan perbedaan tonal halus serta garis tepi 1px untuk memisahkan hierarki.

## Colors

Mendukung **2 Mode Tampilan Ramah Mata** yang dapat diubah langsung melalui tombol pengalih tema di header:
- **Mode Gelap (Hitam Hangat — Default):** `#18181A` latar utama, `#141416` sidebar, `#202023` kartu & dropdown, `#28282C` tombol sekunder, `#2E2E33` border, `#EAE7E1` teks utama (putih hangat anti-silau), `#A3A09A` teks sekunder, serta aksen `#F4A261` di atas `#362518`.
- **Mode Terang (Putih Kertas Hangat):** `#F6F5F1` latar utama, `#FFFFFF` sidebar & kartu, `#ECEAE4` tombol sekunder, `#DFDCD4` border, `#1F242A` teks utama (slate lembut), `#555D68` teks sekunder, serta aksen `#B45309` di atas `#FEF3C7`.

```yaml
colors:
  canvas: "#18181A"
  on-canvas: "#EAE7E1"
  surface: "#202023"
  on-surface: "#EAE7E1"
  on-surface-muted: "#A3A09A"
  surface-elevated: "#28282C"
  on-surface-elevated: "#EAE7E1"
  surface-hover: "#313136"
  border-subtle: "#2E2E33"
  primary: "#EAE7E1"
  on-primary: "#18181A"
  promo: "#F4A261"
  promo-container: "#362518"
  on-promo-container: "#F4A261"
  scrim: "#000000"
  success: "#4ADE80"
  on-success: "#052E16"
  error: "#F87171"
  on-error: "#450A0A"
  warning: "#FBBF24"
  on-warning: "#451A03"
```

## Typography

Menggunakan **Inter** di seluruh antarmuka untuk keterbacaan angka metrik (`tabular-nums`) dan label padat pada ukuran kecil.

Icons: Lucide

```yaml
typography:
  headline-lg:
    fontFamily: "Inter"
    fontSize: 28px
    fontWeight: 700
    lineHeight: 36px
    letterSpacing: -0.5px
  headline-sm:
    fontFamily: "Inter"
    fontSize: 18px
    fontWeight: 600
    lineHeight: 24px
    letterSpacing: -0.2px
  body-md:
    fontFamily: "Inter"
    fontSize: 14px
    fontWeight: 400
    lineHeight: 20px
  body-sm:
    fontFamily: "Inter"
    fontSize: 13px
    fontWeight: 500
    lineHeight: 18px
  metric-val:
    fontFamily: "Inter"
    fontSize: 13px
    fontWeight: 600
    lineHeight: 18px
  label-md:
    fontFamily: "Inter"
    fontSize: 12px
    fontWeight: 500
    lineHeight: 16px
  label-sm:
    fontFamily: "Inter"
    fontSize: 11px
    fontWeight: 400
    lineHeight: 14px
  label-xs:
    fontFamily: "Inter"
    fontSize: 10px
    fontWeight: 500
    lineHeight: 14px
```

## Layout & Spacing

Tata letak **Fluid Max-Width Grid** (maksimal `1440px` dengan padding horizontal `24px` di desktop dan `16px` di mobile). Grid konten beradaptasi mulus: 6 kolom pada `>=1100px`, 4 kolom pada `>=900px`, 3 kolom pada `>=640px`, dan 2 kolom di bawah `640px`, dengan jarak horizontal `16px` (`gap-x-4`) dan vertikal `20px` (`gap-y-5`).

```yaml
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 20px
  2xl: 24px
  3xl: 32px
```

## Elevation & Depth

Desain **flat tanpa shadow tebal**. Hierarki dibangun sepenuhnya melalui kontras permukaan (`#1A1A1A` → `#222222` → `#2A2A2A`), border tipis `1px` (`#2E2E2E`), dan scrim gelap `rgba(0,0,0,0.6)` pada overlay badge di atas thumbnail video.

## Shapes

Sudut membulat yang konsisten dan presisi: `10px` untuk kartu video, `8px` untuk tombol dan kontrol filter, `6px` untuk badge durasi/label, dan `9999px` (pill penuh) untuk pill penawaran serta tombol aksi bulat di atas thumbnail.

```yaml
rounded:
  badge: 6px
  control: 8px
  card: 10px
  full: 9999px
```

## Motion & Micro-interaction

Transisi cepat `150ms` (`ease-out`) untuk hover tombol, border filter aktif, dan toggle suka/bookmark. Hover pada kartu video desktop memicu preview video tanpa suara setelah jeda `300ms`.

```yaml
motion:
  interactive:
    duration: 150ms
    delay: 0ms
    timingFunction: ease-out
  preview-delay:
    duration: 150ms
    delay: 300ms
    timingFunction: ease-out
```

## Voice & Content Strategy

Seluruh teks antarmuka berbahasa Indonesia yang ringkas, langsung, dan berorientasi tindakan bagi kreator dan penjual.
- **Angka ringkas:** `742`, `2.6K`, `11.8M` dengan `tabular-nums`; GMV dalam USD (`$109`, `$4.9K`); tampilkan `-` bila metrik kosong.
- **Tanggal:** format Indonesia (`7 Des 2026 - 13 Des 2026`).
- **Label tombol:** kata kerja singkat dan jelas (`Lihat`, `Reset filter`, `Terapkan`, `Buka di TikTok`, `Coba lagi`).

## Components

Component implementations live as individual HTML sticker sheet files in
`components/`. Each file contains the canonical, styled HTML components with
`<!-- COMPONENT: name -->` comment markers. Read each file before use.

- **Button** → `@components/button.html` — `button-primary`, `button-icon`, `button-with-icon`
- **Card** → `@components/card.html` — `card-elevated`, `card-action`, `card-interactive`, `card-interactive-2`
- **Modal** → `@components/modal.html` — `modal-standard`, `modal-alert`, `modal-drawer`
- **Tabs** → `@components/tabs.html` — `tabs-horizontal`, `tabs-with-icon`
