import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequest } from '@/lib/api-auth';
import { commitImportStaging } from '@/lib/import-service';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(
  req: NextRequest,
  context: { params: Promise<{ id: string }> }
) {
  const auth = requireAdminRequest(req);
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

  if (typeof body?.revision !== 'number') {
    return NextResponse.json(
      { ok: false, error: 'Nomor revisi staging wajib dikirim saat menyimpan.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const selectedRowIds = Array.isArray(body?.selectedRowIds)
    ? body.selectedRowIds.map((x) => String(x))
    : undefined;

  const idempotencyKey =
    req.headers.get('x-idempotency-key')?.trim() ||
    (typeof body?.idempotencyKey === 'string'
      ? body.idempotencyKey.trim()
      : undefined);

  const result = commitImportStaging(id, {
    revision: body.revision,
    selectedRowIds,
    idempotencyKey,
    actor: auth.session.identifier || 'admin',
    saveMappingProfile: Boolean(body?.saveMappingProfile),
    simulateFailureAfterStage:
      process.env.NODE_ENV !== 'production' &&
      Boolean(body?.simulateFailureAfterStage),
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
      syncVersion: result.syncVersion,
      historyEntry: result.historyEntry,
      ...(result.idempotentReplay ? { idempotentReplay: true } : {}),
    },
    { headers: NO_STORE_HEADERS }
  );
}
