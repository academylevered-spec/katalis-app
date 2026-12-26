import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import { rotateUserSecretKeyAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(
  req: NextRequest,
  context: { params: Promise<{ id: string }> }
) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const clientIp = getRequestClientIp(req);
  const limit = checkSlidingWindowRateLimit(`rotate-user:${clientIp}`, 30, 60_000);
  if (!limit.allowed) {
    return NextResponse.json(
      {
        ok: false,
        error: `Terlalu banyak permintaan rotasi key. Coba lagi dalam ${limit.retryAfterSeconds} detik.`,
      },
      {
        status: 429,
        headers: {
          ...NO_STORE_HEADERS,
          'Retry-After': String(limit.retryAfterSeconds),
        },
      }
    );
  }

  const { id } = await context.params;
  let body: Record<string, unknown> = {};
  try {
    body = ((await req.json().catch(() => ({}))) ?? {}) as Record<string, unknown>;
  } catch {
    body = {};
  }

  const mode =
    body.mode === 'auto' || body.mode === 'custom' ? body.mode : undefined;

  const result = await rotateUserSecretKeyAsync(id, {
    mode,
    generateKey:
      typeof body.generateKey === 'boolean' ? body.generateKey : undefined,
    secretKey: typeof body.secretKey === 'string' ? body.secretKey : undefined,
    expectedVersion:
      typeof body.expectedVersion === 'number'
        ? body.expectedVersion
        : undefined,
    idempotencyKey:
      typeof body.idempotencyKey === 'string'
        ? body.idempotencyKey
        : req.headers.get('x-idempotency-key') ?? undefined,
    actor: auth.session.identifier || 'admin',
  });

  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error },
      { status: result.status, headers: NO_STORE_HEADERS }
    );
  }

  return NextResponse.json(
    {
      ok: true,
      user: result.user,
      issuedKey: result.issuedKey,
      idempotentReplay: Boolean(result.idempotentReplay),
    },
    { headers: NO_STORE_HEADERS }
  );
}
