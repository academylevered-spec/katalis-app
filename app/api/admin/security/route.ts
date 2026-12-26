import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { getAdminEmails } from '@/lib/auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import { getAdminSecurityInfoAsync, rotateAdminSecretKeyAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function GET(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const info = await getAdminSecurityInfoAsync();
  return NextResponse.json(
    {
      ok: true,
      adminEmails: getAdminEmails(),
      ...info,
    },
    { headers: NO_STORE_HEADERS }
  );
}

export async function POST(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const clientIp = getRequestClientIp(req);
  const limit = checkSlidingWindowRateLimit(`admin-rotate:${clientIp}`, 10, 60_000);
  if (!limit.allowed) {
    return NextResponse.json(
      {
        ok: false,
        error: `Terlalu banyak permintaan rotasi admin key. Coba lagi dalam ${limit.retryAfterSeconds} detik.`,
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

  let body: { customSecret?: unknown } | null = null;
  try {
    body = (await req.json().catch(() => null)) as { customSecret?: unknown } | null;
  } catch {
    body = null;
  }

  const customSecret =
    typeof body?.customSecret === 'string' && body.customSecret.trim()
      ? body.customSecret.trim()
      : undefined;

  const result = await rotateAdminSecretKeyAsync(
    customSecret,
    auth.session.identifier || 'admin'
  );
  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error },
      { status: result.status, headers: NO_STORE_HEADERS }
    );
  }

  return NextResponse.json(
    {
      ok: true,
      generatedKey: result.key,
      masked: result.masked,
    },
    { headers: NO_STORE_HEADERS }
  );
}
