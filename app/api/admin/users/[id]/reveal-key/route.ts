import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { checkSlidingWindowRateLimit, getRequestClientIp } from '@/lib/rate-limit';
import { revealUserSecretKeyAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE = { 'Cache-Control': 'no-store, no-cache, must-revalidate' };

export async function POST(req: NextRequest, context: { params: Promise<{ id: string }> }) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  if (!checkSlidingWindowRateLimit(`reveal-key:${getRequestClientIp(req)}`, 30, 60_000).allowed) {
    return NextResponse.json(
      { ok: false, error: 'Terlalu banyak permintaan. Coba lagi sebentar.' },
      { status: 429, headers: NO_STORE }
    );
  }

  const { id } = await context.params;
  const result = await revealUserSecretKeyAsync(id, auth.session.identifier || 'admin');
  return NextResponse.json(result, {
    status: result.ok ? 200 : result.status,
    headers: NO_STORE,
  });
}
