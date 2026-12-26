import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { deleteUserAsync, updateUserAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function PATCH(
  req: NextRequest,
  context: { params: Promise<{ id: string }> }
) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const { id } = await context.params;
  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const result = await updateUserAsync(id, {
    name: typeof body?.name === 'string' ? body.name : undefined,
    email: typeof body?.email === 'string' ? body.email : undefined,
    phone: typeof body?.phone === 'string' ? body.phone : undefined,
    secretKey: typeof body?.secretKey === 'string' ? body.secretKey : undefined,
    durationDays:
      body?.durationDays !== undefined ? Number(body.durationDays) : undefined,
    extendDays:
      body?.extendDays !== undefined ? Number(body.extendDays) : undefined,
    status:
      body?.status === 'active' || body?.status === 'revoked'
        ? body.status
        : undefined,
    note: typeof body?.note === 'string' ? body.note : undefined,
    expectedVersion:
      typeof body?.expectedVersion === 'number'
        ? body.expectedVersion
        : undefined,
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
      ...(result.issuedKey ? { issuedKey: result.issuedKey } : {}),
    },
    { headers: NO_STORE_HEADERS }
  );
}

export async function DELETE(
  req: NextRequest,
  context: { params: Promise<{ id: string }> }
) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const { id } = await context.params;
  const result = await deleteUserAsync(id, auth.session.identifier || 'admin');
  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error },
      { status: result.status, headers: NO_STORE_HEADERS }
    );
  }

  return NextResponse.json({ ok: true }, { headers: NO_STORE_HEADERS });
}
