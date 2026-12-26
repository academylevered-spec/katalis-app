'use client';

import dynamic from 'next/dynamic';

import React, { useEffect, useState } from 'react';
import { motion } from 'motion/react';
import {
  AlertCircle,
  ArrowRight,
  BarChart3,
  Bookmark,
  ClipboardList,
  Copy,
  Crosshair,
  Eye,
  EyeOff,
  Flame,
  Info,
  KeyRound,
  Loader2,
  ScanSearch,
  ShoppingBag,
  ShieldCheck,
  TrendingUp,
  Wrench,
  Zap,
} from 'lucide-react';
import { LarisDataLogo } from './LarisDataLogo';
import { ThemeToggle } from './ThemeToggle';

// three.js berat: dimuat setelah halaman tampil.
const CatalystGlobeCanvas = dynamic(
  () => import('./CatalystGlobeCanvas').then((m) => m.CatalystGlobeCanvas),
  { ssr: false }
);
import type { SessionUser } from '@/lib/types';

interface FrontLoginLandingProps {
  authNotice: string | null;
  onAuthenticated: (token: string, user: SessionUser) => void;
}

/* ---------------- Ticker demo "Salin Link TikTok Shop 1x Klik" ---------------- */
const TICKER_ITEMS = [
  { name: 'Serum Niacinamide 10%', meta: 'Komisi 15% · GMV Rp489 jt' },
  { name: 'Sunscreen Gel SPF 50', meta: 'Komisi 18% · +210% Tren' },
  { name: 'Velvet Lip Tint Matte', meta: 'Komisi 16% · Terjual 6,4 rb' },
  { name: 'Panci Granite 24cm', meta: 'Komisi 8% · GMV Rp716 jt' },
  { name: 'Pashmina Silk Premium', meta: 'Komisi 15% · Terjual 7,2 rb' },
];

const ECOSYSTEM = [
  {
    icon: Flame,
    title: 'Konten Trending',
    desc: 'Bedah video viral lengkap dengan filter Main & Sub Kategori, Top Sales, serta pemilih periode tanggal 7/15/30 hari.',
  },
  {
    icon: ShoppingBag,
    title: 'Produk Trending',
    desc: 'Saring produk pemenang berdasarkan rentang komisi (<5% hingga >15%), harga, terjual terbanyak, dan GMV.',
  },
  {
    icon: BarChart3,
    title: 'Keyword Volume',
    desc: 'Temukan kata kunci bervolume tinggi dengan kompetisi rendah dan jam tayang puncak untuk memaksimalkan FYP.',
  },
  {
    icon: Crosshair,
    title: 'Keyword per Produk',
    desc: 'Lihat daftar kata kunci spesifik yang paling banyak mendatangkan klik dan transaksi pada satu produk tertentu.',
  },
  {
    icon: ScanSearch,
    title: 'Produk View & TikTok Tools',
    desc: 'Analisis mendalam performa produk, cek komisi instan, unduh video tanpa watermark, dan salin link dalam 1 klik.',
  },
  {
    icon: Bookmark,
    title: 'Koleksi, Riwayat & Request',
    desc: 'Simpan temuan terbaik ke koleksi, lacak riwayat analisis, dan ajukan request riset layanan khusus sesuai kebutuhan.',
  },
];

export function FrontLoginLanding({
  authNotice,
  onAuthenticated,
}: FrontLoginLandingProps) {
  const [view, setView] = useState<'landing' | 'login'>('landing');

  return (
    <div className="relative min-h-screen w-full bg-canvas text-on-canvas">
      {view === 'login' ? (
        <AksesWorkspaceLogin
          authNotice={authNotice}
          onAuthenticated={onAuthenticated}
          onBack={() => setView('landing')}
        />
      ) : (
        <LandingView onOpenLogin={() => setView('login')} />
      )}
    </div>
  );
}

/* ================================ LANDING ================================ */

function LandingView({ onOpenLogin }: { onOpenLogin: () => void }) {
  return (
    <div className="relative overflow-hidden">
      <CatalystGlobeCanvas />

      {/* Minimal Header */}
      <header className="relative z-20 px-6 sm:px-10 h-16 flex items-center justify-between max-w-[1200px] w-full mx-auto">
        <a
          href="#top"
          className="inline-flex items-center gap-2 text-on-canvas"
          aria-label="LarisData"
        >
          <LarisDataLogo size="sm" />
        </a>
        <nav className="hidden md:flex items-center gap-6 text-[12px] font-medium text-on-surface-muted">
          <a href="#fitur" className="hover:text-on-surface transition-colors">
            Fitur Riset
          </a>
          <a href="#akses" className="hover:text-on-surface transition-colors">
            Akses Privat
          </a>
          <a href="#data" className="hover:text-on-surface transition-colors">
            Data Live
          </a>
        </nav>
        <div className="flex items-center gap-3">
          <ThemeToggle />
          <button
            type="button"
            onClick={onOpenLogin}
            className="inline-flex items-center gap-1.5 h-9 px-4 rounded-lg bg-primary text-on-primary text-[13px] font-semibold hover:opacity-90 transition-opacity"
          >
            <KeyRound className="h-3.5 w-3.5" aria-hidden />
            Masuk dengan Secret Key
          </button>
        </div>
      </header>

      <main id="top" className="relative z-10">
        {/* Hero */}
        <section className="px-6 sm:px-10 pt-14 pb-16 max-w-[1200px] w-full mx-auto">
          <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 lg:gap-14 items-center">
            <div className="lg:col-span-7 space-y-6">
              <span className="inline-flex items-center gap-2 px-3 py-1.5 rounded-full border border-promo/30 bg-promo-container text-promo text-[11px] font-semibold">
                <span className="ld-live-dot inline-block h-1.5 w-1.5 rounded-full bg-promo" aria-hidden />
                Live 3D Radar · TikTok Shop Affiliate Indonesia
              </span>
              <h1 className="text-4xl sm:text-5xl font-bold tracking-tight leading-[1.08] max-w-[560px] text-balance">
                Temukan Produk &amp; Konten <span className="text-promo">Paling Laris</span>{' '}
                Sebelum Kompetitor Bergerak.
              </h1>
              <p className="max-w-[460px] text-[15px] leading-relaxed text-on-surface-muted">
                Pantau video trending, komisi produk tertinggi, volume keyword
                kompetisi rendah, hingga analisis GMV toko dalam satu ruang kerja
                cepat yang siap eksekusi.
              </p>
              <div className="flex flex-wrap items-center gap-3 pt-1">
                <button
                  type="button"
                  onClick={onOpenLogin}
                  className="inline-flex items-center gap-2 h-11 px-5 rounded-lg bg-primary text-on-primary text-sm font-semibold hover:opacity-90 transition-opacity"
                >
                  <KeyRound className="h-4 w-4" aria-hidden />
                  Masuk dengan Secret Key
                </button>
                <a
                  href="#fitur"
                  className="inline-flex items-center gap-2 h-11 px-5 rounded-lg bg-surface-elevated text-on-surface border border-border-subtle text-sm font-medium hover:bg-surface-hover transition-colors"
                >
                  Lihat Preview Workspace
                  <ArrowRight className="h-4 w-4" aria-hidden />
                </a>
              </div>
              <dl className="grid grid-cols-3 gap-4 pt-6 max-w-[480px] border-t border-border-subtle">
                <div className="pt-4">
                  <dt className="text-[11px] text-on-surface-muted">Produk Terkurasi</dt>
                  <dd className="text-lg font-bold text-on-canvas tabular-nums mt-0.5">18.400+</dd>
                </div>
                <div className="pt-4">
                  <dt className="text-[11px] text-on-surface-muted">Data Keyword/Bln</dt>
                  <dd className="text-lg font-bold text-on-canvas tabular-nums mt-0.5">148 rb+</dd>
                </div>
                <div className="pt-4">
                  <dt className="text-[11px] text-on-surface-muted">Update Periode</dt>
                  <dd className="text-lg font-bold text-promo tabular-nums mt-0.5">Real-Time</dd>
                </div>
              </dl>
            </div>

            {/* Live 3D Stream panel */}
            <div className="lg:col-span-5" id="data">
              <div className="relative rounded-xl border border-border-subtle bg-surface p-4 space-y-3">
                <div className="flex items-center justify-between">
                  <span className="inline-flex items-center gap-1.5 text-[10px] font-semibold tracking-wider text-on-surface-muted">
                    <span className="ld-live-dot inline-block h-1.5 w-1.5 rounded-full bg-error" aria-hidden />
                    LIVE 3D STREAM
                  </span>
                  <TrendingUp className="h-3.5 w-3.5 text-promo" aria-hidden />
                </div>
                <div className="rounded-lg bg-promo-container border border-promo/30 p-3 space-y-1.5">
                  <p className="text-[10px] font-semibold text-promo">Komisi 15%</p>
                  <p className="text-[10px] text-on-promo-container">Kecantikan · Top Sales</p>
                  <p className="text-[13px] font-semibold text-on-surface leading-snug">
                    Serum Niacinamide 10% Brightening Booster 30ml
                  </p>
                  <div className="flex items-center gap-3 pt-1">
                    <div>
                      <p className="text-[9px] text-on-surface-muted">Terjual 7 Hari</p>
                      <p className="text-[13px] font-bold text-on-surface tabular-nums">6.190</p>
                    </div>
                    <div>
                      <p className="text-[9px] text-on-surface-muted">Estimasi GMV</p>
                      <p className="text-[13px] font-bold text-promo tabular-nums">Rp489 jt</p>
                    </div>
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-3">
                  <div className="rounded-lg bg-surface-elevated border border-border-subtle p-3 space-y-1">
                    <p className="text-[9px] text-on-surface-muted">Sinyal Pencarian Real-Time</p>
                    <p className="text-[15px] font-bold text-success tabular-nums">+284%</p>
                    <p className="text-[9px] text-on-surface-muted">Lonjakan 7 hari</p>
                  </div>
                  <div className="rounded-lg bg-surface-elevated border border-border-subtle p-3 space-y-1">
                    <p className="text-[9px] text-on-surface-muted">Keyword Peluang</p>
                    <p className="text-[13px] font-bold text-on-surface tabular-nums">148,2 rb vol/bln</p>
                    <span className="inline-flex px-1.5 py-0.5 rounded-md bg-success/15 text-success text-[9px] font-semibold">
                      LOW
                    </span>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </section>

        {/* Ticker Salin Link 1x Klik */}
        <section aria-hidden className="border-y border-border-subtle bg-sidebar py-3 overflow-hidden">
          <div className="flex items-center gap-3 px-6 sm:px-10 max-w-[1200px] mx-auto">
            <span className="hidden sm:inline-flex items-center gap-1.5 text-[11px] font-semibold text-promo shrink-0">
              <Copy className="h-3.5 w-3.5" aria-hidden />
              Salin Link TikTok Shop 1x Klik
            </span>
            <div className="relative flex-1 overflow-hidden [mask-image:linear-gradient(to_right,transparent,black_6%,black_94%,transparent)]">
              <div className="ld-marquee flex w-max items-center gap-2.5">
                {[...TICKER_ITEMS, ...TICKER_ITEMS].map((it, i) => (
                  <span
                    key={i}
                    className="inline-flex items-center gap-1.5 whitespace-nowrap rounded-full border border-border-subtle bg-surface px-3 py-1.5 text-[11px] text-on-surface"
                  >
                    <Zap className="h-3 w-3 text-promo" aria-hidden />
                    {it.name}
                    <span className="text-on-surface-muted">· {it.meta}</span>
                  </span>
                ))}
              </div>
            </div>
          </div>
        </section>

        {/* Ekosistem Tools */}
        <section id="fitur" className="px-6 sm:px-10 py-16 max-w-[1200px] mx-auto">
          <div className="max-w-[560px] space-y-2 mb-8">
            <h2 className="text-2xl sm:text-[28px] font-bold tracking-tight text-on-canvas">
              Ekosistem Tools
            </h2>
            <p className="text-[15px] text-on-surface-muted">
              Semua yang Dibutuhkan Kreator &amp; Seller — setiap modul terhubung
              langsung untuk memangkas waktu riset dari berjam-jam menjadi hitungan menit.
            </p>
          </div>
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
            {ECOSYSTEM.map((f) => {
              const Icon = f.icon;
              return (
                <div
                  key={f.title}
                  className="rounded-xl border border-border-subtle bg-surface p-5 space-y-3 hover:bg-surface-elevated transition-colors"
                >
                  <span className="inline-flex h-9 w-9 items-center justify-center rounded-lg bg-promo-container text-promo">
                    <Icon className="h-4 w-4" aria-hidden />
                  </span>
                  <h3 className="text-[15px] font-semibold text-on-surface">{f.title}</h3>
                  <p className="text-[13px] leading-relaxed text-on-surface-muted">{f.desc}</p>
                </div>
              );
            })}
          </div>
        </section>

        {/* Akses Privat */}
        <section id="akses" className="px-6 sm:px-10 pb-16 max-w-[1200px] mx-auto">
          <div className="rounded-2xl border border-promo/30 bg-promo-container px-6 sm:px-12 py-12 text-center space-y-5">
            <h2 className="text-2xl sm:text-[28px] font-bold tracking-tight text-on-promo-container">
              Akses Privat — Masuk Sekali dengan Secret Key Anda
            </h2>
            <p className="max-w-[480px] mx-auto text-sm leading-relaxed text-on-promo-container/85">
              Tanpa formulir panjang. Cukup masukkan Secret Key aktif untuk
              langsung membuka seluruh ruang kerja riset LarisData.
            </p>
            <button
              type="button"
              onClick={onOpenLogin}
              className="inline-flex items-center gap-2 h-11 px-6 rounded-lg bg-promo text-on-promo text-sm font-semibold hover:opacity-90 transition-opacity"
            >
              <KeyRound className="h-4 w-4" aria-hidden />
              Masukkan Secret Key
            </button>
          </div>
        </section>
      </main>

      {/* Footer */}
      <footer className="relative z-10 border-t border-border-subtle px-6 sm:px-10 py-8">
        <div className="max-w-[1200px] mx-auto flex flex-col sm:flex-row items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <LarisDataLogo size="sm" />
          </div>
          <p className="text-[11px] text-on-surface-muted">
            © 2026 LarisData. Platform Riset TikTok Shop Indonesia.
          </p>
          <div className="flex items-center gap-4 text-[11px] text-on-surface-muted">
            <ClipboardList className="h-3.5 w-3.5" aria-hidden />
            <Wrench className="h-3.5 w-3.5" aria-hidden />
          </div>
        </div>
      </footer>
    </div>
  );
}

/* ================================= LOGIN ================================= */

function AksesWorkspaceLogin({
  authNotice,
  onAuthenticated,
  onBack,
}: {
  authNotice: string | null;
  onAuthenticated: (token: string, user: SessionUser) => void;
  onBack: () => void;
}) {
  const [accessInput, setAccessInput] = useState('');
  const [secondarySecret, setSecondarySecret] = useState('');
  const [showSecondarySecret, setShowSecondarySecret] = useState(false);
  const [showKey, setShowKey] = useState(false);
  const [needsAdminSetup, setNeedsAdminSetup] = useState(false);
  const [setupMode, setSetupMode] = useState(false);
  const [setupSecret, setSetupSecret] = useState('');
  const [loading, setLoading] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    fetch('/api/auth/session-config', { cache: 'no-store' })
      .then((res) => (res.ok ? res.json() : null))
      .then((data: { needsAdminSetup?: boolean } | null) => {
        if (active && data?.needsAdminSetup) {
          setNeedsAdminSetup(true);
        }
      })
      .catch(() => {
        // ignore config check errors
      });
    return () => {
      active = false;
    };
  }, []);

  const handlePasteClick = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        setAccessInput(text.trim());
        if (errorMsg) setErrorMsg(null);
      }
    } catch {
      setErrorMsg('Clipboard tidak dapat diakses. Tempel manual dengan Ctrl+V.');
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (setupMode) {
      const trimmedSetup = setupSecret.trim();
      if (trimmedSetup.length < 16) {
        setErrorMsg('Admin Secret Key minimal 16 karakter yang kuat dan acak.');
        return;
      }
      setLoading(true);
      setErrorMsg(null);
      try {
        const res = await fetch('/api/auth/admin-bootstrap', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ secretKey: trimmedSetup }),
        });
        const payload = (await res.json()) as {
          ok?: boolean;
          token?: string;
          user?: SessionUser;
          error?: string;
        };
        if (!res.ok || !payload.ok || !payload.token || !payload.user) {
          setErrorMsg(payload.error ?? 'Gagal mengatur Admin Secret Key awal.');
          return;
        }
        onAuthenticated(payload.token, payload.user);
      } catch {
        setErrorMsg('Gangguan koneksi saat setup Admin Secret Key.');
      } finally {
        setLoading(false);
      }
      return;
    }

    const trimmed = accessInput.trim();
    if (!trimmed) {
      setErrorMsg('Masukkan Secret Key akses Anda.');
      return;
    }

    setLoading(true);
    setErrorMsg(null);
    try {
      const res = await fetch('/api/auth/login', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          identifier: trimmed,
          ...(secondarySecret.trim() ? { secretKey: secondarySecret.trim() } : {}),
        }),
      });

      const payload = (await res.json()) as {
        ok?: boolean;
        token?: string;
        user?: SessionUser;
        error?: string;
        reason?: string;
      };

      if (!res.ok || !payload.ok || !payload.token || !payload.user) {
        if (payload.reason === 'admin_secret_required') {
          setShowSecondarySecret(true);
        }
        setErrorMsg(
          payload.error ??
            'Akses ditolak. Pastikan Secret Key Anda terdaftar dan masih aktif.'
        );
        return;
      }

      onAuthenticated(payload.token, payload.user);
    } catch {
      setErrorMsg('Gangguan koneksi saat menghubungi server autentikasi.');
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="relative min-h-screen flex flex-col">
      {/* Ambient Backdrop */}
      <div
        aria-hidden
        className="fixed inset-0 pointer-events-none overflow-hidden -z-10"
      >
        <div
          className="absolute top-1/4 left-1/2 -translate-x-1/2 w-[560px] h-[360px] rounded-full opacity-15 blur-3xl"
          style={{ background: 'radial-gradient(circle, #F4A261 0%, transparent 70%)' }}
        />
      </div>

      {/* Minimal Header */}
      <header className="px-6 sm:px-10 h-16 flex items-center justify-between max-w-[1200px] w-full mx-auto">
        <a
          href="#akses"
          onClick={(e) => {
            e.preventDefault();
            onBack();
          }}
          className="inline-flex items-center gap-2 text-on-canvas"
          aria-label="Kembali ke halaman depan"
        >
          <LarisDataLogo size="sm" />
        </a>
        <div className="flex items-center gap-3">
          <ThemeToggle />
          <button
            type="button"
            onClick={onBack}
            className="text-[12px] font-medium text-on-surface-muted hover:text-on-surface inline-flex items-center gap-1.5 transition-colors"
          >
            <ArrowRight className="h-3.5 w-3.5 rotate-180" aria-hidden />
            <span className="hidden sm:inline">Kembali ke Halaman Depan</span>
            <span className="sm:hidden">Kembali</span>
          </button>
        </div>
      </header>

      {/* Centered Secret Key Auth Card */}
      <main className="flex-1 flex items-center justify-center px-6 py-10">
        <section className="w-full max-w-[440px] flex flex-col items-center gap-5">
          {/* 3D Key Emblem */}
          <div className="ld-key-emblem" aria-hidden>
            <div className="ld-key-card w-16 h-16 rounded-xl bg-promo-container border border-promo/40 flex items-center justify-center text-promo shadow-2xl">
              <KeyRound className="h-7 w-7" />
            </div>
          </div>

          <motion.div
            initial={{ opacity: 0, y: 12 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.35, ease: [0.16, 1, 0.3, 1] }}
            className="w-full bg-surface border border-border-subtle rounded-xl p-6 flex flex-col gap-5"
          >
            <div className="text-center flex flex-col gap-1">
              <h1 className="text-[28px] font-bold tracking-tight text-on-surface leading-9">
                {setupMode ? 'Setup Admin Awal' : 'Akses Workspace'}
              </h1>
              <p className="text-[13px] text-on-surface-muted leading-relaxed">
                {setupMode
                  ? 'Buat Admin Secret Key minimal 16 karakter untuk mengaktifkan Admin Studio.'
                  : 'Masukkan Secret Key Anda untuk membuka seluruh tools riset LarisData.'}
              </p>
            </div>

            {authNotice && (
              <div
                role="status"
                className="flex items-start gap-2.5 rounded-lg border border-warning/30 bg-warning/15 px-3.5 py-2.5 text-xs text-warning"
              >
                <AlertCircle className="h-4 w-4 shrink-0 mt-0.5" />
                <span className="leading-relaxed">{authNotice}</span>
              </div>
            )}

            <form onSubmit={handleSubmit} className="flex flex-col gap-4" noValidate>
              {setupMode ? (
                <div className="flex flex-col gap-1.5">
                  <label
                    htmlFor="larisdata-admin-setup-input"
                    className="text-[12px] font-medium text-on-surface"
                  >
                    Admin Secret Key Baru
                  </label>
                  <div className="relative">
                    <input
                      id="larisdata-admin-setup-input"
                      type="password"
                      autoComplete="new-password"
                      autoFocus
                      value={setupSecret}
                      onChange={(e) => {
                        setSetupSecret(e.target.value);
                        if (errorMsg) setErrorMsg(null);
                      }}
                      disabled={loading}
                      placeholder="Minimal 16 karakter kuat..."
                      className="w-full h-11 pl-3 pr-11 rounded-lg bg-canvas border border-border-subtle font-mono text-[13px] text-on-surface placeholder:text-on-surface-muted/60 focus:outline-none focus:border-promo focus-visible:ring-2 focus-visible:ring-promo disabled:opacity-60"
                    />
                    <span className="absolute right-3 top-1/2 -translate-y-1/2 text-promo">
                      <ShieldCheck className="h-4 w-4" aria-hidden />
                    </span>
                  </div>
                </div>
              ) : (
                <>
                  <div className="flex flex-col gap-1.5">
                    <div className="flex items-center justify-between">
                      <label
                        htmlFor="larisdata-secret-key-input"
                        className="text-[12px] font-medium text-on-surface"
                      >
                        Secret Key
                      </label>
                      <button
                        type="button"
                        onClick={handlePasteClick}
                        className="text-[10px] font-medium text-promo hover:underline"
                      >
                        Tempel dari clipboard
                      </button>
                    </div>
                    <div className="relative">
                      <input
                        id="larisdata-secret-key-input"
                        name="secretKey"
                        type={showKey ? 'text' : 'password'}
                        autoComplete="off"
                        spellCheck={false}
                        autoFocus
                        value={accessInput}
                        onChange={(e) => {
                          const val = e.target.value;
                          setAccessInput(val);
                          if (val.includes('@') && !showSecondarySecret) {
                            setShowSecondarySecret(true);
                          }
                          if (errorMsg) setErrorMsg(null);
                        }}
                        disabled={loading}
                        placeholder="Masukkan Secret Key akses..."
                        className="w-full h-11 pl-3 pr-11 rounded-lg bg-canvas border border-border-subtle font-mono text-[13px] text-on-surface placeholder:text-on-surface-muted/60 focus:outline-none focus:border-promo focus-visible:ring-2 focus-visible:ring-promo disabled:opacity-60"
                      />
                      <button
                        type="button"
                        onClick={() => setShowKey((v) => !v)}
                        aria-label={showKey ? 'Sembunyikan Secret Key' : 'Tampilkan Secret Key'}
                        className="absolute right-2 top-1/2 -translate-y-1/2 w-8 h-8 rounded-lg text-on-surface-muted hover:text-on-surface flex items-center justify-center transition-colors"
                      >
                        {showKey ? (
                          <EyeOff className="h-4 w-4" aria-hidden />
                        ) : (
                          <Eye className="h-4 w-4" aria-hidden />
                        )}
                      </button>
                    </div>
                    {!showSecondarySecret && (
                      <p className="text-[10px] text-on-surface-muted">
                        Gunakan Secret Key aktif yang telah diberikan administrator.
                      </p>
                    )}
                  </div>

                  {showSecondarySecret && (
                    <div className="flex flex-col gap-1.5">
                      <label
                        htmlFor="larisdata-secondary-secret"
                        className="text-[12px] font-medium text-on-surface"
                      >
                        Secret Key Verifikasi (wajib saat memakai Email)
                      </label>
                      <input
                        id="larisdata-secondary-secret"
                        type="password"
                        autoComplete="current-password"
                        value={secondarySecret}
                        onChange={(e) => {
                          setSecondarySecret(e.target.value);
                          if (errorMsg) setErrorMsg(null);
                        }}
                        disabled={loading}
                        placeholder="Masukkan Secret Key..."
                        className="w-full h-11 pl-3 pr-3 rounded-lg bg-canvas border border-border-subtle font-mono text-[13px] text-on-surface placeholder:text-on-surface-muted/60 focus:outline-none focus:border-promo focus-visible:ring-2 focus-visible:ring-promo disabled:opacity-60"
                      />
                    </div>
                  )}
                </>
              )}

              {errorMsg && (
                <motion.div
                  initial={{ opacity: 0, y: -4 }}
                  animate={{ opacity: 1, y: 0 }}
                  transition={{ duration: 0.16 }}
                  role="alert"
                  className="flex items-start gap-2.5 rounded-lg border border-error/35 bg-error/15 px-3.5 py-2.5 text-xs text-error"
                >
                  <AlertCircle className="h-4 w-4 shrink-0 mt-0.5" />
                  <span className="leading-relaxed">{errorMsg}</span>
                </motion.div>
              )}

              <motion.button
                whileHover={{ scale: loading ? 1 : 1.01 }}
                whileTap={{ scale: loading ? 1 : 0.99 }}
                transition={{ duration: 0.15 }}
                type="submit"
                disabled={loading}
                className="w-full min-h-11 px-4 rounded-lg bg-primary text-on-primary text-[13px] font-semibold hover:opacity-90 transition-opacity flex items-center justify-center gap-1.5 disabled:opacity-60 cursor-pointer whitespace-nowrap"
              >
                {loading ? (
                  <>
                    <Loader2 className="h-4 w-4 animate-spin" aria-hidden />
                    <span>Memverifikasi...</span>
                  </>
                ) : (
                  <>
                    <span>{setupMode ? 'Simpan & Masuk Admin' : 'Masuk ke Workspace'}</span>
                    <ArrowRight className="h-4 w-4" aria-hidden />
                  </>
                )}
              </motion.button>
            </form>

            <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-on-surface-muted">
              <div className="flex items-center gap-1.5">
                <Info className="h-3.5 w-3.5 shrink-0" aria-hidden />
                <span>Akses dikelola oleh administrator.</span>
              </div>
              {needsAdminSetup && (
                <button
                  type="button"
                  onClick={() => {
                    setSetupMode((v) => !v);
                    setErrorMsg(null);
                  }}
                  className="text-promo hover:underline cursor-pointer"
                >
                  {setupMode ? 'Kembali ke login' : 'Setup Admin Awal'}
                </button>
              )}
            </div>
          </motion.div>
        </section>
      </main>
    </div>
  );
}
