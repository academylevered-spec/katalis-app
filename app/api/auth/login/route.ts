import { NextRequest, NextResponse } from 'next/server';
import { computeRemainingDays, signSessionToken } from '@/lib/auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import { authenticateUnifiedIdentifier } from '@/lib/server-store';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(req: NextRequest) {
  const clientIp = getRequestClientIp(req);
  const limit = checkSlidingWindowRateLimit(`login:${clientIp}`, 15, 60_000);
  if (!limit.allowed) {
    return NextResponse.json(
      {
        ok: false,
        error: `Terlalu banyak percobaan masuk. Coba lagi dalam ${limit.retryAfterSeconds} detik.`,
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

  let body: { identifier?: unknown; secretKey?: unknown; mode?: unknown } | null = null;
  try {
    body = (await req.json()) as {
      identifier?: unknown;
      secretKey?: unknown;
      mode?: unknown;
    };
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload permintaan tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const identifier =
    typeof body?.identifier === 'string' ? body.identifier : '';
  const secretKey =
    typeof body?.secretKey === 'string' ? body.secretKey : undefined;

  const result = authenticateUnifiedIdentifier(
    identifier,
    undefined,
    undefined,
    Date.now(),
    { secretKey }
  );

  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error, reason: result.reason },
      { status: result.status, headers: NO_STORE_HEADERS }
    );
  }

  if (result.role === 'admin') {
    const token = signSessionToken({
      sub: 'admin',
      role: 'admin',
      ttlMs: 1000 * 60 * 60 * 12,
      tv: result.adminTokenVersion,
    });

    return NextResponse.json(
      {
        ok: true,
        role: 'admin',
        matchedBy: result.matchedBy,
        token,
        user: {
          id: 'admin',
          role: 'admin',
          name: 'Administrator',
          identifier: result.identifier,
          expiresAt: null,
          remainingDays: null,
        },
      },
      { headers: NO_STORE_HEADERS }
    );
  }

  const u = result.user;
  const { remainingDays } = computeRemainingDays(u.expiresAt);
  const expMs = Math.max(60_000, Date.parse(u.expiresAt) - Date.now());
  const token = signSessionToken({
    sub: u.id,
    role: 'member',
    ttlMs: Math.min(expMs, 1000 * 60 * 60 * 24 * 7),
    tv: u.tokenVersion ?? 1,
  });

  return NextResponse.json(
    {
      ok: true,
      role: 'member',
      matchedBy: result.matchedBy,
      token,
      user: {
        id: u.id,
        role: 'member',
        name: u.name,
        identifier: u.email || u.phone || u.secretKeyMasked || u.name,
        expiresAt: u.expiresAt,
        remainingDays,
      },
    },
    { headers: NO_STORE_HEADERS }
  );
}
