import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequest } from '@/lib/api-auth';
import { createStoreBackup } from '@/lib/server-store';

export const dynamic = 'force-dynamic';

/** GET: unduh snapshot backup JSON seluruh store (Admin Studio). */
export async function GET(req: NextRequest) {
  const auth = requireAdminRequest(req);
  if (!auth.ok) return auth.response;

  const backup = createStoreBackup();
  const filename = `larisdata-backup-${new Date().toISOString().replace(/[:.]/g, '-')}.json`;

  return new NextResponse(JSON.stringify(backup, null, 2), {
    status: 200,
    headers: {
      'Content-Type': 'application/json; charset=utf-8',
      'Content-Disposition': `attachment; filename="${filename}"`,
      'Cache-Control': 'no-store',
    },
  });
}
