import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import { listCategoriesAsync, mergeCategoryNodesAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const ip = getRequestClientIp(req);
  const decision = checkSlidingWindowRateLimit(
    `admin-categories-merge:${auth.session.identifier || 'admin'}:${ip}`,
    60,
    60_000
  );
  if (!decision.allowed) {
    return NextResponse.json(
      { ok: false, error: 'Terlalu banyak permintaan penggabungan kategori.' },
      {
        status: 429,
        headers: {
          ...NO_STORE_HEADERS,
          'Retry-After': String(decision.retryAfterSeconds),
        },
      }
    );
  }

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const sourceId = typeof body?.sourceId === 'string' ? body.sourceId.trim() : '';
  const targetId = typeof body?.targetId === 'string' ? body.targetId.trim() : '';

  if (!sourceId || !targetId) {
    return NextResponse.json(
      { ok: false, error: 'sourceId dan targetId wajib diisi.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const res = await mergeCategoryNodesAsync({
    sourceId,
    targetId,
    actor: auth.session.identifier || 'admin',
  });

  if (!res.ok) {
    return NextResponse.json(
      { ok: false, error: res.error },
      { status: res.status, headers: NO_STORE_HEADERS }
    );
  }

  const latest = await listCategoriesAsync({ includeHidden: true, includePending: true });
  return NextResponse.json(
    {
      ok: true,
      movedCount: res.movedCount,
      target: res.target,
      syncVersion: res.syncVersion,
      nodes: latest.nodes,
      tree: latest.tree,
    },
    { headers: NO_STORE_HEADERS }
  );
}
