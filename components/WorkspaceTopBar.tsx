'use client';

import React from 'react';
import { ThemeToggle } from './ThemeToggle';
import { useWorkspace } from './WorkspaceProvider';
import type { PageId } from '@/lib/types';

const PAGE_LABELS: Record<PageId, { group: string; label: string }> = {
  home: { group: 'Research Tools', label: 'Beranda' },
  'trending-content': { group: 'Research Tools', label: 'Konten Trending' },
  'trending-products': { group: 'Research Tools', label: 'Produk Trending' },
  'keyword-volume': { group: 'Research Tools', label: 'Keyword Volume' },
  'product-keyword-volume': { group: 'Research Tools', label: 'Keyword per Produk' },
  'product-view': { group: 'Research Tools', label: 'Produk View' },
  'tiktok-tools': { group: 'Research Tools', label: 'TikTok Tools' },
  'request-product': { group: 'Research Tools', label: 'Request Layanan' },
  'saved-collection': { group: 'Workspace', label: 'Koleksi Tersimpan' },
  history: { group: 'Workspace', label: 'Riwayat' },
};

/** TopBar workspace: breadcrumb halaman aktif + pengalih tema (sesuai design TrenJual). */
export function WorkspaceTopBar() {
  const { activePage } = useWorkspace();
  const meta = PAGE_LABELS[activePage] ?? { group: 'Research Tools', label: 'Beranda' };

  return (
    <header
      data-component="TopBar"
      className="sticky top-0 z-30 bg-canvas border-b border-border-subtle px-4 sm:px-6 lg:px-8 h-14 flex items-center justify-between gap-3"
    >
      <div className="flex items-center gap-2 text-[12px] font-medium text-on-surface-muted min-w-0">
        <span className="hidden lg:inline truncate">{meta.group}</span>
        <span className="hidden lg:inline" aria-hidden>
          /
        </span>
        <span className="text-on-surface font-medium truncate">{meta.label}</span>
      </div>
      <div className="flex items-center gap-2">
        <ThemeToggle />
      </div>
    </header>
  );
}
