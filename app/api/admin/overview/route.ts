import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequest } from '@/lib/api-auth';
import { isPythonSyncAvailable } from '@/lib/python-sync';
import { getAdminOverview } from '@/lib/server-store';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function GET(req: NextRequest) {
  const auth = requireAdminRequest(req);
  if (!auth.ok) return auth.response;

  const pythonAvailable = isPythonSyncAvailable();
  return NextResponse.json(
    {
      ok: true,
      ...getAdminOverview(pythonAvailable),
    },
    { headers: NO_STORE_HEADERS }
  );
}
