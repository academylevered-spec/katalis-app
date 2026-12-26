import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequest } from '@/lib/api-auth';
import { restoreStoreBackup } from '@/lib/server-store';

export const dynamic = 'force-dynamic';

const NO_STORE = { 'Cache-Control': 'no-store, no-cache, must-revalidate' };

/** POST: pulihkan store dari berkas backup JSON (Admin Studio). */
export async function POST(req: NextRequest) {
  const auth = requireAdminRequest(req);
  if (!auth.ok) return auth.response;

  let body: unknown;
  try {
    body = await req.json();
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE }
    );
  }

  // Terima { backup: {...} } atau langsung payload backup.
  const candidate =
    body && typeof body === 'object' && 'backup' in (body as Record<string, unknown>)
      ? (body as { backup?: unknown }).backup
      : body;

  const result = restoreStoreBackup(candidate);
  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error },
      { status: result.status, headers: NO_STORE }
    );
  }

  return NextResponse.json(
    { ok: true, restored: result.restored },
    { status: 200, headers: NO_STORE }
  );
}
