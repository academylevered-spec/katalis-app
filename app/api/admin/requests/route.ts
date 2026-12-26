import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequest } from '@/lib/api-auth';
import { listAdminProductRequests } from '@/lib/server-store';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const NO_STORE = { 'Cache-Control': 'no-store' };

export async function GET(req: NextRequest) {
  const auth = requireAdminRequest(req);
  if (!auth.ok) return auth.response;

  const { searchParams } = new URL(req.url);
  const status = searchParams.get('status') ?? 'all';
  const sort = searchParams.get('sort') ?? 'newest';

  let requests = listAdminProductRequests();
  if (status !== 'all') {
    requests = requests.filter((r) => r.status === status);
  }
  if (sort === 'requesters') {
    requests = requests.sort(
      (a, b) => b.requesterCount - a.requesterCount || Date.parse(b.createdAt) - Date.parse(a.createdAt)
    );
  }

  return NextResponse.json(
    {
      ok: true,
      requests,
      counts: {
        pending: requests.filter((r) => r.status === 'pending').length,
        processing: requests.filter((r) => r.status === 'processing').length,
        available: requests.filter((r) => r.status === 'available').length,
        rejected: requests.filter((r) => r.status === 'rejected').length,
      },
    },
    { headers: NO_STORE }
  );
}
