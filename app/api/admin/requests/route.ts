import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { listAdminProductRequestsAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const NO_STORE = { 'Cache-Control': 'no-store' };

export async function GET(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const { searchParams } = new URL(req.url);
  const status = searchParams.get('status') ?? 'all';
  const sort = searchParams.get('sort') ?? 'newest';
  const rawPage = searchParams.get('page');
  const rawPageSize = searchParams.get('pageSize');
  const page = rawPage ? Number(rawPage) : undefined;
  const pageSize = rawPageSize ? Number(rawPageSize) : undefined;

  const { requests: pagedRequests, total, allRequests } = await listAdminProductRequestsAsync({
    page: page && Number.isFinite(page) ? page : undefined,
    pageSize: pageSize && Number.isFinite(pageSize) ? pageSize : undefined,
    status,
  });

  let requests = pagedRequests;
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
      total,
      counts: {
        pending: allRequests.filter((r) => r.status === 'pending').length,
        processing: allRequests.filter((r) => r.status === 'processing').length,
        available: allRequests.filter((r) => r.status === 'available').length,
        rejected: allRequests.filter((r) => r.status === 'rejected').length,
      },
    },
    { headers: NO_STORE }
  );
}
