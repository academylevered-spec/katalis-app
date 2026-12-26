import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import {
  createCategoryNodeAsync,
  deleteCategoryNodeAsync,
  listCategoriesAsync,
  updateCategoryNodeAsync,
} from '@/lib/store-async';
import type { CategoryStatus } from '@/lib/types';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

function enforceCategoryRateLimit(req: NextRequest, actor: string): NextResponse | null {
  const ip = getRequestClientIp(req);
  const decision = checkSlidingWindowRateLimit(
    `admin-categories:${actor}:${ip}`,
    120,
    60_000
  );
  if (!decision.allowed) {
    return NextResponse.json(
      { ok: false, error: 'Terlalu banyak permintaan pengelolaan kategori. Coba lagi sebentar.' },
      {
        status: 429,
        headers: {
          ...NO_STORE_HEADERS,
          'Retry-After': String(decision.retryAfterSeconds),
        },
      }
    );
  }
  return null;
}

export async function GET(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const { nodes, tree, syncVersion } = await listCategoriesAsync({
    includeHidden: true,
    includePending: true,
  });

  return NextResponse.json(
    { ok: true, nodes, tree, syncVersion },
    { headers: NO_STORE_HEADERS }
  );
}

export async function POST(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const limited = enforceCategoryRateLimit(req, auth.session.identifier || 'admin');
  if (limited) return limited;

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const rawStatus = body?.status;
  const status: CategoryStatus | undefined =
    rawStatus === 'active' || rawStatus === 'hidden' || rawStatus === 'pending_review'
      ? rawStatus
      : undefined;

  const res = await createCategoryNodeAsync({
    name: typeof body?.name === 'string' ? body.name : '',
    parentId: typeof body?.parentId === 'string' ? body.parentId : null,
    sortOrder: typeof body?.sortOrder === 'number' ? body.sortOrder : undefined,
    status,
    isAutoCreated: Boolean(body?.isAutoCreated),
    aliases: Array.isArray(body?.aliases)
      ? body.aliases.map((a) => String(a).trim()).filter(Boolean)
      : undefined,
    visualKey: typeof body?.visualKey === 'string' ? body.visualKey : undefined,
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
      category: res.category,
      syncVersion: res.syncVersion,
      nodes: latest.nodes,
      tree: latest.tree,
    },
    { status: 201, headers: NO_STORE_HEADERS }
  );
}

export async function PATCH(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const limited = enforceCategoryRateLimit(req, auth.session.identifier || 'admin');
  if (limited) return limited;

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const id = typeof body?.id === 'string' ? body.id.trim() : '';
  if (!id) {
    return NextResponse.json(
      { ok: false, error: 'ID kategori wajib diisi.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const rawStatus = body?.status;
  const status: CategoryStatus | undefined =
    rawStatus === 'active' || rawStatus === 'hidden' || rawStatus === 'pending_review'
      ? rawStatus
      : undefined;

  const moveDirection =
    body?.moveDirection === 'up' || body?.moveDirection === 'down'
      ? body.moveDirection
      : undefined;

  const res = await updateCategoryNodeAsync(id, {
    name: typeof body?.name === 'string' ? body.name : undefined,
    sortOrder: typeof body?.sortOrder === 'number' ? body.sortOrder : undefined,
    isActive: typeof body?.isActive === 'boolean' ? body.isActive : undefined,
    status,
    moveDirection,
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
      category: res.category,
      syncVersion: res.syncVersion,
      nodes: latest.nodes,
      tree: latest.tree,
    },
    { headers: NO_STORE_HEADERS }
  );
}

export async function DELETE(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const limited = enforceCategoryRateLimit(req, auth.session.identifier || 'admin');
  if (limited) return limited;

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const id = typeof body?.id === 'string' ? body.id.trim() : '';
  if (!id) {
    return NextResponse.json(
      { ok: false, error: 'ID kategori wajib diisi.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const res = await deleteCategoryNodeAsync(id, {
    reassignToReview: Boolean(body?.reassignToReview),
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
      reassignedCount: res.reassignedCount,
      syncVersion: res.syncVersion,
      nodes: latest.nodes,
      tree: latest.tree,
    },
    { headers: NO_STORE_HEADERS }
  );
}
