import { NextRequest, NextResponse } from 'next/server';
import { signSessionToken } from '@/lib/auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import { claimInitialAdminSecretAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(req: NextRequest) {
  const clientIp = getRequestClientIp(req);
  const limit = checkSlidingWindowRateLimit(`admin-bootstrap:${clientIp}`, 8, 15 * 60_000);
  if (!limit.allowed) {
    return NextResponse.json(
      {
        ok: false,
        error: `Terlalu banyak percobaan setup admin. Coba lagi dalam ${limit.retryAfterSeconds} detik.`,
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

  let body: { secretKey?: unknown; bootstrapToken?: unknown } | null = null;
  try {
    body = (await req.json()) as { secretKey?: unknown; bootstrapToken?: unknown };
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const secretKey =
    typeof body?.secretKey === 'string' ? body.secretKey : '';
  const bootstrapToken =
    req.headers.get('x-bootstrap-token') ??
    (typeof body?.bootstrapToken === 'string' ? body.bootstrapToken : undefined);

  const claimed = await claimInitialAdminSecretAsync(secretKey, {
    bootstrapToken,
  });

  if (!claimed.ok) {
    return NextResponse.json(
      { ok: false, error: claimed.error },
      { status: claimed.status, headers: NO_STORE_HEADERS }
    );
  }

  const token = signSessionToken({
    sub: 'admin',
    role: 'admin',
    ttlMs: 1000 * 60 * 60 * 12,
    tv: claimed.adminTokenVersion,
  });

  return NextResponse.json(
    {
      ok: true,
      token,
      user: {
        id: 'admin',
        role: 'admin',
        name: 'Administrator',
        identifier: 'Admin Secret Key',
        expiresAt: null,
        remainingDays: null,
      },
    },
    { headers: NO_STORE_HEADERS }
  );
}
