import { NextRequest, NextResponse } from 'next/server';
import { authenticateRequestAsync } from '@/lib/api-auth';
import {
  countUserRequestsTodayAsync,
  createProductRequestAsync,
  listMyProductRequestsAsync,
} from '@/lib/store-async';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const NO_STORE = { 'Cache-Control': 'no-store' };

export async function GET(req: NextRequest) {
  const auth = await authenticateRequestAsync(req);
  if (!auth.ok) return auth.response;
  if (auth.session.role !== 'member') {
    return NextResponse.json(
      { ok: false, error: 'Endpoint ini khusus akun member.' },
      { status: 403, headers: NO_STORE }
    );
  }

  const [requests, quota] = await Promise.all([
    listMyProductRequestsAsync(auth.session.id),
    countUserRequestsTodayAsync(auth.session.id),
  ]);
  return NextResponse.json(
    {
      ok: true,
      requests,
      quota: {
        used: quota.used,
        limit: quota.limit,
        remaining: Math.max(0, quota.limit - quota.used),
        resetAt: quota.resetAt,
      },
    },
    { headers: NO_STORE }
  );
}

export async function POST(req: NextRequest) {
  const auth = await authenticateRequestAsync(req);
  if (!auth.ok) return auth.response;
  if (auth.session.role !== 'member') {
    return NextResponse.json(
      { ok: false, error: 'Endpoint ini khusus akun member.' },
      { status: 403, headers: NO_STORE }
    );
  }

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE }
    );
  }

  const productId = String(body?.productId ?? body?.productUrl ?? '').trim();
  const result = await createProductRequestAsync({
    userId: auth.session.id,
    productId,
    productUrlRaw: String(body?.productUrl ?? productId ?? '').slice(0, 500),
    requestTypes: body?.requestTypes,
    note: typeof body?.note === 'string' ? body.note : '',
  });

  if (!result.ok) {
    return NextResponse.json(
      {
        ok: false,
        error: result.error,
        remaining: result.remaining ?? 0,
        limit: result.limit,
        resetAt: result.resetAt,
      },
      { status: result.status, headers: NO_STORE }
    );
  }

  const fallbackQuota =
    result.remaining === undefined || result.limit === undefined || !result.resetAt
      ? await countUserRequestsTodayAsync(auth.session.id)
      : null;

  return NextResponse.json(
    {
      ok: true,
      available: Boolean(result.available),
      request: result.request ?? null,
      remaining:
        result.remaining ??
        Math.max(0, (fallbackQuota?.limit ?? 10) - (fallbackQuota?.used ?? 0)),
      limit: result.limit ?? fallbackQuota?.limit ?? 10,
      resetAt: result.resetAt ?? fallbackQuota?.resetAt,
    },
    { status: result.status, headers: NO_STORE }
  );
}
