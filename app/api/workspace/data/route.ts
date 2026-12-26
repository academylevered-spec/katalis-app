import { NextRequest, NextResponse } from 'next/server';
import { authenticateRequestAsync } from '@/lib/api-auth';
import { getWorkspaceSnapshotAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const SCOPES = new Set(['content', 'products', 'keywords', 'categories', 'product_view', 'all']);

export async function GET(req: NextRequest) {
  const auth = await authenticateRequestAsync(req);
  if (!auth.ok) return auth.response;

  const sp = new URL(req.url).searchParams;
  const scope = sp.get('scope') ?? 'all';
  const rawPage = sp.get('page');
  const rawPageSize = sp.get('pageSize');
  const page = rawPage ? Number(rawPage) : undefined;
  const pageSize = rawPageSize ? Number(rawPageSize) : undefined;
  const search = sp.get('search') ?? undefined;
  const category = sp.get('category') ?? undefined;

  const snapshot = await getWorkspaceSnapshotAsync({
    scope,
    page: page && Number.isFinite(page) ? page : undefined,
    pageSize: pageSize && Number.isFinite(pageSize) ? pageSize : undefined,
    search,
    category,
  });

  if (SCOPES.has(scope) && scope !== 'all') {
    const snap = snapshot as Record<string, unknown>;
    const payload: Record<string, unknown> = {
      ok: true,
      user: auth.session,
      syncVersion: snap.syncVersion,
      updatedAt: snap.updatedAt,
    };
    if (scope === 'content') payload.videos = snap.videos;
    if (scope === 'products') payload.products = snap.products;
    if (scope === 'keywords') payload.keywords = snap.keywords;
    if (scope === 'categories') payload.categories = snap.categories;
    if (scope === 'product_view') payload.productViewRecords = snap.productViewRecords;
    if (snap.pagination) payload.pagination = snap.pagination;
    return NextResponse.json(payload, {
      headers: { 'Cache-Control': 'no-store, no-cache, must-revalidate' },
    });
  }

  return NextResponse.json(
    { ok: true, user: auth.session, ...snapshot },
    { headers: { 'Cache-Control': 'no-store, no-cache, must-revalidate' } }
  );
}
