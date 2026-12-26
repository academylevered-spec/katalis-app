import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { updateProductRequestStatusAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const NO_STORE = { 'Cache-Control': 'no-store' };

export async function PATCH(
  req: NextRequest,
  { params }: { params: Promise<{ id: string }> }
) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const { id } = await params;
  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE }
    );
  }

  const rawStatus = body?.status;
  const status =
    rawStatus === 'processing' || rawStatus === 'available' || rawStatus === 'rejected'
      ? rawStatus
      : undefined;
  if (!status) {
    return NextResponse.json(
      { ok: false, error: 'Status tidak valid (processing/available/rejected).' },
      { status: 400, headers: NO_STORE }
    );
  }

  const result = await updateProductRequestStatusAsync(id, {
    status,
    adminNote: typeof body?.adminNote === 'string' ? body.adminNote : undefined,
    publicNote: typeof body?.publicNote === 'string' ? body.publicNote : undefined,
    fulfilledByBatchId:
      typeof body?.fulfilledByBatchId === 'string' ? body.fulfilledByBatchId : undefined,
  });

  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error },
      { status: result.status, headers: NO_STORE }
    );
  }
  return NextResponse.json({ ok: true, request: result.request }, { headers: NO_STORE });
}
