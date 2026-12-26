import { NextRequest, NextResponse } from 'next/server';
import { authenticateRequest } from '@/lib/api-auth';
import { getWorkspaceSnapshot } from '@/lib/server-store';

export const dynamic = 'force-dynamic';

const SCOPES = new Set(['content', 'products', 'keywords', 'categories', 'product_view', 'all']);

export async function GET(req: NextRequest) {
  const auth = authenticateRequest(req);
  if (!auth.ok) return auth.response;

  const scope = new URL(req.url).searchParams.get('scope') ?? 'all';
  const snapshot = getWorkspaceSnapshot();

  if (SCOPES.has(scope) && scope !== 'all') {
    const payload: Record<string, unknown> = {
      ok: true,
      user: auth.session,
      syncVersion: snapshot.syncVersion,
      updatedAt: snapshot.updatedAt,
    };
    if (scope === 'content') payload.videos = snapshot.videos;
    if (scope === 'products') payload.products = snapshot.products;
    if (scope === 'keywords') payload.keywords = snapshot.keywords;
    if (scope === 'categories') payload.categories = snapshot.categories;
    if (scope === 'product_view') payload.productViewRecords = snapshot.productViewRecords;
    return NextResponse.json(payload, {
      headers: { 'Cache-Control': 'no-store, no-cache, must-revalidate' },
    });
  }

  return NextResponse.json(
    { ok: true, user: auth.session, ...snapshot },
    { headers: { 'Cache-Control': 'no-store, no-cache, must-revalidate' } }
  );
}
