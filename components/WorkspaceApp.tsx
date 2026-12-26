'use client';

import dynamic from 'next/dynamic';
import React, { useCallback, useState } from 'react';
import { FrontLoginLanding } from './FrontLoginLanding';
import { ProductDetailModal } from './ProductDetailModal';
import { SaveToCollectionModal } from './SaveToCollectionModal';
import { Sidebar } from './Sidebar';
import { VideoDetailModal } from './VideoDetailModal';
import { WorkspaceTopBar } from './WorkspaceTopBar';
import { WorkspaceProvider, useWorkspace } from './WorkspaceProvider';
import { MobileToolsStrip } from './ui/WorkspaceUI';
import { HistoryPage } from './pages/HistoryPage';
import { HomePage } from './pages/HomePage';
import { KeywordVolumePage } from './pages/KeywordVolumePage';
import { ProductKeywordVolumePage } from './pages/ProductKeywordVolumePage';
import { ProductViewPage } from './pages/ProductViewPage';
import { RequestProductPage } from './pages/RequestProductPage';
import { SavedCollectionPage } from './pages/SavedCollectionPage';
import { TrendingContentPage } from './pages/TrendingContentPage';
import { TrendingProductsPage } from './pages/TrendingProductsPage';
import type { SessionUser } from '@/lib/types';

// Modul besar dimuat hanya saat dibuka.
const loading = () => (
  <p className="p-8 text-center text-sm text-on-surface-muted">Memuat…</p>
);
const AdminDashboard = dynamic(
  () => import('./AdminDashboard').then((m) => m.AdminDashboard),
  { loading }
);
const TikTokToolsPage = dynamic(
  () => import('./pages/TikTokToolsPage').then((m) => m.TikTokToolsPage),
  { loading }
);

function WorkspaceContent() {
  const { activePage } = useWorkspace();

  const renderPage = () => {
    switch (activePage) {
      case 'home':
        return <HomePage />;
      case 'trending-content':
        return <TrendingContentPage />;
      case 'trending-products':
        return <TrendingProductsPage />;
      case 'keyword-volume':
        return <KeywordVolumePage />;
      case 'product-keyword-volume':
        return <ProductKeywordVolumePage />;
      case 'request-product':
        return <RequestProductPage />;
      case 'product-view':
        return <ProductViewPage />;
      case 'tiktok-tools':
        return <TikTokToolsPage />;
      case 'saved-collection':
        return <SavedCollectionPage />;
      case 'history':
        return <HistoryPage />;
      default:
        return <HomePage />;
    }
  };

  return (
    <div className="min-h-screen flex flex-col md:flex-row bg-canvas text-on-canvas">
      <Sidebar />

      <div className="flex-1 min-w-0 flex flex-col">
        <WorkspaceTopBar />
        <MobileToolsStrip />
        <main className="flex-1 min-w-0 px-4 pb-12 pt-5 sm:px-6 lg:px-8">
          {/* Transisi halaman plain: AnimatePresence mode="wait" menyebabkan halaman
              macet kosong (exit tak pernah selesai) di build produksi — ganti render
              langsung agar navigasi selalu instan dan bebas error. */}
          <div key={activePage}>{renderPage()}</div>
        </main>
      </div>

      <VideoDetailModal />
      <ProductDetailModal />
      <SaveToCollectionModal />
    </div>
  );
}

export function WorkspaceApp() {
  // Hold Bearer token exclusively in JS/React memory (never localStorage/sessionStorage)
  const [authToken, setAuthToken] = useState<string | null>(null);
  const [sessionUser, setSessionUser] = useState<SessionUser | null>(null);
  const [viewMode, setViewMode] = useState<'workspace' | 'admin'>('workspace');
  const [authNotice, setAuthNotice] = useState<string | null>(null);

  const handleAuthenticated = useCallback((token: string, user: SessionUser) => {
    setAuthToken(token);
    setSessionUser(user);
    setAuthNotice(null);
    setViewMode(user.role === 'admin' ? 'admin' : 'workspace');
  }, []);

  const handleLogout = useCallback(() => {
    setAuthToken(null);
    setSessionUser(null);
    setAuthNotice(null);
    setViewMode('workspace');
  }, []);

  const handleSessionInvalidated = useCallback((reason: string) => {
    setAuthToken(null);
    setSessionUser(null);
    setAuthNotice(reason);
    setViewMode('workspace');
  }, []);

  if (!authToken || !sessionUser) {
    return (
      <FrontLoginLanding
        authNotice={authNotice}
        onAuthenticated={handleAuthenticated}
      />
    );
  }

  if (sessionUser.role === 'admin' && viewMode === 'admin') {
    return (
      <AdminDashboard
        authToken={authToken}
        onOpenUserWorkspace={() => setViewMode('workspace')}
        onLogout={handleLogout}
        onSessionInvalidated={handleSessionInvalidated}
      />
    );
  }

  return (
    <WorkspaceProvider
      authToken={authToken}
      sessionUser={sessionUser}
      onLogout={handleLogout}
      onSessionInvalidated={handleSessionInvalidated}
      onOpenAdmin={
        sessionUser.role === 'admin' ? () => setViewMode('admin') : undefined
      }
    >
      <WorkspaceContent />
    </WorkspaceProvider>
  );
}
