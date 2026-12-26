import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { getDailyRequestLimitAsync, setDailyRequestLimitAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const NO_STORE = { 'Cache-Control': 'no-store' };

export async function GET(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;
  return NextResponse.json(
    { ok: true, dailyProductRequestLimit: await getDailyRequestLimitAsync() },
    { headers: NO_STORE }
  );
}

export async function PATCH(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;
  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE }
    );
  }
  const raw = Number(body?.dailyProductRequestLimit);
  if (!Number.isFinite(raw) || raw < 1 || raw > 100) {
    return NextResponse.json(
      { ok: false, error: 'Batas harian harus berupa angka 1-100.' },
      { status: 400, headers: NO_STORE }
    );
  }
  const limit = await setDailyRequestLimitAsync(raw);
  return NextResponse.json(
    { ok: true, dailyProductRequestLimit: limit },
    { headers: NO_STORE }
  );
}
