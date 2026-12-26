import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { registerUserAsync } from '@/lib/store-async';
import type { ClientKeyMode } from '@/lib/types';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const rawKeyMode = body?.keyMode;
  const keyMode: ClientKeyMode | undefined =
    rawKeyMode === 'auto' || rawKeyMode === 'custom' || rawKeyMode === 'none'
      ? rawKeyMode
      : rawKeyMode === undefined
      ? undefined
      : (String(rawKeyMode) as ClientKeyMode);

  // Server never blindly trusts client flags for alternative auth verification.
  const serverVerifiedAltAuthAvailable = Boolean(
    process.env.VERIFIED_MEMBER_ALT_AUTH_PROVIDER?.trim()
  );

  const result = await registerUserAsync({
    name: typeof body?.name === 'string' ? body.name : '',
    email: typeof body?.email === 'string' ? body.email : undefined,
    phone: typeof body?.phone === 'string' ? body.phone : undefined,
    secretKey: typeof body?.secretKey === 'string' ? body.secretKey : undefined,
    keyMode,
    generateKey:
      typeof body?.generateKey === 'boolean' ? body.generateKey : undefined,
    hasVerifiedAuthMethod: serverVerifiedAltAuthAvailable,
    durationDays: Number(body?.durationDays ?? 30),
    note: typeof body?.note === 'string' ? body.note : undefined,
    idempotencyKey:
      typeof body?.idempotencyKey === 'string'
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
    {
      status: result.idempotentReplay ? 200 : 201,
      headers: NO_STORE_HEADERS,
    }
  );
}
