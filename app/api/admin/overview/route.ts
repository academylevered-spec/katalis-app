import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { getAdminOverviewAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function GET(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  const sp = new URL(req.url).searchParams;
  const rawPage = sp.get('page');
  const rawPageSize = sp.get('pageSize');
  const page = rawPage ? Number(rawPage) : undefined;
  const pageSize = rawPageSize ? Number(rawPageSize) : undefined;
  const search = sp.get('search') ?? undefined;
  const statusParam = sp.get('status');
  const status =
    statusParam === 'active' || statusParam === 'revoked' || statusParam === 'expired'
      ? statusParam
      : 'all';

  const overview = await getAdminOverviewAsync(false, {
    page: page && Number.isFinite(page) ? page : undefined,
    pageSize: pageSize && Number.isFinite(pageSize) ? pageSize : undefined,
    search,
    status,
  });

  return NextResponse.json(
    {
      ok: true,
      ...overview,
    },
    { headers: NO_STORE_HEADERS }
  );
}
